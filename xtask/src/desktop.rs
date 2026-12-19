//! Export a standalone desktop tree without modifying the source or building it.
use std::{
    ffi::OsStr,
    fs::{self, File},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use rustix::fs::{CWD, Dir, Mode, OFlags, RenameFlags, ResolveFlags, openat2, renameat_with};
use serde::Deserialize;

pub(super) fn checkout(root: &Path, dest: &Path, client: Option<&Path>) -> Result<()> {
    let source = root.canonicalize()?.join("desktop");
    let dest = root.join(dest);
    let parent = dest.parent().context("expected a new directory")?;
    let name = dest.file_name().context("expected a directory name")?;
    let parent = parent
        .canonicalize()
        .context("resolve destination parent")?;
    let dest = parent.join(name);
    ensure!(
        !dest.starts_with(&source),
        "choose a destination outside desktop/"
    );
    ensure!(!dest.try_exists()?, "{} already exists", dest.display());

    let client = root.join(client.unwrap_or(Path::new("crates/client")));
    let manifest = relocate(&source, &client)?;
    let staging = tempfile::Builder::new()
        .prefix(".desktop-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(&parent)?;
    let output = staging.path();
    fs::write(output.join("Cargo.toml"), manifest)?;
    for name in ["Cargo.lock", "README.md", ".gitignore"] {
        copy_file(&source.join(name), &output.join(name))?;
    }
    copy_file(&root.join("LICENSE"), &output.join("LICENSE"))?;
    copy_sources(&source.join("src"), &output.join("src"))?;

    // A concurrent creator wins even when its directory is still empty.
    renameat_with(CWD, output, CWD, &dest, RenameFlags::NOREPLACE)
        .with_context(|| format!("publish desktop sources at {}", dest.display()))?;
    let _ = staging.keep();
    println!("{}", dest.display());
    Ok(())
}

// Refuse links in any source component, including the desktop directory itself.
fn open(path: &Path) -> Result<File> {
    let fd = openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .with_context(|| format!("open {} without following links", path.display()))?;
    Ok(fd.into())
}

fn regular(path: &Path) -> Result<File> {
    let file = open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "expected file {}",
        path.display()
    );
    Ok(file)
}

fn copy_file(source: &Path, output: &Path) -> Result<()> {
    io::copy(&mut regular(source)?, &mut File::create_new(output)?)?;
    Ok(())
}

fn copy_sources(source: &Path, output: &Path) -> Result<()> {
    let entries = Dir::new(open(source)?)?;
    fs::create_dir(output)?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if matches!(name, b"." | b"..") {
            continue;
        }
        let name = OsStr::from_bytes(name);
        let from = source.join(name);
        let to = output.join(name);
        if from.symlink_metadata()?.is_dir() {
            copy_sources(&from, &to)?;
        } else {
            copy_file(&from, &to)?;
        }
    }
    Ok(())
}

fn relocate(source: &Path, client: &Path) -> Result<String> {
    #[derive(Deserialize)]
    struct Manifest {
        dependencies: Dependencies,
    }
    #[derive(Deserialize)]
    struct Dependencies {
        #[serde(rename = "mcbtodo-client")]
        client: Client,
    }
    #[derive(Deserialize)]
    struct Client {
        path: toml::Spanned<String>,
    }

    let client_manifest = io::read_to_string(regular(&client.join("Cargo.toml"))?)?;
    let package: toml::Table = toml::from_str(&client_manifest)?;
    ensure!(
        package
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
            == Some("mcbtodo-client"),
        "{} must be the mcbtodo-client crate directory",
        client.display()
    );
    let client = client.canonicalize()?;
    let absolute = client.to_str().context("client path must be UTF-8")?;
    let mut text = io::read_to_string(regular(&source.join("Cargo.toml"))?)?;
    let manifest: Manifest = toml::from_str(&text)?;
    let path = manifest.dependencies.client.path;
    ensure!(
        path.get_ref() == "../crates/client",
        "unexpected desktop client dependency"
    );
    // Preserve comments, ordering, profiles and any other occurrences of the same text.
    text.replace_range(path.span(), &toml::Value::from(absolute).to_string());
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const MANIFEST: &str = r#"[workspace]
# preserve "../crates/client" in this comment
[dependencies]
mcbtodo-client = { path = "../crates/client", features = ["desk"] }
"#;
    const CLIENT: &str = "[package]\nname = \"mcbtodo-client\"\n";

    fn fixture() -> Result<tempfile::TempDir> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("repo");
        let source = root.join("desktop");
        fs::create_dir_all(source.join("src/ui"))?;
        fs::create_dir_all(root.join("crates/client"))?;
        fs::write(root.join("crates/client/Cargo.toml"), CLIENT)?;
        fs::write(root.join("LICENSE"), "root license")?;
        fs::write(source.join("Cargo.toml"), MANIFEST)?;
        for name in [
            "Cargo.lock",
            "README.md",
            ".gitignore",
            "src/ui/main.rs",
            "ignored",
        ] {
            fs::write(source.join(name), name)?;
        }
        Ok(tmp)
    }

    #[test]
    fn copies_only_sources_and_relocates_only_the_client_path() -> Result<()> {
        let tmp = fixture()?;
        let root = tmp.path().join("repo");
        let output = tmp.path().join("checkout");
        checkout(&root, Path::new("../checkout"), None)?;
        let client = root.join("crates/client").canonicalize()?;
        let text = fs::read_to_string(output.join("Cargo.toml"))?;
        assert_eq!(
            text,
            MANIFEST.replace(
                "path = \"../crates/client\"",
                &format!("path = \"{}\"", client.display())
            )
        );
        assert_eq!(
            fs::read_to_string(root.join("desktop/Cargo.toml"))?,
            MANIFEST
        );
        for name in ["Cargo.lock", "README.md", ".gitignore", "src/ui/main.rs"] {
            assert_eq!(fs::read_to_string(output.join(name))?, name);
        }
        assert_eq!(fs::read_to_string(output.join("LICENSE"))?, "root license");
        assert!(!output.join("ignored").exists());
        Ok(())
    }

    #[test]
    fn client_override_is_validated_and_escaped_as_toml() -> Result<()> {
        let tmp = fixture()?;
        let root = tmp.path().join("repo");
        let output = tmp.path().join("checkout");
        let client = tmp.path().join("client \"dev\"");
        fs::create_dir(&client)?;
        fs::write(client.join("Cargo.toml"), "[package]\nname = 'other'")?;
        assert!(checkout(&root, &output, Some(&client)).is_err());
        assert!(!output.exists());
        fs::write(client.join("Cargo.toml"), CLIENT)?;
        checkout(&root, &output, Some(&client))?;
        let manifest: toml::Table =
            toml::from_str(&fs::read_to_string(output.join("Cargo.toml"))?)?;
        assert_eq!(
            manifest["dependencies"]["mcbtodo-client"]["path"].as_str(),
            client.canonicalize()?.to_str()
        );
        Ok(())
    }

    #[test]
    fn refuses_existing_and_recursive_destinations() -> Result<()> {
        let tmp = fixture()?;
        let root = tmp.path().join("repo");
        let existing = tmp.path().join("empty");
        fs::create_dir(&existing)?;
        assert!(checkout(&root, &existing, None).is_err());
        assert_eq!(fs::read_dir(existing)?.count(), 0);
        symlink(root.join("desktop/src"), tmp.path().join("alias"))?;
        for path in [
            "desktop/checkout",
            "desktop/src/ui/../checkout",
            "../alias/checkout",
        ] {
            assert!(checkout(&root, Path::new(path), None).is_err());
        }
        assert!(!root.join("desktop/src/checkout").exists());
        Ok(())
    }

    #[test]
    fn source_links_abort_without_partial_files_or_staging_directories() -> Result<()> {
        let tmp = fixture()?;
        let root = tmp.path().join("repo");
        let output = tmp.path().join("checkout");
        for target in ["LICENSE", "desktop/src"] {
            let link = root.join("desktop/src/ui/link");
            symlink(root.join(target), &link)?;
            assert!(checkout(&root, &output, None).is_err());
            assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
            fs::remove_file(link)?;
        }
        Ok(())
    }
}
