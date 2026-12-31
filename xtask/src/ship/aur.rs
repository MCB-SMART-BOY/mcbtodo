//! Never source a remote PKGBUILD. Generate all four recipes from trusted
//! templates and compare the anonymous Git readback to the proposed bytes.
use super::{CORE, Pair, Product, actions, io::*, stable};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

const FILES: [&str; 2] = [".SRCINFO", "PKGBUILD"];

fn entries(info: &str, key: &str) -> Vec<String> {
    info.lines()
        .filter_map(|s| s.trim().split_once(" = "))
        .filter(|(k, _)| *k == key)
        .map(|(_, v)| v.to_owned())
        .collect()
}

fn version(info: &str, name: &str) -> Result<String> {
    let versions = entries(info, "pkgver");
    ensure!(
        entries(info, "pkgname") == [name]
            && entries(info, "pkgbase") == [name]
            && versions.len() == 1
            && stable(&versions[0]),
        "unexpected AUR identity {name}"
    );
    Ok(versions[0].clone())
}

fn verify(p: &Product, name: &str, path: &Path) -> Result<()> {
    let info = fs::read_to_string(path.join(".SRCINFO"))?;
    let pkg = fs::read_to_string(path.join("PKGBUILD"))?;
    let v = &p.version;
    let base = p.repo.split_once('/').unwrap().1;
    let binary = name.ends_with("-bin");
    let ipc = crate::linux_dist::ipc_package();
    ensure!(
        version(&info, name)? == *v
            && entries(&info, "pkgrel") == ["1"]
            && entries(&info, "arch") == ["x86_64", "aarch64"]
            && entries(
                &info,
                if p.repo == CORE {
                    "provides"
                } else {
                    "depends"
                }
            )
            .contains(&ipc)
            && pkg.lines().any(|s| s == format!("pkgver={v}"))
            && !pkg.contains("SKIP"),
        "wrong AUR package {name}"
    );
    if binary {
        ensure!(
            entries(&info, "conflicts") == [base]
                && entries(&info, "provides").contains(&format!("{base}={v}"))
                && (p.repo == CORE || entries(&info, "depends").contains(&"mcbtodo-bin".into())),
            "bad binary contract"
        );
    }
    for (suffix, platform) in [
        ("", "source"),
        ("_x86_64", "linux-x86_64"),
        ("_aarch64", "linux-aarch64"),
    ] {
        let source = entries(&info, &format!("source{suffix}"));
        let sums = entries(&info, &format!("sha256sums{suffix}"));
        if binary == suffix.is_empty() {
            ensure!(
                source.is_empty() && sums.is_empty(),
                "unexpected {suffix} sources"
            );
            continue;
        }
        let alias = format!("{base}-{v}-{platform}.tar.gz");
        let file = if binary {
            format!("{base}-{platform}.tar.gz")
        } else {
            alias.clone()
        };
        let url = format!(
            "{alias}::https://github.com/{}/releases/download/v{v}/{file}",
            p.repo
        );
        let hash = crate::linux_dist::asset(&p.dist, &file)?;
        ensure!(
            source == [url] && pkg.contains(&hash) && sums == [hash],
            "wrong release reference in {name} {platform}"
        );
    }
    Ok(())
}

fn https(name: &str) -> String {
    format!("https://aur.archlinux.org/{name}.git")
}
fn ssh(name: &str) -> String {
    format!("ssh://aur@aur.archlinux.org/{name}.git")
}

fn checkout(name: &str) -> Result<tempfile::TempDir> {
    lookup(|| {
        let dir = tempfile::tempdir()?;
        run(child("git")
            .args([
                "clone",
                "--quiet",
                "--depth",
                "1",
                "--branch",
                "master",
                &https(name),
            ])
            .arg(dir.path()))?;
        ensure!(
            git(dir.path(), &["ls-files"])?.lines().eq(FILES),
            "unexpected AUR files in {name}"
        );
        for file in FILES {
            ensure!(
                dir.path().join(file).symlink_metadata()?.is_file(),
                "unsafe AUR path"
            );
        }
        Ok(dir)
    })
}

struct Auth {
    key: tempfile::NamedTempFile,
    known: tempfile::NamedTempFile,
}

impl Auth {
    fn new() -> Result<Self> {
        let write = |s: &str| -> Result<_> {
            let mut file = tempfile::NamedTempFile::new_in("/tmp")?;
            writeln!(file, "{}", secret(s)?.trim_end())?;
            Ok(file)
        };
        Ok(Self {
            key: write("AUR_SSH_KEY")?,
            known: write("AUR_KNOWN_HOSTS")?,
        })
    }

    fn git(&self) -> Command {
        let mut c = child("git");
        let cmd = format!(
            "ssh -F /dev/null -o StrictHostKeyChecking=yes -o BatchMode=yes -o IdentitiesOnly=yes -o ConnectTimeout=20 -o UserKnownHostsFile={} -i {}",
            self.known.path().display(),
            self.key.path().display()
        );
        c.env("GIT_SSH_COMMAND", cmd);
        c
    }

    fn head(&self, name: &str) -> Result<String> {
        let remote =
            text(
                self.git()
                    .args(["ls-remote", "--exit-code", &ssh(name), "refs/heads/master"]),
            )?;
        let (sha, refname) = remote.split_once('\t').context("missing AUR branch")?;
        ensure!(
            checked_hex(sha, 40) && refname == "refs/heads/master",
            "unexpected AUR branch"
        );
        Ok(sha.to_owned())
    }
}

fn repos(pair: &Pair) -> [(&Product, &str); 4] {
    [
        (&pair.core, "mcbtodo"),
        (&pair.core, "mcbtodo-bin"),
        (&pair.desktop, "mcbtodo-desktop"),
        (&pair.desktop, "mcbtodo-desktop-bin"),
    ]
}

pub(super) fn preflight(pair: &Pair) -> Result<()> {
    let auth = Auth::new()?;
    for (p, name) in repos(pair) {
        let remote = checkout(name)?;
        let info = fs::read_to_string(remote.path().join(".SRCINFO"))?;
        let previous = version(&info, name)?;
        ensure!(parts(&previous) <= parts(&p.version), "AUR {name} is newer");
        ensure!(
            auth.head(name)? == git(remote.path(), &["rev-parse", "HEAD"])?,
            "AUR {name} Git heads differ"
        );
    }
    Ok(())
}

fn parts(v: &str) -> Vec<u32> {
    v.split('.').map(|n| n.parse().unwrap()).collect()
}

fn render(pair: &Pair) -> Result<PathBuf> {
    let target = pair.tmp.path().join("recipes");
    run(packaging("cargo")
        .current_dir(&pair.desktop.root)
        .args(["xtask", "aur"])
        .arg(&pair.desktop.dist)
        .arg(&target))?;
    let core = &pair.core;
    run(
        packaging(std::env::current_exe()?.to_str().context("xtask path")?)
            .current_dir(&core.root)
            .args(["aur", "--pin"])
            .arg(&core.dist),
    )?;
    for (name, template) in [("mcbtodo", "distro/aur"), ("mcbtodo-bin", "distro/aur-bin")] {
        let dir = target.join(name);
        fs::create_dir(&dir)?;
        for f in FILES {
            fs::copy(core.root.join(template).join(f), dir.join(f))?;
        }
    }
    for (p, name) in repos(pair) {
        let dir = target.join(name);
        ensure!(fs::read_dir(&dir)?.count() == 2, "unexpected recipe files");
        verify(p, name, &dir)?;
    }
    Ok(target)
}

fn same(a: &Path, b: &Path) -> Result<bool> {
    for file in FILES {
        if fs::read(a.join(file))? != fs::read(b.join(file))? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn check(pair: &Pair, write: bool) -> Result<()> {
    // On a fresh audit independently generate PKGBUILD and .SRCINFO. On
    // publication, compare to the very same files we prepared before pushing.
    let recipes = pair.tmp.path().join("recipes");
    if !recipes.exists() {
        render(pair)?;
    }
    let new = write.then(Auth::new).transpose()?;
    let mut changes = Vec::new();
    for (p, name) in repos(pair) {
        let current = checkout(name)?;
        let path = current.path();
        let head = git(path, &["rev-parse", "HEAD"])?;
        let recipe = recipes.join(name);
        if let Some(auth) = &new {
            ensure!(auth.head(name)? == head, "AUR {name} heads differ");
            if !same(path, &recipe)? {
                let old = version(&fs::read_to_string(path.join(".SRCINFO"))?, name)?;
                ensure!(
                    parts(&old) < parts(&p.version),
                    "AUR {name} already has this version with different content"
                );
                for f in FILES {
                    fs::copy(recipe.join(f), path.join(f))?;
                }
                git(path, &["add", "--", ".SRCINFO", "PKGBUILD"])?;
                git(path, &["diff", "--cached", "--check"])?;
                super::publish::identity(path)?;
                git(
                    path,
                    &["commit", "-m", &format!("Update {name} to {}-1", p.version)],
                )?;
                changes.push((p, name, current, head));
                continue;
            }
        }
        verify(p, name, path)?;
        ensure!(
            same(path, &recipe)?,
            "{name} differs from the trusted templates and verified downloads"
        );
        pair.record("aur",json!({"package":name,"version":p.version,"commit":head,"pkgbuild":digest(&path.join("PKGBUILD"))?}))?;
    }
    if let Some(auth) = new {
        for (p, name, checkout_dir, head) in changes {
            let dir = checkout_dir.path();
            let sha = git(dir, &["rev-parse", "HEAD"])?;
            actions::require_tag(p, &p.tag())?;
            ensure!(
                auth.head(name)? == head && git(dir, &["rev-parse", "HEAD^"])? == head,
                "AUR {name} moved"
            );
            let result = run(auth.git().current_dir(dir).args([
                "push",
                "--no-follow-tags",
                "--porcelain",
                &ssh(name),
                "HEAD:refs/heads/master",
            ]));
            ensure!(
                auth.head(name)? == sha,
                "unconfirmed AUR update for {name}, push ok: {}",
                result.is_ok()
            );
            lookup(|| {
                let read = checkout(name)?;
                ensure!(
                    git(read.path(), &["rev-parse", "HEAD"])? == sha && same(read.path(), dir)?,
                    "AUR readback"
                );
                Ok(())
            })?;
            pair.record("aur published", json!({"package":name,"commit":sha}))?;
        }
    }
    Ok(())
}
