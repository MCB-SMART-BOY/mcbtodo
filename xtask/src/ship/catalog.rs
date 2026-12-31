//! One readable download index per release. The first section is the same
//! name → SHA-256 table displayed on the release page. The remaining records
//! retain the original build evidence, including signed Windows line endings.
mod finalize;
mod notes;
#[cfg(test)]
mod tests;
use super::{ARCHES, CORE, Pair, Product, actions, assets, checks, io::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub(super) use finalize::finish;
pub(super) use notes::{matches_notes, notes};
pub(super) const NAME: &str = "SHA256SUMS.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    sha256: checks::Table,
    repository: String,
    tag: String,
    commit: String,
    records: BTreeMap<String, Record>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ending: String,
    data: Box<RawValue>,
}

impl Record {
    fn from_file(dir: &Path, name: &str) -> Result<Self> {
        let file = dir.join(name);
        let text = fs::read_to_string(&file)?;
        let (data, ending) = if name.ends_with(".json") {
            let json: Box<RawValue> = serde_json::from_str(&text)?;
            let tail = text
                .strip_prefix(json.get())
                .context("noncanonical record")?;
            (json, tail.to_owned())
        } else {
            (serde_json::value::to_raw_value(&text)?, String::new())
        };
        Ok(Self {
            sha256: digest(&file)?,
            ending,
            data,
        })
    }

    fn contents(&self, name: &str) -> Result<String> {
        ensure!(
            matches!(self.ending.as_str(), "" | "\n" | "\r\n"),
            "invalid record ending"
        );
        if name.ends_with(".json") {
            Ok(format!("{}{}", self.data.get(), self.ending))
        } else {
            Ok(serde_json::from_str(self.data.get())?)
        }
    }
}

struct Layout {
    downloads: BTreeSet<String>,
    records: BTreeSet<String>,
    obsolete: BTreeSet<String>,
}

impl Layout {
    fn new(p: &Product, sdk: &str, legacy_msi: bool) -> Self {
        let kind = if p.repo == CORE { "cli" } else { "desktop" };
        let base = checks::base_files(p, sdk);
        let mut downloads: BTreeSet<_> = base
            .iter()
            .filter(|n| n.ends_with(".tar.gz") || n.ends_with(".rpm") || n.ends_with(".deb"))
            .cloned()
            .collect();
        let mut records: BTreeSet<_> = base
            .iter()
            .filter(|n| n.ends_with(".json"))
            .cloned()
            .collect();
        let mut obsolete: BTreeSet<_> = base.difference(&downloads).cloned().collect();
        records.insert("provenance-windows-msix.json".into());
        obsolete.insert("SHA256SUMS-windows-msix".into());
        downloads.extend([
            format!("mcbtodo-{kind}-windows.msixbundle"),
            "mcbtodo-windows-msix.cer".into(),
        ]);
        if legacy_msi {
            obsolete.insert("SHA256SUMS-windows-msi".into());
        }
        for cpu in ARCHES {
            let stem = format!("mcbtodo-{kind}-windows-{cpu}");
            downloads.insert(format!("{stem}.msix"));
            if legacy_msi {
                downloads.insert(format!("{stem}.msi"));
                records.insert(format!("provenance-msi-windows-{cpu}.json"));
                obsolete.extend([
                    format!("{stem}.msi.sha256"),
                    format!("provenance-msi-windows-{cpu}.json.sha256"),
                ]);
                if p.repo == CORE {
                    records.insert(format!("{stem}.winget.yaml"));
                    obsolete.insert(format!("{stem}.winget.yaml.sha256"));
                }
            }
        }
        if p.repo != CORE {
            records.insert("provenance-android.json".into());
            obsolete.insert("SHA256SUMS-android".into());
            downloads.insert(format!("mcbtodo-android-{}.apk", p.version));
        }
        obsolete.extend(records.iter().cloned());
        Self {
            downloads,
            records,
            obsolete,
        }
    }

    fn check_names(&self, names: &BTreeSet<String>) -> Result<()> {
        ensure!(
            self.downloads.is_subset(names)
                && names
                    .iter()
                    .all(|n| n == NAME || self.downloads.contains(n) || self.obsolete.contains(n)),
            "unexpected release contents"
        );
        Ok(())
    }
}

impl Catalog {
    fn build(p: &Product, layout: &Layout, dir: &Path) -> Result<Self> {
        let mut records = BTreeMap::new();
        for n in &layout.records {
            records.insert(n.clone(), Record::from_file(dir, n)?);
        }
        Ok(Self {
            sha256: checks::hashes(dir, &layout.downloads)?,
            repository: p.repo.into(),
            tag: p.tag(),
            commit: p.sha.clone(),
            records,
        })
    }

    fn verify(&self, p: &Product, layout: &Layout, dir: &Path) -> Result<()> {
        ensure!(
            self.repository == p.repo && self.tag == p.tag() && self.commit == p.sha,
            "wrong release index identity"
        );
        ensure!(
            self.sha256 == checks::hashes(dir, &layout.downloads)?,
            "download checksum mismatch"
        );
        ensure!(
            self.records.keys().eq(layout.records.iter()),
            "unexpected build record names"
        );
        for (name, record) in &self.records {
            let path = dir.join(name);
            let content = record.contents(name)?;
            if path.try_exists()? {
                ensure!(
                    fs::read_to_string(&path)? == content,
                    "conflicting build record {name}"
                );
            } else {
                fs::write(&path, content)?;
            }
            ensure!(
                record.sha256 == digest(&path)?,
                "changed build record {name}"
            );
        }
        Ok(())
    }
}

// Restore only named evidence in a fresh download directory. Do not extract
// executables from a manifest or take any paths from untrusted JSON.
pub(super) fn restore(p: &Product, sdk: &str, dir: &Path) -> Result<()> {
    let file = dir.join(NAME);
    if !file.try_exists()? {
        return Ok(());
    }
    ensure!(
        file.metadata()?.len() <= 4 * 1024 * 1024,
        "oversized release index"
    );
    let names = checks::names(dir)?;
    let layout = Layout::new(p, sdk, names.iter().any(|n| n.ends_with(".msi")));
    layout.check_names(&names)?;
    let catalog: Catalog = serde_json::from_slice(&fs::read(file)?)?;
    catalog.verify(p, &layout, dir)?;
    for (name, h) in catalog
        .sha256
        .iter()
        .map(|(n, h)| (n, h.as_str()))
        .chain(catalog.records.iter().map(|(n, r)| (n, r.sha256.as_str())))
    {
        if layout.obsolete.contains(&format!("{name}.sha256")) {
            let sidecar = dir.join(format!("{name}.sha256"));
            let line = format!("{h}  {name}\n");
            if sidecar.try_exists()? {
                ensure!(
                    fs::read_to_string(&sidecar)? == line,
                    "changed sidecar {name}"
                );
            } else {
                fs::write(sidecar, line)?;
            }
        }
    }
    super::windows::restore_sums(p, dir)?;
    if p.repo != CORE {
        let sums = "SHA256SUMS-android";
        let names = BTreeSet::from([
            "provenance-android.json".into(),
            format!("mcbtodo-android-{}.apk", p.version),
        ]);
        if dir.join(sums).try_exists()? {
            checks::check(dir, sums, &names)?;
        } else {
            checks::save(dir, sums, &names)?;
        }
    }
    Ok(())
}

// The Linux pair workflow downloads only one architecture. Materialize the
// record and checksums the existing packaging commands consume in that folder.
pub(crate) fn linux_inputs(
    dir: &Path,
    desktop: bool,
    tag: &str,
    sha: &str,
    arch: &str,
) -> Result<()> {
    let file = dir.join(NAME);
    if !file.try_exists()? {
        return Ok(());
    }
    ensure!(
        file.symlink_metadata()?.is_file() && file.metadata()?.len() <= 4 * 1024 * 1024,
        "invalid Linux release index"
    );
    let c: Catalog = serde_json::from_slice(&fs::read(file)?)?;
    let (repo, prefix) = if desktop {
        (super::DESKTOP, "desktop-")
    } else {
        (CORE, "")
    };
    ensure!(
        ARCHES.contains(&arch) && c.repository == repo && c.tag == tag && c.commit == sha,
        "wrong Linux release identity"
    );
    let record = format!("provenance-{prefix}linux-{arch}.json");
    let meta = c.records.get(&record).context("missing Linux record")?;
    let write = |file: &Path, text: &str| -> Result<()> {
        if file.try_exists()? {
            ensure!(
                file.symlink_metadata()?.is_file() && fs::read_to_string(file)? == text,
                "conflicting Linux release record"
            );
        } else {
            use std::io::Write;
            fs::File::create_new(file)?.write_all(text.as_bytes())?;
        }
        Ok(())
    };
    write(&dir.join(&record), &meta.contents(&record)?)?;
    ensure!(
        digest(&dir.join(&record))? == meta.sha256,
        "Linux record checksum mismatch"
    );
    write(
        &dir.join(format!("{record}.sha256")),
        &format!("{}  {record}\n", meta.sha256),
    )?;
    for name in checks::names(dir)? {
        if name.ends_with(".tar.gz") || name.ends_with(".deb") || name.ends_with(".rpm") {
            let h = c.sha256.get(&name).context("missing Linux package")?;
            ensure!(
                digest(&dir.join(&name))? == *h,
                "Linux package checksum mismatch: {name}"
            );
            write(
                &dir.join(format!("{name}.sha256")),
                &format!("{h}  {name}\n"),
            )?;
        }
    }
    Ok(())
}
