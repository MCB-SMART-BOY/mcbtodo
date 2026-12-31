//! GitHub releases are resumable only by exact tag, identity and file digest.
use super::{
    Pair, Product, actions, catalog,
    checks::{self, Table},
    io::*,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub(super) fn by_tag(p: &Product, tag: &str) -> Result<Option<Value>> {
    let mut result = None;
    for n in 1..=20 {
        let page = get(&format!("repos/{}/releases?per_page=100&page={n}", p.repo))?;
        let list = page.as_array().context("expected release list")?;
        for r in list.iter().filter(|r| r["tag_name"] == tag) {
            ensure!(result.is_none(), "multiple releases for {tag}");
            result = Some(r.clone());
        }
        if list.len() < 100 {
            return Ok(result);
        }
    }
    anyhow::bail!("cannot establish unique release")
}

pub(super) fn read(p: &Product, release: u64, tag: &str) -> Result<Value> {
    let r = get(&format!("repos/{}/releases/{release}", p.repo))?;
    ensure!(
        id(&r)? == release && r["tag_name"] == tag && r["prerelease"] == false,
        "release changed"
    );
    Ok(r)
}

// The annotated tag already exists. Supplying its old SHA as target_commitish
// needlessly invokes GitHub's workflow-file check after a coordinator repair.
fn draft_payload(tag: &str, title: &str, notes: &str) -> Value {
    json!({
        "tag_name": tag,
        "name": title,
        "body": notes,
        "draft": true,
        "prerelease": false
    })
}

pub(super) fn create(p: &Product, tag: &str, title: &str, notes: &str) -> Result<Value> {
    actions::require_tag(p, tag)?;
    let created = write_api(
        "POST",
        &format!("repos/{}/releases", p.repo),
        &draft_payload(tag, title, notes),
    )?;
    let r = read(p, id(&created)?, tag)?;
    actions::require_tag(p, tag)?;
    ensure!(
        r["draft"] == true && r["name"] == title && r["body"] == notes,
        "unexpected draft"
    );
    Ok(r)
}

pub(super) fn index(r: &Value) -> Result<BTreeMap<String, &Value>> {
    let mut entries = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for asset in r["assets"].as_array().context("expected assets")? {
        let name = field(asset, "name")?;
        let hash = field(asset, "digest")?
            .strip_prefix("sha256:")
            .context("missing SHA-256")?;
        ensure!(
            checks::safe_name(name)
                && checked_hex(hash, 64)
                && asset["state"] == "uploaded"
                && asset["size"].as_u64().is_some_and(|n| n > 0)
                && ids.insert(id(asset)?)
                && entries.insert(name.to_owned(), asset).is_none(),
            "invalid or duplicate asset {name}"
        );
    }
    Ok(entries)
}

fn matches(asset: &Value, hash: &str, path: &Path) -> Result<()> {
    ensure!(
        asset["digest"] == format!("sha256:{hash}") && asset["size"] == path.metadata()?.len(),
        "conflicting public or draft file {}. No overwrite.",
        path.display()
    );
    Ok(())
}

pub(super) fn missing(r: &Value, dir: &Path, files: &Table, strict: bool) -> Result<Vec<String>> {
    let existing = index(r)?;
    if strict {
        ensure!(
            existing.keys().all(|name| files.contains_key(name)),
            "unexpected draft contents"
        );
    }
    let mut new = Vec::new();
    for (name, h) in files {
        if let Some(a) = existing.get(name) {
            ensure!(
                digest(&dir.join(name))? == *h,
                "local artifact changed: {name}"
            );
            matches(a, h, &dir.join(name))?;
        } else {
            new.push(name.clone());
        }
    }
    // A partial delivery must not advertise a complete checksum table.
    new.sort_by_key(|n| n.starts_with("SHA256SUMS"));
    Ok(new)
}

pub(super) fn send(p: &Product, r: &Value, dir: &Path, files: &Table) -> Result<Value> {
    let draft = r["draft"].as_bool().context("draft flag")?;
    let tag = field(r, "tag_name")?;
    let release = id(r)?;
    let mut current = read(p, release, tag)?;
    ensure!(
        current["draft"] == draft && current["name"] == r["name"] && current["body"] == r["body"],
        "release changed"
    );
    let todo = missing(&current, dir, files, draft)?;
    actions::require_tag(p, tag)?;
    for name in todo {
        let path = dir.join(&name);
        ensure!(digest(&path)? == files[&name], "input changed");
        println!("Uploading {} {tag} {name}", p.repo);
        let result = upload(p.repo, release, &path, &name);
        current = read(p, release, tag)?;
        ensure!(
            current["draft"] == draft
                && current["name"] == r["name"]
                && current["body"] == r["body"],
            "release changed during upload"
        );
        let remote = index(&current)?;
        let Some(asset) = remote.get(&name) else {
            result?;
            anyhow::bail!("unconfirmed upload {name}. Inspect upstream before resuming");
        };
        matches(asset, &files[&name], &path)?;
    }
    ensure!(
        missing(&current, dir, files, draft)?.is_empty(),
        "incomplete upload"
    );
    Ok(current)
}

pub(super) fn get_public(p: &Product) -> Result<Value> {
    let r = get(&format!("repos/{}/releases/tags/{}", p.repo, p.tag()))?;
    ensure!(
        r["draft"] == false && r["prerelease"] == false && r["tag_name"] == p.tag(),
        "unexpected release"
    );
    Ok(r)
}

pub(super) fn public(pair: &Pair, p: &Product) -> Result<()> {
    let r = get_public(p)?;
    let all = index(&r)?;
    let temp = tempfile::tempdir_in(pair.tmp.path())?;
    let files: Vec<_> = all.iter().collect();
    for part in files.chunks(4) {
        std::thread::scope(|s| -> Result<()> {
            let jobs: Vec<_> = part
                .iter()
                .map(|&(name, &a)| {
                    let file = temp.path().join(name);
                    s.spawn(move || -> Result<()> {
                        let url = format!(
                            "https://github.com/{}/releases/download/{}/{name}",
                            p.repo,
                            p.tag()
                        );
                        ensure!(a["browser_download_url"] == url, "untrusted download URL");
                        download(&url, &file, false)?;
                        matches(a, &digest(&file)?, &file)?;
                        Ok(())
                    })
                })
                .collect();
            for job in jobs {
                job.join()
                    .map_err(|_| anyhow::anyhow!("download worker failed"))??;
            }
            Ok(())
        })?;
    }
    catalog::restore(p, &pair.sdk, temp.path())?;
    for n in checks::names(temp.path())? {
        let target = p.dist.join(&n);
        let fresh = temp.path().join(&n);
        if target.try_exists()? {
            ensure!(
                digest(&fresh)? == digest(&target)?,
                "public copy changed: {n}"
            );
        } else {
            fs::rename(fresh, target)?;
        }
    }
    let mut receipts = BTreeMap::new();
    for (n, a) in all {
        receipts.insert(
            n,
            json!({"id":id(a)?,"bytes":a["size"],"digest":a["digest"]}),
        );
    }
    pair.record(
        "public files",
        json!({"repository":p.repo,"id":id(&r)?,"count":receipts.len(),"files":receipts}),
    )
}

pub(super) fn supplement(p: &Product, dir: &Path, files: &BTreeSet<String>) -> Result<()> {
    let r = get_public(p)?;
    let hashes = checks::hashes(dir, files)?;
    let verified = send(p, &r, dir, &hashes)?;
    for name in files {
        let path = p.dist.join(name);
        let url = format!(
            "https://github.com/{}/releases/download/{}/{name}",
            p.repo,
            p.tag()
        );
        download(&url, &path, false)?;
        matches(index(&verified)?[name], &digest(&path)?, &path)?;
    }
    Ok(())
}

pub(super) fn notes(p: &Product, pair: &Pair) -> String {
    catalog::notes(p, pair, false)
}

pub(super) fn owned(p: &Product, pair: &Pair, r: &Value) -> Result<bool> {
    if r["body"] == notes(p, pair) {
        return Ok(true);
    }
    catalog::matches_notes(p, pair, r)
}

pub(super) fn release(pair: &Pair, p: &Product) -> Result<()> {
    let tag = p.tag();
    let title = format!("{} {tag}", p.repo.split_once('/').unwrap().1);
    let body = notes(p, pair);
    if p.dist.join(catalog::NAME).is_file() {
        let r = get_public(p)?;
        ensure!(
            owned(p, pair, &r)? && index(&r)?.contains_key(catalog::NAME),
            "unexpected indexed release"
        );
        return Ok(());
    }
    let names = checks::base_files(p, &pair.sdk);
    let files = checks::hashes(&p.dist, &names)?;
    let r = match by_tag(p, &tag)? {
        None => create(p, &tag, &title, &body)?,
        Some(v) => v,
    };
    if r["draft"] == true {
        ensure!(
            r["name"] == title && r["body"] == body,
            "refusing to adopt another draft"
        );
        let completed = send(p, &r, &p.dist, &files)?;
        // Draft bytes must be available through the actual API, too.
        let tmp = tempfile::NamedTempFile::new()?;
        for (name, a) in index(&completed)? {
            download_api(
                &format!("repos/{}/releases/assets/{}", p.repo, id(a)?),
                tmp.path(),
                &files[&name],
            )?;
        }
        actions::require_tag(p, &tag)?;
        let verified = read(p, id(&r)?, &tag)?;
        ensure!(
            verified["draft"] == true
                && verified["body"] == body
                && verified["name"] == title
                && missing(&verified, &p.dist, &files, true)?.is_empty(),
            "draft changed before publication"
        );
        write_api(
            "PATCH",
            &format!("repos/{}/releases/{}", p.repo, id(&r)?),
            &json!({"draft":false,"make_latest":"true"}),
        )?;
    }
    let public = get_public(p)?;
    ensure!(
        id(&r)? == id(&public)? && missing(&public, &p.dist, &files, false)?.is_empty(),
        "unexpected or incomplete public release"
    );
    pair.record(
        "published",
        json!({"id":id(&r)?,"repository":p.repo,"base_files":names.len()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_reference_existing_tags_without_requesting_a_new_target() {
        for tag in ["v0.12.5", "android-v0.17.1"] {
            let request = draft_payload(tag, "title", "notes");
            assert_eq!(request["tag_name"], tag);
            assert_eq!(request["name"], "title");
            assert_eq!(request["body"], "notes");
            assert_eq!(request["draft"], true);
            assert_eq!(request["prerelease"], false);
            assert!(request.get("target_commitish").is_none());
        }
    }

    #[test]
    fn partial_upload_reuses_identical_bytes_and_rejects_conflicts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("a"), "a")?;
        let a = digest(&dir.path().join("a"))?;
        let files = Table::from([
            ("a".into(), a.clone()),
            ("b".into(), "0".repeat(64)),
            ("SHA256SUMS".into(), "1".repeat(64)),
        ]);
        let r = json!({"assets":[{"id":1,"name":"a","size":1,"state":"uploaded","digest":format!("sha256:{a}")}]});
        assert_eq!(missing(&r, dir.path(), &files, true)?, ["b", "SHA256SUMS"]);
        fs::write(dir.path().join("a"), "b")?;
        assert!(missing(&r, dir.path(), &files, true).is_err());
        let mut changed = r.clone();
        changed["assets"][0]["state"] = json!("starter");
        assert!(index(&changed).is_err());
        changed["assets"] = json!([r["assets"][0], r["assets"][0]]);
        assert!(index(&changed).is_err());
        Ok(())
    }
}
