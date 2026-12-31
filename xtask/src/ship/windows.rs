use super::{ARCHES, CORE, Pair, Product, actions, assets, checks, io::*};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

const CERT: &str = "mcbtodo-windows-msix.cer";
const PROOF: &str = "provenance-windows-msix.json";
const SUMS: &str = "SHA256SUMS-windows-msix";

fn files(p: &Product) -> BTreeSet<String> {
    let kind = if p.repo == CORE { "cli" } else { "desktop" };
    let mut names = BTreeSet::from([CERT.to_owned(), PROOF.to_owned()]);
    names.extend(
        [".msixbundle", "-aarch64.msix", "-x86_64.msix"]
            .map(|suffix| format!("mcbtodo-{kind}-windows{suffix}")),
    );
    names
}

pub(super) fn restore_sums(p: &Product, dir: &Path) -> Result<()> {
    let names = files(p);
    if dir.join(SUMS).try_exists()? {
        checks::check(dir, SUMS, &names)?;
        Ok(())
    } else {
        checks::save(dir, SUMS, &names)
    }
}

// Read only the expected executable from its signed package and compare
// against the native build, independently of the public download table.
pub(super) fn check_payload(p: &Product, arch: &str, record: &Value) -> Result<()> {
    let (product, exe, key) = if p.repo == CORE {
        ("cli", "mcbtodo.exe", "mcbtodo.exe")
    } else {
        ("desktop", "mcbtodo-desktop.exe", "mcbtodo-desktop")
    };
    let msix = p
        .dist
        .join(format!("mcbtodo-{product}-windows-{arch}.msix"));
    let file = tempfile::NamedTempFile::new()?;
    run(child("unzip")
        .arg("-p")
        .arg(&msix)
        .arg(exe)
        .stdout(file.reopen()?))?;
    ensure!(
        record["binary_sha256"][key] == digest(file.path())?,
        "MSIX executable differs from the native build"
    );
    if p.repo != CORE {
        let proof = json(&p.dist.join(PROOF))?;
        run(child("unzip")
            .arg("-p")
            .arg(&msix)
            .arg("mcbtodo.exe")
            .stdout(fs::File::create(file.path())?))?;
        ensure!(
            proof["inputs"][arch]["files"]["desktop"]["mcbtodo.exe"] == digest(file.path())?,
            "different private core"
        );
    }
    Ok(())
}

fn verify_pair(pair: &Pair, proof: &Value) -> Result<u64> {
    let id = field(proof, "run_id")?.parse::<u64>()?;
    ensure!(
        id > 0
            && checked_hex(field(proof, "builder_commit")?, 40)
            && proof["signing"]["publisher"] == "CN=MCB-SMART-BOY"
            && proof["asset_sha256"]
                .as_object()
                .is_some_and(|items| items.len() == 6),
        "unexpected MSIX producer or assets"
    );
    for arch in ARCHES {
        let input = &proof["inputs"][arch];
        let core = pair
            .core
            .dist
            .join(format!("provenance-windows-{arch}.json"));
        let desk = pair
            .desktop
            .dist
            .join(format!("provenance-desktop-windows-{arch}.json"));
        let cli = json(&core)?["binary_sha256"]["mcbtodo.exe"].take();
        let app = json(&desk)?["binary_sha256"]["mcbtodo-desktop"].take();
        ensure!(
            input["builder_commit"] == proof["builder_commit"]
                && input["desktop_run_id"] == ""
                && input["core"]["version"] == pair.core.version
                && input["desktop"]["version"] == pair.desktop.version
                && input["desktop"]["sdk"] == pair.sdk
                && input["platform"] == format!("windows-{arch}")
                && input["core_provenance_sha256"] == digest(&core)?
                && input["desktop_provenance_sha256"] == digest(&desk)?
                && cli.is_string()
                && app.is_string()
                && input["files"]["cli"]["mcbtodo.exe"] == cli
                && input["files"]["desktop"]["mcbtodo.exe"] == cli
                && input["files"]["desktop"]["mcbtodo-desktop.exe"] == app,
            "wrong {arch} private or standalone core"
        );
    }
    Ok(id)
}

fn verify_dir(pair: &Pair, p: &Product, dir: &Path) -> Result<Value> {
    let proof = json(&dir.join(PROOF))?;
    verify_pair(pair, &proof)?;
    for (name, hash) in checks::check(dir, SUMS, &files(p))? {
        if name == CERT {
            ensure!(
                proof["signing"]["certificate_sha256"] == hash,
                "wrong signing certificate"
            );
        } else if name != PROOF {
            ensure!(proof["asset_sha256"][&name] == hash, "bad MSIX {name}");
        }
    }
    Ok(proof)
}

pub(super) fn verify(pair: &Pair) -> Result<u64> {
    let proof = verify_dir(pair, &pair.desktop, &pair.desktop.dist)?;
    ensure!(
        verify_dir(pair, &pair.core, &pair.core.dist)? == proof
            && digest(&pair.core.dist.join(PROOF))? == digest(&pair.desktop.dist.join(PROOF))?,
        "the Windows packages were not signed by one build"
    );
    let id = verify_pair(pair, &proof)?;
    pair.record(
        "msix",
        json!({"run":id,"cert_sha256":proof["signing"]["certificate_sha256"],
        "proof_sha256":digest(&pair.core.dist.join(PROOF))?}),
    )?;
    Ok(id)
}

fn split(pair: &Pair, source: &Path, id: u64) -> Result<()> {
    let mut expected = files(&pair.core);
    expected.extend(files(&pair.desktop));
    checks::check(source, SUMS, &expected)?;
    expected.insert(SUMS.into());
    ensure!(
        checks::names(source)? == expected,
        "unexpected Windows artifact contents"
    );
    let proof = json(&source.join(PROOF))?;
    ensure!(
        verify_pair(pair, &proof)? == id && proof["builder_commit"] == pair.desktop.sha,
        "builder differs from reviewed commit"
    );
    let mut staged = Vec::new();
    for p in [&pair.core, &pair.desktop] {
        let dir = tempfile::tempdir()?;
        let mut names = files(p);
        for name in &names {
            fs::copy(source.join(name), dir.path().join(name))?;
        }
        checks::save(dir.path(), SUMS, &names)?;
        verify_dir(pair, p, dir.path())?;
        names.insert(SUMS.into());
        // Check both pages before writing to either of them.
        assets::missing(
            &assets::get_public(p)?,
            dir.path(),
            &checks::hashes(dir.path(), &names)?,
            false,
        )?;
        staged.push((p, dir, names));
    }
    for (p, dir, names) in staged {
        assets::supplement(p, dir.path(), &names)?;
    }
    Ok(())
}

pub(super) fn ship(pair: &Pair) -> Result<()> {
    let p = &pair.desktop;
    let core = pair.core.tag();
    let desk = p.tag();
    let tags = json!({"core_tag":core,"desktop_tag":desk});
    actions::dispatch(
        pair,
        &pair.core,
        "suite.yml",
        &format!("Linux {core} + {desk}"),
        tags.clone(),
        2,
    )?;
    let id = actions::dispatch(
        pair,
        p,
        "windows-installer.yml",
        &format!("MSIX {core} + {desk}"),
        tags,
        5,
    )?;
    let present = [&pair.core, p].iter().all(|part| {
        files(part).iter().all(|n| part.dist.join(n).is_file()) && part.dist.join(SUMS).is_file()
    });
    if !present {
        let source = tempfile::tempdir()?;
        actions::artifact(p, id, "windows-msix-signed", source.path())?;
        split(pair, source.path(), id)?;
    }
    ensure!(
        json(&p.dist.join(PROOF))?["builder_commit"] == p.sha,
        "MSIX builder does not match the Desktop tag"
    );
    ensure!(verify(pair)? == id, "MSIX run changed");
    let title = format!(
        "Install {} + {} / msix / {id}",
        pair.core.version, p.version
    );
    let inputs = json!({"desktop_version":p.version,"core_version":pair.core.version,"windows_installer":"msix","msix_run_id":id.to_string()});
    actions::dispatch(pair, p, "release-install.yml", &title, inputs, 5)?;
    Ok(())
}
