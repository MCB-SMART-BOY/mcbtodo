//! Mirror only the four verified recipe files after both releases and AUR
//! have been read back. The source and Android tags stay on the original SHA.
use super::*;

const FILES: [&str; 4] = [
    "distro/aur/PKGBUILD",
    "distro/aur/.SRCINFO",
    "distro/aur-bin/PKGBUILD",
    "distro/aur-bin/.SRCINFO",
];

fn message(p: &Product) -> String {
    format!("chore(aur): mirror published recipes for {}", p.sha)
}

fn recipe_only(dir: &Path, from: &str, to: &str) -> Result<()> {
    let changed = git(dir, &["diff", "--name-only", from, to])?;
    ensure!(
        !changed.is_empty() && changed.lines().all(|name| FILES.contains(&name)),
        "unexpected changes in the recipe commit"
    );
    Ok(())
}

fn validate(p: &Product, head: &str) -> Result<()> {
    let dir = &p.root;
    ensure!(
        git(dir, &["log", "-1", "--format=%P", head])? == p.sha
            && git(dir, &["log", "-1", "--format=%s", head])? == message(p),
        "main changed since approval"
    );
    recipe_only(dir, &p.sha, head)
}

pub(super) fn already_pushed(pair: &Pair) -> Result<Option<String>> {
    let p = &pair.core;
    let sha = actions::main_sha(p)?;
    if sha == p.sha {
        return Ok(None);
    }
    git(
        &p.root,
        &[
            "fetch",
            "--no-tags",
            &format!("https://github.com/{CORE}.git"),
            "refs/heads/main",
        ],
    )?;
    validate(p, &sha)?;
    Ok(Some(sha))
}

pub(super) fn sync(pair: &Pair, previous: Option<&str>) -> Result<()> {
    let p = &pair.core;
    let root = &p.root;
    for file in FILES {
        let (dir, leaf) = file.rsplit_once('/').unwrap();
        let repo = if dir.ends_with("-bin") {
            "mcbtodo-bin"
        } else {
            "mcbtodo"
        };
        ensure!(
            fs::read(root.join(file))?
                == fs::read(pair.tmp.path().join("recipes").join(repo).join(leaf))?,
            "recipe changed before synchronization"
        );
    }
    git(root, &["add", "--update", "--", "."])?;
    let tree = git(root, &["write-tree"])?;
    if git(root, &["rev-parse", "HEAD^{tree}"])? == tree {
        return actions::main_at(p, &p.sha);
    }
    recipe_only(root, &p.sha, &tree)?;
    git(root, &["diff", "--cached", "--check"])?;
    let mut sha = actions::main_sha(p)?;
    ensure!(
        previous.is_none_or(|head| head == sha),
        "main moved during the final audit"
    );
    if sha == p.sha {
        actions::main_at(&pair.desktop, &pair.desktop.sha)?;
        actions::require_tag(p, &p.tag())?;
        git(root, &["commit", "-m", &message(p)])?;
        sha = git(root, &["rev-parse", "HEAD"])?;
        validate(p, &sha)?;
        let sent = actions::push(p, "HEAD:refs/heads/main");
        actions::main_at(p, &sha)
            .with_context(|| format!("unconfirmed recipe commit (push ok: {})", sent.is_ok()))?;
    }
    validate(p, &sha)?;
    ensure!(
        git(root, &["rev-parse", &format!("{sha}^{{tree}}")])? == tree,
        "recipe commit does not reproduce the four published files"
    );
    let post = Product {
        repo: CORE,
        sha,
        version: p.version.clone(),
        root: root.clone(),
        dist: p.dist.clone(),
    };
    pair.record("core recipes", json!({"commit":post.sha, "tree":tree}))?;
    actions::pushed(pair, &post, "ci.yml", "main", 4)?;
    actions::main_at(p, &post.sha)?;
    actions::require_tag(p, &p.tag())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_commit_cannot_include_a_second_product_change() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        git(root, &["init", "-q"])?;
        let empty = git(root, &["write-tree"])?;
        fs::create_dir_all(root.join("distro/aur"))?;
        fs::write(root.join(FILES[0]), "pkgver=1.2.3\n")?;
        git(root, &["add", FILES[0]])?;
        let recipes = git(root, &["write-tree"])?;
        recipe_only(root, &empty, &recipes)?;
        assert!(recipe_only(root, &empty, &empty).is_err());
        fs::write(root.join("Cargo.toml"), "[workspace]\n")?;
        git(root, &["add", "Cargo.toml"])?;
        assert!(recipe_only(root, &empty, &git(root, &["write-tree"])?).is_err());
        Ok(())
    }
}
