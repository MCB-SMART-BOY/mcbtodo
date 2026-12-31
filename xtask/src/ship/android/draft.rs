use super::*;
use anyhow::bail;

fn title(pair: &Pair) -> String {
    format!(
        "mcbtodo ship {} · {} + {}",
        pair.android_tag(),
        pair.core.sha,
        pair.desktop.sha
    )
}

fn validate(pair: &Pair, r: &Value) -> Result<Value> {
    ensure!(
        r["name"] == title(pair)
            && r["draft"] == true
            && r["prerelease"] == false
            && r["tag_name"] == pair.android_tag(),
        "refusing to adopt another Android release"
    );
    let proof: Value = serde_json::from_str(field(r, "body")?)?;
    ensure!(
        proof["tag"] == pair.android_tag()
            && proof["source"]["mcbtodo"] == pair.core.sha
            && proof["source"]["mcbtodo-desktop"] == pair.desktop.sha,
        "wrong Android draft sources"
    );
    Ok(proof)
}

fn stage(pair: &Pair, old: Option<Value>, dir: &Path, crates: &Table) -> Result<Value> {
    let p = &pair.core;
    let name = apk_name(pair);
    let tag = pair.android_tag();
    let existing = old.as_ref().map(|r| validate(pair, r)).transpose()?;
    let ready = old
        .as_ref()
        .map(assets::index)
        .transpose()?
        .is_some_and(|m| !m.is_empty());
    let file = dir.join(&name);
    let proof = if ready {
        let r = old.as_ref().unwrap();
        let files = assets::index(r)?;
        ensure!(
            files.len() == 1 && files.contains_key(&name),
            "unexpected Android draft files"
        );
        let expected = existing.unwrap();
        let sha = field(&expected["artifacts"][0], "sha256")?;
        download_api(
            &format!("repos/{}/releases/assets/{}", p.repo, id(files[&name])?),
            &file,
            sha,
        )?;
        expected
    } else {
        build(pair, dir)?
    };
    // Keep the proof with the private draft so a new runner can finish an
    // interrupted transfer without regenerating a different signed binary.
    let body = serde_json::to_string(&proof)?;
    fs::write(
        dir.join(PROOF),
        format!("{}\n", serde_json::to_string_pretty(&proof)?),
    )?;
    checks::save(dir, SUMS, &BTreeSet::from([PROOF.to_owned(), name.clone()]))?;
    verify(pair, dir, crates)?;
    let r = match old {
        None => assets::create(p, &tag, &title(pair), &body)?,
        Some(r) if ready => r,
        Some(r) => {
            let current = assets::read(p, id(&r)?, &tag)?;
            validate(pair, &current)?;
            ensure!(
                assets::index(&current)?.is_empty() && current["body"] == r["body"],
                "draft changed"
            );
            write_api(
                "PATCH",
                &format!("repos/{}/releases/{}", p.repo, id(&r)?),
                &json!({"body":body}),
            )?
        }
    };
    ensure!(validate(pair, &r)? == proof, "changed Android draft");
    let files = Table::from([(name, digest(&file)?)]);
    assets::send(p, &r, dir, &files)
}

pub(super) fn deliver(pair: &Pair, crates: &Table) -> Result<()> {
    let tag = pair.android_tag();
    let old = assets::by_tag(&pair.core, &tag)?;
    let name = apk_name(pair);
    let names = BTreeSet::from([name.clone(), PROOF.to_owned(), SUMS.to_owned()]);
    if old.is_none() {
        let r = assets::get_public(&pair.desktop)?;
        let public = assets::index(&r)?;
        let n = names.iter().filter(|f| public.contains_key(*f)).count();
        if public.contains_key(super::super::catalog::NAME) {
            ensure!(public.contains_key(&name), "missing public APK");
            return verify(pair, &pair.desktop.dist, crates);
        }
        if n == names.len() {
            for f in &names {
                let url = format!(
                    "https://github.com/{}/releases/download/{}/{f}",
                    pair.desktop.repo,
                    pair.desktop.tag()
                );
                let path = pair.desktop.dist.join(f);
                download(&url, &path, false)?;
                ensure!(
                    public[f]["digest"] == format!("sha256:{}", digest(&path)?),
                    "public APK changed"
                );
            }
            return verify(pair, &pair.desktop.dist, crates);
        }
        if n > 0 {
            bail!("partial Android upload without its original private draft");
        }
    }
    let dir = tempfile::tempdir()?;
    let draft = stage(pair, old, dir.path(), crates)?;
    let asset = assets::index(&draft)?[&name];
    let asset_id = id(asset)?;
    let sha = digest(&dir.path().join(&name))?;
    let check = tempfile::NamedTempFile::new()?;
    download_api(
        &format!("repos/{}/releases/assets/{asset_id}", pair.core.repo),
        check.path(),
        &sha,
    )?;
    signing_identity(check.path())?;
    let inputs = json!({"asset_id":asset_id.to_string(),"sha256":sha});
    let run = actions::dispatch(
        pair,
        &pair.core,
        "android-device.yml",
        &format!("Android {asset_id} / {sha}"),
        inputs,
        1,
    )?;
    assets::supplement(&pair.desktop, dir.path(), &names)?;
    verify(pair, &pair.desktop.dist, crates)?;
    let current = assets::read(&pair.core, id(&draft)?, &tag)?;
    validate(pair, &current)?;
    let files = assets::index(&current)?;
    ensure!(
        current["body"] == draft["body"]
            && files.len() == 1
            && files
                .get(&name)
                .is_some_and(|a| a["id"] == asset_id && a["digest"] == format!("sha256:{sha}")),
        "draft changed, leaving it intact"
    );
    // The one disposable draft belongs to this exact published and device-tested
    // APK. Never delete a tag, a public release, or an unrelated draft.
    write_api(
        "DELETE",
        &format!("repos/{}/releases/{}", pair.core.repo, id(&draft)?),
        &Value::Null,
    )?;
    ensure!(
        assets::by_tag(&pair.core, &tag)?.is_none(),
        "private draft cleanup incomplete"
    );
    actions::require_tag(&pair.core, &tag)?;
    pair.record(
        "android delivered",
        json!({"run":run,"apk_sha256":sha,"temporary_asset":asset_id}),
    )
}
