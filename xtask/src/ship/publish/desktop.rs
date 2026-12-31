//! The four archive digests and SDK registry checksums do not exist until
//! the core succeeds. Materialize only those generated inputs on Desktop.
use super::*;
use std::{collections::BTreeSet, process::Stdio};

const FILES: [&str; 6] = [
    "tests/core-release.json",
    "Cargo.lock",
    "android/Cargo.lock",
    "android/shell/Cargo.lock",
    "android/gpui-test/Cargo.lock",
    "android/history-tests/Cargo.lock",
];

fn message(base: &str) -> String {
    format!("chore(release): bind published core and SDK for {base}")
}

/// A release branch can hold metadata that requires an as-yet unpublished
/// SDK. It must be exactly one reviewed commit ahead of the still-green main.
/// Re-read both remote heads immediately before the ordinary fast-forward.
fn validate_candidate(root: &Path, approved: &str, main: &str, tip: &str) -> Result<()> {
    ensure!(
        checked_hex(main, 40)
            && checked_hex(approved, 40)
            && approved == tip
            && git(root, &["log", "-1", "--format=%P", approved])? == main,
        "Desktop release candidate or its main parent changed. Re-plan before publishing"
    );
    Ok(())
}

fn check_source(p: &Product, approved: &str, main: &str) -> Result<()> {
    if approved == main {
        return Ok(());
    }
    let tag = p.tag();
    let r = get(&format!("repos/{DESKTOP}/git/ref/heads/release/{tag}"))?;
    ensure!(
        r["ref"] == format!("refs/heads/release/{tag}") && r["object"]["type"] == "commit",
        "expected an exact Desktop release branch"
    );
    validate_candidate(&p.root, approved, main, field(&r["object"], "sha")?)
}

/// For a resumed operation accept exactly one generated child, then
/// independently regenerate its entire tree before using it.
pub(super) fn base(p: &mut Product, approved: &str) -> Result<Option<String>> {
    let current = get(&format!("repos/{DESKTOP}/git/ref/heads/main"))?;
    let actual = field(&current["object"], "sha")?;
    ensure!(
        checked_hex(actual, 40) && (p.sha == approved || p.sha == actual),
        "unexpected Desktop revision"
    );
    if actual == approved
        || (p.sha == approved && git(&p.root, &["log", "-1", "--format=%P", approved])? == actual)
    {
        check_source(p, approved, actual)?;
        return Ok(None);
    }
    if p.sha != actual {
        git(
            &p.root,
            &[
                "fetch",
                "--no-tags",
                &format!("https://github.com/{DESKTOP}.git"),
                "refs/heads/main",
            ],
        )?;
    }
    ensure!(
        git(&p.root, &["log", "-1", "--format=%P", actual])? == approved
            && git(&p.root, &["log", "-1", "--format=%s", actual])? == message(approved),
        "Desktop moved since approval. Re-plan the reviewed sources"
    );
    let diff = git(&p.root, &["diff", "--name-only", approved, actual])?;
    ensure!(
        !diff.is_empty() && diff.lines().all(|name| FILES.contains(&name)),
        "unexpected Desktop changes"
    );
    // Tags and crate receipts on a resumed run point at the generated commit.
    git(&p.root, &["checkout", "--detach", "-q", actual])?;
    p.sha = actual.to_owned();
    Ok(Some(actual.to_owned()))
}

type ExternalPackage = (String, String, String, String);

fn third_party(lock: &Path) -> Result<BTreeSet<ExternalPackage>> {
    let doc: toml::Value = toml::from_str(&fs::read_to_string(lock)?)?;
    let mut rows = BTreeSet::new();
    for pkg in doc["package"].as_array().context("package list")? {
        let name = pkg["name"].as_str().context("package name")?;
        if name.starts_with("mcbtodo-") {
            continue;
        }
        let version = pkg["version"].as_str().context("package version")?;
        let checksum = pkg.get("checksum").and_then(|v| v.as_str()).unwrap_or("");
        let source = pkg.get("source").and_then(|v| v.as_str()).unwrap_or("");
        rows.insert((
            name.to_owned(),
            version.to_owned(),
            source.to_owned(),
            checksum.to_owned(),
        ));
    }
    Ok(rows)
}

pub(super) fn pin(pair: &mut Pair, original: &str, generated: Option<&str>) -> Result<()> {
    let p = &mut pair.desktop;
    if generated.is_some() {
        git(&p.root, &["checkout", "--detach", "-q", original])?;
        p.sha = original.to_owned();
    }
    let root = &p.root;
    p.require_clean()?;
    let fixture = checks::pin(&pair.core)?;
    fs::write(
        root.join(FILES[0]),
        format!("{}\n", serde_json::to_string_pretty(&fixture)?),
    )?;
    for lock in &FILES[1..] {
        let file = root.join(lock);
        let prior = third_party(&file)?;
        run(child("cargo")
            .current_dir(file.parent().unwrap())
            .args(["metadata", "--all-features", "--format-version", "1"])
            .stdout(Stdio::null()))?;
        ensure!(
            prior == third_party(&file)?,
            "unexpected third-party update in {lock}. Review it in source first"
        );
    }
    let changes = git(root, &["diff", "--name-only"])?;
    ensure!(
        changes.lines().all(|f| FILES.contains(&f)),
        "unexpected release edit"
    );
    if changes.is_empty() {
        ensure!(
            generated.is_none(),
            "generated Desktop commit is not reproducible"
        );
        return actions::main_at(p, original);
    }
    git(root, &["add", "--update", "--", "."])?;
    git(root, &["diff", "--cached", "--check"])?;
    let tree = git(root, &["write-tree"])?;
    if let Some(sha) = generated {
        ensure!(
            git(root, &["rev-parse", &format!("{sha}^{{tree}}")])? == tree,
            "generated Desktop tree changed"
        );
        git(root, &["checkout", "-q", "--detach", sha])?;
        p.sha = sha.to_owned();
    } else {
        git(root, &["commit", "-m", &message(original)])?;
        p.sha = git(root, &["rev-parse", "HEAD"])?;
        p.require_clean()?;
        check_source(p, original, &actions::main_sha(p)?)?;
        if actions::push(p, "HEAD:refs/heads/main").is_err() {
            actions::main_at(p, &p.sha).context("Desktop update was not confirmed")?;
        }
    }
    actions::main_at(p, &p.sha)?;
    pair.record(
        "desktop pins",
        json!({"approved_base":original,"generated":pair.desktop.sha,"tree":tree}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_desktop_requires_one_reviewed_child_and_unchanged_heads() -> Result<()> {
        let root = tempfile::tempdir()?;
        let d = root.path();
        git(d, &["init", "-q"])?;
        identity(d)?;
        let commit = |title: &str| -> Result<String> {
            git(d, &["commit", "--allow-empty", "-q", "-m", title])?;
            git(d, &["rev-parse", "HEAD"])
        };
        let older = commit("earlier main")?;
        let main = commit("reviewed main")?;
        let approved = commit("candidate")?;
        let later = commit("another change")?;
        validate_candidate(d, &approved, &main, &approved)?;
        assert!(validate_candidate(d, &approved, &older, &approved).is_err());
        assert!(validate_candidate(d, &approved, &main, &later).is_err());
        assert!(validate_candidate(d, &approved, &later, &approved).is_err());
        let tree = git(d, &["write-tree"])?;
        let merge = git(
            d,
            &[
                "commit-tree",
                &tree,
                "-p",
                &main,
                "-p",
                &later,
                "-m",
                "merge",
            ],
        )?;
        assert!(validate_candidate(d, &merge, &main, &merge).is_err());
        Ok(())
    }
}
