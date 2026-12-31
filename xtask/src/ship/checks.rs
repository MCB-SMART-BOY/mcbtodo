//! Verify the closed sets of release files before uploading and after download.
use super::{ARCHES, CORE, Pair, Product, io::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub(super) type Table = BTreeMap<String, String>;

pub(super) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 180
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(super) fn names(dir: &Path) -> Result<BTreeSet<String>> {
    let mut set = BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let n = e
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("bad path"))?;
        ensure!(
            e.file_type()?.is_file() && safe_name(&n) && set.insert(n.clone()),
            "unsafe asset {n:?}"
        );
    }
    Ok(set)
}

pub(super) fn hashes(dir: &Path, files: &BTreeSet<String>) -> Result<Table> {
    files
        .iter()
        .map(|f| {
            let p = dir.join(f);
            ensure!(
                safe_name(f) && p.symlink_metadata()?.is_file() && p.metadata()?.len() > 0,
                "missing asset {f}"
            );
            Ok((f.clone(), digest(&p)?))
        })
        .collect()
}

pub(super) fn parse(text: &str) -> Result<Table> {
    let mut rows = Table::new();
    for line in text.lines() {
        let (hash, name) = line
            .split_once("  ")
            .context("expected SHA-256, two spaces and name")?;
        ensure!(
            checked_hex(hash, 64)
                && safe_name(name)
                && rows.insert(name.to_owned(), hash.to_owned()).is_none(),
            "invalid or duplicate checksum entry"
        );
    }
    ensure!(!rows.is_empty(), "empty checksum table");
    Ok(rows)
}

pub(super) fn save(dir: &Path, sums: &str, files: &BTreeSet<String>) -> Result<()> {
    let table: String = hashes(dir, files)?
        .iter()
        .map(|(n, h)| format!("{h}  {n}\n"))
        .collect();
    fs::write(dir.join(sums), table)?;
    Ok(())
}

pub(super) fn check(dir: &Path, sums: &str, files: &BTreeSet<String>) -> Result<Table> {
    let rows = parse(&fs::read_to_string(dir.join(sums))?)?;
    ensure!(rows == hashes(dir, files)?, "incomplete or changed {sums}");
    Ok(rows)
}

pub(super) fn linux_packages(p: &Product, cpu: &str) -> [(&'static str, String); 3] {
    let version = &p.version;
    let name = p.repo.split_once('/').unwrap().1;
    let deb = if cpu == "x86_64" { "amd64" } else { "arm64" };
    [
        ("DEB", format!("{name}_{version}-1_{deb}.deb")),
        ("RPM", format!("{name}-{version}-1.{cpu}.rpm")),
        ("tar.gz", format!("{name}-linux-{cpu}.tar.gz")),
    ]
}

fn filenames(p: &Product, sdk: &str) -> BTreeSet<String> {
    let version = &p.version;
    let name = p.repo.split_once('/').unwrap().1;
    let mut files = BTreeSet::from([format!("{name}-{version}-source.tar.gz")]);
    if p.repo == CORE {
        files.insert(format!("mcbtodo-client-{sdk}.tar.gz"));
    }
    for cpu in ARCHES {
        files.extend(linux_packages(p, cpu).map(|(_, file)| file));
        if p.repo == CORE {
            files.insert(format!("provenance-core-packages-linux-{cpu}.json"));
        }
        for os in ["linux", "windows"] {
            let prefix = if p.repo == CORE { "" } else { "desktop-" };
            files.insert(format!("provenance-{prefix}{os}-{cpu}.json"));
        }
        let product = if p.repo == CORE { "cli" } else { "desktop" };
        files.insert(format!("mcbtodo-{product}-windows-{cpu}.zip"));
    }
    files
}

pub(super) fn base_files(p: &Product, sdk: &str) -> BTreeSet<String> {
    let mut files = filenames(p, sdk);
    files.extend(
        files
            .iter()
            .map(|name| format!("{name}.sha256"))
            .collect::<Vec<_>>(),
    );
    files.insert("SHA256SUMS".into());
    files
}

fn linked(row: &Value, rows: &Table, wanted: BTreeSet<String>) -> Result<()> {
    let table = row["asset_sha256"]
        .as_object()
        .context("missing provenance assets")?;
    ensure!(
        table.len() == wanted.len()
            && wanted.iter().all(|name| rows
                .get(name)
                .is_some_and(|h| table.get(name).and_then(Value::as_str) == Some(h.as_str()))),
        "provenance checksum or file set mismatch"
    );
    Ok(())
}

pub(super) fn native(pair: &Pair, p: &Product) -> Result<()> {
    let mut raw = filenames(p, &pair.sdk);
    let indexed = p.dist.join(super::catalog::NAME).is_file();
    if indexed {
        raw.retain(|n| !n.ends_with(".zip"));
    }
    let mut required = base_files(p, &pair.sdk);
    required.remove("SHA256SUMS");
    let dir = &p.dist;
    let rows = if indexed {
        hashes(dir, &raw)?
    } else {
        check(
            dir,
            "SHA256SUMS",
            if p.repo == CORE { &required } else { &raw },
        )?
    };
    for name in &raw {
        let sidecar = fs::read_to_string(dir.join(format!("{name}.sha256")))?;
        ensure!(
            parse(&sidecar)? == Table::from([(name.clone(), rows[name].clone())]),
            "bad sidecar {name}"
        );
    }
    for cpu in ARCHES {
        for os in ["linux", "windows"] {
            let prefix = if p.repo == CORE { "" } else { "desktop-" };
            let platform = format!("{os}-{cpu}");
            let record = json(&dir.join(format!("provenance-{prefix}{platform}.json")))?;
            ensure!(
                record["repository"] == p.repo
                    && record["tag"] == p.tag()
                    && record["commit"] == p.sha
                    && record["platform"] == platform
                    && record["profile"] == "release"
                    && record["workspace_ipc"] == mcbtodo_client::WORKSPACE_IPC
                    && record["workspace_contract"] == mcbtodo_client::WORKSPACE_CONTRACT,
                "wrong {platform} release identity or IPC"
            );
            let mut set = BTreeSet::new();
            if p.repo == CORE {
                ensure!(
                    record["versions"]["mcbtodo"] == p.version
                        && record["versions"]["mcbtodo-client"] == pair.sdk,
                    "core or SDK version mismatch"
                );
                if os == "linux" {
                    set.extend([
                        format!("mcbtodo-client-{}.tar.gz", pair.sdk),
                        format!("mcbtodo-{platform}.tar.gz"),
                    ]);
                    let sys = json(&dir.join(format!("provenance-core-packages-{platform}.json")))?;
                    ensure!(
                        sys["inputs"]["mcbtodo"] == record
                            && sys["binary_sha256"] == record["binary_sha256"],
                        "core system package provenance differs"
                    );
                    linked(&sys, &rows, system_files(&raw, cpu))?;
                } else {
                    set.insert(format!("mcbtodo-cli-{platform}.zip"));
                }
            } else {
                ensure!(
                    record["version"] == p.version && record["sdk"] == pair.sdk,
                    "Desktop or SDK mismatch"
                );
                if os == "linux" {
                    set.extend(system_files(&raw, cpu));
                    set.extend([
                        format!("mcbtodo-desktop-{}-source.tar.gz", p.version),
                        format!("mcbtodo-desktop-{platform}.tar.gz"),
                    ]);
                } else {
                    set.insert(format!("mcbtodo-desktop-{platform}.zip"));
                }
            }
            if indexed && os == "windows" {
                super::windows::check_payload(p, cpu, &record)?;
            } else {
                linked(&record, &rows, set)?;
            }
        }
    }
    Ok(())
}

fn system_files(raw: &BTreeSet<String>, cpu: &str) -> BTreeSet<String> {
    let suffix = if cpu == "x86_64" {
        "_amd64.deb"
    } else {
        "_arm64.deb"
    };
    raw.iter()
        .filter(|n| n.ends_with(suffix) || n.ends_with(&format!(".{cpu}.rpm")))
        .cloned()
        .collect()
}

pub(super) fn pin(core: &Product) -> Result<Value> {
    let mut hashes = Table::new();
    for cpu in ARCHES {
        let name = format!("mcbtodo-linux-{cpu}.tar.gz");
        hashes.insert(name.clone(), crate::linux_dist::asset(&core.dist, &name)?);
        let meta = json(&core.dist.join(format!("provenance-windows-{cpu}.json")))?;
        let binary = field(&meta["binary_sha256"], "mcbtodo.exe")?;
        ensure!(
            checked_hex(binary, 64),
            "invalid Windows executable checksum"
        );
        hashes.insert(format!("mcbtodo-cli-windows-{cpu}.exe"), binary.to_owned());
    }
    Ok(json!({"version":core.version,"sha256":hashes}))
}

pub(super) fn fixture(pair: &Pair) -> Result<()> {
    let seen = json(&pair.desktop.root.join("tests/core-release.json"))?;
    let mut expected = pin(&pair.core)?;
    // An immutable tag from before MSIX carries hashes of CI inputs. Validate
    // those pins against the retained native records, not against new tags.
    if seen["sha256"]
        .get("mcbtodo-cli-windows-x86_64.zip")
        .is_some()
    {
        let hashes = expected["sha256"]
            .as_object_mut()
            .context("missing core hashes")?;
        for cpu in ARCHES {
            hashes.remove(&format!("mcbtodo-cli-windows-{cpu}.exe"));
            let name = format!("mcbtodo-cli-windows-{cpu}.zip");
            let meta = json(
                &pair
                    .core
                    .dist
                    .join(format!("provenance-windows-{cpu}.json")),
            )?;
            let hash = field(&meta["asset_sha256"], &name)?;
            ensure!(checked_hex(hash, 64), "bad original Windows build pin");
            hashes.insert(name, json!(hash));
        }
    }
    ensure!(seen == expected, "Desktop pins a different native core");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_lists_are_closed_and_unique() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let files = BTreeSet::from(["file".into()]);
        fs::write(dir.join("file"), "a")?;
        save(dir, "SUMS", &files)?;
        let s = fs::read_to_string(dir.join("SUMS"))?;
        check(dir, "SUMS", &files)?;
        for bad in [
            s.repeat(2),
            s.replace("file", "../outside"),
            s.replace("file", "-a"),
            s.replace("  ", " "),
        ] {
            assert!(parse(&bad).is_err());
        }
        fs::write(dir.join("file"), "b")?;
        assert!(check(dir, "SUMS", &files).is_err());
        Ok(())
    }

    #[test]
    fn no_ambiguous_names_or_paths() {
        for bad in [
            "",
            ".",
            "/x",
            "-q",
            "foo?name=bar",
            "x\nx",
            "a\\b",
            "p/../a",
            "[c]",
            "x\u{0}",
        ] {
            assert!(!safe_name(bad));
        }
    }
}
