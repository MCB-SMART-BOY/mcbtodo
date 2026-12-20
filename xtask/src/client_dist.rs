//! Standalone Linux clients. Package the SDK once, then use that exact source
//! in both the GUI and the minimal, locked consumer.
use crate::{
    desktop,
    engineering::{DESKTOP, digest, run},
    journeys::sdk,
    package::{check_elf, check_version, write_checksum},
};
use anyhow::{Context, Result, ensure};
use mcbtodo_protocol::{wire::PROTOCOL_VERSION, worker::WORKER_PROTOCOL_VERSION};
use serde_json::json;
use std::{collections::BTreeMap, env::consts::ARCH, fs, path::Path, process::Command};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn archive(source: &Path, name: &str, output: &Path) -> Result<()> {
    run(Command::new("tar")
        .args([
            "--sort=name",
            "--mtime=@0",
            "--owner=0",
            "--group=0",
            "--numeric-owner",
            "-czf",
        ])
        .arg(output)
        .arg("-C")
        .arg(source)
        .arg(name))
}

fn extract(archive: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to)?;
    run(Command::new("tar")
        .arg("-xzmf")
        .arg(archive)
        .arg("-C")
        .arg(to))
}

fn sdk_source(root: &Path, gui: &Path, sdk: &Path) -> Result<()> {
    let example = root.join("examples/sdk-daily");
    for file in ["src/main.rs", "tests/roundtrip.rs", "Cargo.lock"] {
        let dest = sdk.join(file);
        fs::create_dir_all(dest.parent().context("SDK root")?)?;
        fs::copy(example.join(file), dest)?;
    }
    let manifest = desktop::relocate_client(
        &fs::read_to_string(example.join("Cargo.toml"))?,
        VERSION,
        true,
        "../../crates/client",
    )?;
    fs::write(sdk.join("Cargo.toml"), manifest)?;
    fs::copy(root.join("crates/client/README.md"), sdk.join("README.md"))?;
    for file in ["LICENSE", "THIRD-PARTY-NOTICES.md"] {
        fs::copy(gui.join(file), sdk.join(file))?;
    }
    // Both archives reside on the same filesystem. The GUI has already been packed.
    fs::rename(gui.join("sdk"), sdk.join("sdk"))?;
    Ok(())
}

fn check_manifest(text: &str) -> Result<()> {
    let doc: toml::Table = toml::from_str(text)?;
    ensure!(
        doc.get("package")
            .and_then(|p| p.get("version"))
            .and_then(toml::Value::as_str)
            == Some(VERSION),
        "expected desktop {VERSION}"
    );
    let expected = format!("={VERSION}");
    ensure!(
        doc.get("dependencies")
            .and_then(|d| d.get("mcbtodo-client"))
            .and_then(|c| c.get("version"))
            .and_then(toml::Value::as_str)
            == Some(expected.as_str()),
        "expected mcbtodo-client {expected}"
    );
    Ok(())
}

pub(crate) fn build(
    root: &Path,
    bin: &Path,
    out: &Path,
    target: &Path,
    head: &str,
) -> Result<String> {
    check_manifest(&fs::read_to_string(root.join("desktop/Cargo.toml"))?)?;
    let core = bin.join("mcbtodo");

    check_elf(&core, ARCH)?;

    check_version(&core, "mcbtodo")?;

    fs::create_dir_all(out)?;
    let scratch = tempfile::tempdir_in(out)?;
    let stage = scratch.path().canonicalize()?;
    let gui_name = format!("mcbtodo-desktop-{VERSION}");
    let sdk_name = format!("mcbtodo-client-{VERSION}");
    let sources = stage.join(&gui_name);
    desktop::checkout(root, &sources, None, None)?;
    check_manifest(&fs::read_to_string(sources.join("Cargo.toml"))?)?;
    let gui_src = format!("{gui_name}-source.tar.gz");
    let sdk_src = format!("{sdk_name}.tar.gz");
    let gui_pkg = format!("mcbtodo-desktop-linux-{ARCH}.tar.gz");
    archive(&stage, &gui_name, &stage.join(&gui_src))?;
    // Build the published source archive, not the path-linked workspace.
    let standalone = stage.join("standalone");
    extract(&stage.join(&gui_src), &standalone)?;
    let source = standalone.join(&gui_name);
    for name in desktop::SDK {
        let dir = source.join("sdk").join(format!("{name}-{VERSION}"));
        let path = Path::new("crates").join(name.trim_start_matches("mcbtodo-"));
        crate::release::check_vcs(&fs::read(dir.join(".cargo_vcs_info.json"))?, head, &path)?;
    }
    let gui = crate::release::compile(&source, target, DESKTOP)?.join(DESKTOP);
    let gui_hash = digest(&gui)?;
    check_elf(&gui, ARCH)?;
    check_version(&gui, DESKTOP)?;
    sdk_source(root, &sources, &stage.join(&sdk_name))?;
    archive(&stage, &sdk_name, &stage.join(&sdk_src))?;
    let unpacked = stage.join("consumer");
    extract(&stage.join(&sdk_src), &unpacked)?;
    sdk::exercise(root, bin, &unpacked.join(&sdk_name))?;

    let usr = stage.join("usr");
    for (file, target) in [
        (&gui, "bin/mcbtodo-desktop"),
        (
            &root.join("distro/desktop/mcbtodo.desktop"),
            "share/applications/mcbtodo.desktop",
        ),
        (
            &root.join("LICENSE"),
            "share/licenses/mcbtodo-desktop/LICENSE",
        ),
        (
            &root.join("docs/third-party-notices.md"),
            "share/licenses/mcbtodo-desktop/third-party-notices.md",
        ),
        (
            &root.join("desktop/README.md"),
            "share/doc/mcbtodo-desktop/README.md",
        ),
    ] {
        let dest = usr.join(target);
        fs::create_dir_all(dest.parent().context("GUI package root")?)?;
        fs::copy(file, dest)?;
    }
    let requirements = json!({"mcbtodo": format!("={VERSION}"), "workspace_ipc": PROTOCOL_VERSION});
    fs::write(
        usr.join("share/doc/mcbtodo-desktop/requires.json"),
        serde_json::to_vec_pretty(&requirements)?,
    )?;
    archive(&stage, "usr", &stage.join(&gui_pkg))?;
    let extracted = stage.join("gui");
    extract(&stage.join(&gui_pkg), &extracted)?;
    let exe = extracted.join("usr/bin/mcbtodo-desktop");
    ensure!(
        fs::read_dir(extracted.join("usr/bin"))?.count() == 1 && digest(&exe)? == digest(&gui)?
    );
    check_version(&exe, DESKTOP)?;
    crate::journeys::gui(bin, &exe)?;

    let mut assets = BTreeMap::new();
    for name in [&sdk_src, &gui_src, &gui_pkg] {
        assets.insert(name, digest(&stage.join(name))?);
    }
    let matrix = json!({
        "schema": 1, "platform": format!("linux-{ARCH}"),
        "versions": {"mcbtodo": VERSION, "mcbtodo-client": VERSION, "mcbtodo-desktop": VERSION},
        "workspace_ipc": PROTOCOL_VERSION, "worker_ipc": WORKER_PROTOCOL_VERSION,
        "binary_sha256": {"mcbtodo": digest(&core)?, "mcbtodo-desktop": digest(&gui)?},
        "archive_sha256": assets,
    });
    let manifest = format!("compatibility-linux-{ARCH}.json");
    fs::write(stage.join(&manifest), serde_json::to_vec_pretty(&matrix)?)?;
    for name in [sdk_src, gui_src, gui_pkg, manifest] {
        fs::rename(stage.join(&name), out.join(&name))?;
        write_checksum(&out.join(name))?;
    }
    Ok(gui_hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_exact_matching_client_and_gui() -> Result<()> {
        let manifest = format!(
            "[package]\nversion='{VERSION}'\n[dependencies]\nmcbtodo-client={{ version='={VERSION}' }}"
        );
        check_manifest(&manifest)?;
        for wrong in [
            manifest.replace(&format!("={VERSION}"), VERSION),
            manifest.replace(&format!("={VERSION}"), "=0.6.0"),
            manifest.replace(&format!("'{VERSION}'"), "'0.6.0'"),
        ] {
            assert!(check_manifest(&wrong).is_err());
        }
        Ok(())
    }
}
