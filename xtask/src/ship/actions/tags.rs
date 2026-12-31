//! Each repository binds both distribution tags while the reviewed source is
//! still main. A subsequent coordinator repair only reads the original refs.
use super::*;

fn tag_names(pair: &Pair, p: &Product) -> [String; 2] {
    [p.tag(), pair.android_tag()]
}

fn remote_tags(p: &Product, names: &[String; 2]) -> Result<[Option<Tag>; 2]> {
    Ok([
        tag_target(p, &names[0], true)?,
        tag_target(p, &names[1], true)?,
    ])
}

fn can_create(p: &Product, remote: &[Option<Tag>; 2]) -> Result<bool> {
    match remote {
        [None, None] if p.coordinator.is_none() => Ok(true),
        [Some(version), Some(android)] if version.commit == p.sha && android.commit == p.sha => {
            Ok(false)
        }
        _ => bail!(
            "{}: incomplete or conflicting release and Android tags. Inspect both refs before resuming. Never retag.",
            p.repo
        ),
    }
}

pub(in crate::ship) fn check_tag_pair(pair: &Pair, p: &Product) -> Result<()> {
    can_create(p, &remote_tags(p, &tag_names(pair, p))?)?;
    Ok(())
}

fn prepare(p: &Product, names: &[String; 2], create: bool) -> Result<()> {
    for name in names {
        let missing = git(&p.root, &["tag", "--list", name])?.is_empty();
        if create {
            ensure!(missing, "unexpected local tag {name}");
            git(
                &p.root,
                &[
                    "tag",
                    "-a",
                    name,
                    &p.sha,
                    "-m",
                    &format!("mcbtodo ship {name}"),
                ],
            )?;
        } else if missing {
            let reference = format!("refs/tags/{name}");
            git(
                &p.root,
                &[
                    "fetch",
                    "--no-tags",
                    &format!("https://github.com/{}.git", p.repo),
                    &format!("{reference}:{reference}"),
                ],
            )?;
        }
    }
    Ok(())
}

fn push_pair(cmd: &mut Command, url: &str, names: &[String; 2]) -> Result<()> {
    // No force, wildcard, fallback to separate pushes, or retry after an
    // ambiguous response. Two tags are below GitHub's push event limit.
    cmd.args(["--atomic", url]);
    for name in names {
        cmd.arg(format!("refs/tags/{name}:refs/tags/{name}"));
    }
    run(cmd)
}

fn verify(p: &Product, names: &[String; 2], remote: &[Option<Tag>; 2]) -> Result<()> {
    for (name, tag) in names.iter().zip(remote) {
        let tag = tag
            .as_ref()
            .with_context(|| format!("{} missing {name}", p.repo))?;
        let reference = format!("refs/tags/{name}");
        ensure!(
            tag.commit == p.sha
                && git(&p.root, &["rev-parse", &reference])? == tag.object
                && git(&p.root, &["rev-parse", &format!("{reference}^{{commit}}")])? == p.sha,
            "{} annotated tag {name} changed",
            p.repo
        );
    }
    Ok(())
}

pub(in crate::ship) fn release_tags(pair: &Pair, p: &Product) -> Result<()> {
    p.require_clean()?;
    let names = tag_names(pair, p);
    let before = remote_tags(p, &names)?;
    let create = can_create(p, &before)?;
    prepare(p, &names, create)?;
    main_at(p, p.main_revision())?;
    if create {
        let result = push_pair(
            &mut push_command(p)?,
            &format!("https://github.com/{}.git", p.repo),
            &names,
        );
        // Even if the transport failed, only these exact annotated objects
        // can confirm the write. Never infer success from just one of them.
        let observed = remote_tags(p, &names)?;
        verify(p, &names, &observed).with_context(|| {
            format!(
                "tag transaction not confirmed (push ok: {}). Inspect before resuming",
                result.is_ok()
            )
        })?;
    } else {
        verify(p, &names, &before)?;
    }
    for tag in names {
        pair.record(
            "tag verified",
            json!({"repo":p.repo,"tag":tag,"reused":!create}),
        )?;
    }
    Ok(())
}

pub(in crate::ship) fn verify_release_tags(pair: &Pair, p: &Product) -> Result<()> {
    p.require_clean()?;
    main_at(p, p.main_revision())?;
    let names = tag_names(pair, p);
    verify(p, &names, &remote_tags(p, &names)?)
}

#[cfg(test)]
mod tests;
