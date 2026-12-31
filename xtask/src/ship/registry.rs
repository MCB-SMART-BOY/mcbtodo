//! Resolve the workspace publication DAG and verify all three registry views.
mod archive;
use super::{
    CORE, DESKTOP, Pair, Product, actions, checked_hex, checks::Table, io::*, manifest, stable,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

pub(super) struct Crate {
    pub name: String,
    pub version: String,
    repo: &'static str,
    path: PathBuf,
}

impl Crate {
    pub fn stem(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }
    fn origin<'a>(&self, pair: &'a Pair) -> &'a Product {
        if self.repo == CORE {
            &pair.core
        } else {
            &pair.desktop
        }
    }
}

pub(super) fn packages(pair: &Pair) -> Result<Vec<Crate>> {
    let root = &pair.core.root;
    // Do not run cargo metadata with credentials for publishing.
    let metadata: Value =
        serde_json::from_slice(&output(child("cargo").current_dir(root).args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--no-deps",
        ]))?)?;
    let mut crates = Vec::new();
    for name in crate::package::order(&metadata)? {
        let item = metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .unwrap();
        let version = field(item, "version")?.to_owned();
        let path = Path::new(field(item, "manifest_path")?)
            .strip_prefix(root)?
            .parent()
            .context("crate path")?
            .to_owned();
        crates.push(Crate {
            name,
            version,
            repo: CORE,
            path,
        });
    }
    for (name, path) in [
        ("mcbtodo-gpui-linux", "vendor/mcbtodo-gpui-linux"),
        ("mcbtodo-desktop", ""),
    ] {
        let input = manifest(&pair.desktop.root.join(path))?;
        ensure!(
            input["package"]["name"].as_str() == Some(name),
            "unexpected Desktop package"
        );
        let version = input["package"]["version"]
            .as_str()
            .context("Desktop package version")?
            .to_owned();
        crates.push(Crate {
            name: name.into(),
            version,
            repo: DESKTOP,
            path: path.into(),
        });
    }
    ensure!(
        crates.iter().all(|p| stable(&p.version)
            && (p.name == "mcbtodo" || p.name.starts_with("mcbtodo-"))
            && p.name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'-' || c.is_ascii_digit())),
        "unexpected package"
    );
    Ok(crates)
}

fn proof(k: &Crate, product: &Product, path: &Path, prior: &Table) -> Result<()> {
    let info: Value = serde_json::from_slice(&output(
        child("tar")
            .arg("-xOzf")
            .arg(path)
            .arg(format!("{}/.cargo_vcs_info.json", k.stem())),
    )?)?;
    let commit = field(&info["git"], "sha1")?;
    ensure!(
        checked_hex(commit, 40)
            && info["git"]["dirty"] != true
            && info["path_in_vcs"] == k.path.to_string_lossy().as_ref(),
        "wrong crate source for {}",
        k.stem()
    );
    if commit != product.sha {
        // Reuse older SDK libraries and the renderer only when their shipping
        // Rust source and manifest are still the exact same files.
        ensure!(
            !k.path.as_os_str().is_empty(),
            "{} was already published from a different commit",
            k.stem()
        );
        git(
            &product.root,
            &["merge-base", "--is-ancestor", commit, &product.sha],
        )?;
        let changes = git(
            &product.root,
            &[
                "diff",
                "--name-only",
                commit,
                &product.sha,
                "--",
                k.path.to_str().unwrap(),
            ],
        )?;
        ensure!(
            changes.lines().all(|f| f.ends_with(".md")),
            "{} needs a new version",
            k.stem()
        );
    }
    archive::verify(k, product, path, prior)
}

fn resolve(k: &Crate, product: &Product, prior: &Table) -> Result<Option<String>> {
    let dir = tempfile::tempdir()?;
    let name = &k.name;
    let stem = k.stem();
    let index = dir.path().join("index");
    let api = dir.path().join("version");
    let file = dir.path().join("archive");
    let mut row = None;
    if download(
        &format!("https://index.crates.io/mc/bt/{name}"),
        &index,
        true,
    )? {
        let text = fs::read_to_string(&index)?;
        ensure!(!text.trim().is_empty(), "empty registry index");
        for line in text.lines() {
            let item: Value = serde_json::from_str(line)?;
            ensure!(item["name"] == *name, "wrong registry index");
            if item["vers"] == k.version {
                ensure!(row.is_none(), "ambiguous version {stem}");
                row = Some(item);
            }
        }
    }
    let has_api = download(
        &format!("https://crates.io/api/v1/crates/{name}/{}", k.version),
        &api,
        true,
    )?;
    let has_file = download(
        &format!("https://static.crates.io/crates/{name}/{stem}.crate"),
        &file,
        true,
    )?;
    if row.is_none() && !has_api && !has_file {
        return Ok(None);
    }
    ensure!(
        row.is_some() && has_api && has_file,
        "inconsistent registry receipts for {stem}. Wait for propagation"
    );
    let row = row.unwrap();
    let api = json(&api)?;
    let version = &api["version"];
    let hash = digest(&file)?;
    ensure!(
        version["crate"] == *name
            && version["num"] == k.version
            && version["checksum"] == hash
            && version["yanked"] == false
            && row["cksum"] == hash
            && row["yanked"] == false,
        "registry mismatch for {stem}"
    );
    proof(k, product, &file, prior)?;
    Ok(Some(hash))
}

fn cargo(k: &Crate, product: &Product, dir: &Path, task: &str) -> Command {
    let mut c = child("cargo");
    c.current_dir(product.root.join(&k.path))
        .env("CARGO_TARGET_DIR", dir)
        .args([task, "--registry", "crates-io", "-p", &k.name]);
    if k.name != "mcbtodo-gpui-linux" {
        c.arg("--locked");
    }
    c
}

fn publish(k: &Crate, p: &Product, pair: &Pair, prior: &Table) -> Result<String> {
    let target = pair.tmp.path().join("crate-build");
    let name = format!("{}.crate", k.stem());
    let package = target.join("package").join(&name);
    let preview = target.join("package/tmp-crate").join(name);
    p.require_clean()?;
    run(cargo(k, p, &target, "package").arg("--no-verify"))?;
    let expected = digest(&package)?;
    proof(k, p, &package, prior)?;
    // Compile the dry run without the registry credential. The single real
    // upload is non-retrying and runs no build scripts with that credential.
    run(cargo(k, p, &target, "publish").arg("--dry-run"))?;
    ensure!(digest(&preview)? == expected, "dry-run archive changed");
    p.require_clean()?;
    actions::main_at(p, p.main_revision())?;
    actions::require_tag(p, &p.tag())?;
    ensure!(
        resolve(k, p, prior)?.is_none(),
        "{} changed while preparing the upload",
        k.stem()
    );
    pair.record(
        "publishing crate",
        json!({"package":k.stem(),"sha256":expected}),
    )?;
    let status = run(cargo(k, p, &target, "publish")
        .arg("--no-verify")
        .env("CARGO_NET_RETRY", "0")
        .env("CARGO_REGISTRY_TOKEN", secret("CARGO_REGISTRY_TOKEN")?));
    if status.is_err() {
        eprintln!(
            "Uncertain cargo publish for {}. Read-only reconciliation.",
            k.stem()
        );
    }
    for delay in [0, 3, 6, 10, 15, 20, 30, 45, 60] {
        thread::sleep(Duration::from_secs(delay));
        if let Ok(Some(actual)) = resolve(k, p, prior) {
            ensure!(actual == expected, "registry differs from {}", k.stem());
            return Ok(actual);
        }
    }
    bail!(
        "unconfirmed {}, inspect the index, download and API before resuming",
        k.stem()
    )
}

pub(super) fn check(pair: &Pair, repo: Option<&str>, mut results: Table) -> Result<Table> {
    for k in packages(pair)?
        .into_iter()
        .filter(|k| repo.is_none_or(|r| r == k.repo))
    {
        let p = k.origin(pair);
        let h = match resolve(&k, p, &results)? {
            Some(h) => h,
            None if repo.is_some() => publish(&k, p, pair, &results)?,
            None => bail!("{} is not published", k.stem()),
        };
        pair.record("crate verified", json!({"package":k.stem(),"sha256":h}))?;
        results.insert(k.stem(), h);
    }
    Ok(results)
}

pub(super) fn preflight(pair: &Pair) -> Result<()> {
    let mut prior = Table::new();
    for k in packages(pair)? {
        let status = resolve(&k, k.origin(pair), &prior)?;
        if let Some(ref sha) = status {
            prior.insert(k.stem(), sha.clone());
        }
        pair.record(
            "registry preflight",
            json!({"package":k.stem(),"existing":status}),
        )?;
    }
    Ok(())
}
