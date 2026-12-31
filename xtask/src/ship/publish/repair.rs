//! A release can be interrupted after the immutable source tag was created.
//! A separately reviewed coordinator may continue only that tagged release.
use super::*;

fn tool_path(name: &str) -> bool {
    matches!(
        name,
        ".github/workflows/ship.yml" | "docs/ship.md" | "xtask/src/ship.rs"
    ) || name.strip_prefix("xtask/src/ship/").is_some_and(|path| {
        path.ends_with(".rs")
            && path.split('/').all(|part| {
                !part.is_empty()
                    && !part.starts_with('.')
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            })
    })
}

fn tools_only(root: &Path, source: &str, head: &str) -> Result<()> {
    ensure!(
        checked_hex(source, 40) && checked_hex(head, 40) && source != head,
        "expected distinct source and coordinator commits"
    );
    let range = format!("{source}..{head}");
    git(root, &["merge-base", "--is-ancestor", source, head])?;
    ensure!(
        git(root, &["rev-list", "--merges", &range])?.is_empty(),
        "coordinator must be a linear repair"
    );
    // Inspect each commit (including changes later reverted). No renames,
    // symlinks, executable bits, product code, dependencies or other workflows.
    let log = git(
        root,
        &[
            "log",
            "--format=",
            "--no-renames",
            "--raw",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            &range,
        ],
    )?;
    ensure!(!log.is_empty(), "empty coordinator repair");
    let mut fields = log.split_terminator('\0');
    while let Some(meta) = fields.next() {
        let name = fields.next().context("invalid coordinator change")?;
        ensure!(
            (meta.starts_with(":100644 100644 ") || meta.starts_with(":000000 100644 "))
                && tool_path(name),
            "non-coordinator changes since the approved tag"
        );
    }
    Ok(())
}

pub(super) fn bind(p: &mut Product, source: &str, head: &str) -> Result<()> {
    ensure!(
        p.repo == CORE && p.sha == head,
        "coordinator does not match this checkout"
    );
    tools_only(&p.root, source, head)?;
    let tag = p.tag();
    ensure!(
        git(
            &p.root,
            &[
                "rev-parse",
                "--verify",
                &format!("refs/tags/{tag}^{{commit}}")
            ]
        )? == source
            && actions::owned_tag(p, &tag)?.as_deref() == Some(source),
        "repair requires the original annotated ship tag"
    );
    git(&p.root, &["checkout", "-q", "--detach", source])?;
    p.coordinator = Some(head.to_owned());
    p.sha = source.to_owned();
    p.require_clean()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_release_tools_can_change_after_tagging() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        git(root, &["init", "-q"])?;
        identity(root)?;
        let commit = |file: &str, value: &str| -> Result<String> {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, value)?;
            git(root, &["add", file])?;
            git(root, &["commit", "-qm", "test"])?;
            git(root, &["rev-parse", "HEAD"])
        };
        let src = commit("Cargo.lock", "locked")?;
        let first = commit("xtask/src/ship/io.rs", "one")?;
        let fix = commit("xtask/src/ship/io.rs", "two")?;
        tools_only(root, &src, &fix)?;
        assert!(tools_only(root, &src, &src).is_err());
        assert!(tools_only(root, &first, &src).is_err());
        let changed = commit("Cargo.lock", "different")?;
        assert!(tools_only(root, &src, &changed).is_err());
        let restored = commit("Cargo.lock", "locked")?;
        assert!(tools_only(root, &src, &restored).is_err());
        let app = commit(".github/workflows/ci.yml", "job")?;
        assert!(tools_only(root, &restored, &app).is_err());
        let odd = commit("xtask/src/ship/io.rs ", "trailing space")?;
        assert!(tools_only(root, &app, &odd).is_err());
        assert!(!tool_path("xtask/src/ship/../android_device.rs"));
        assert!(!tool_path("xtask/src/shipper.rs"));
        Ok(())
    }
}
