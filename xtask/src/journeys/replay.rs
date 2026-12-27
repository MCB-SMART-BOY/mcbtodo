//! Frozen Markdown inputs. A matching pair still has to satisfy the fixture contract.
use super::*;
use crate::{
    engineering,
    smoke::{MAPPING_UNIT as A, TRANSLATION_UNIT as B, copy_fixture},
};
use sha2::{Digest, Sha256};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const SNAPSHOT: &str = "docs/contracts/vectors/valid/complete-snapshot";

pub(crate) fn compare(root: &Path, baseline: &Path, candidate: Option<&Path>) -> Result<()> {
    let executable = |path: &Path| -> Result<PathBuf> {
        let path = root
            .join(path)
            .canonicalize()
            .with_context(|| format!("locating {}", path.display()))?;
        ensure!(
            path.is_file() && path.metadata()?.permissions().mode() & 0o111 != 0,
            "expected an executable at {}",
            path.display()
        );
        Ok(path)
    };
    let old = executable(baseline)?;
    let new = match candidate {
        Some(path) => executable(path)?,
        None => {
            ensure!(
                old != std::env::current_exe()?.with_file_name("mcbtodo"),
                "move the baseline outside the current Cargo output before rebuilding"
            );
            engineering::build(root, false)?.join("mcbtodo")
        }
    };
    let old_hash = engineering::digest(&old)?;
    let new_hash = engineering::digest(&new)?;
    ensure!(old_hash != new_hash, "baseline and candidate are identical");
    eprintln!("baseline sha256 {old_hash}  {}", old.display());
    eprintln!("candidate sha256 {new_hash}  {}", new.display());
    let before = observe(root, &old, false).context("baseline replay")?;
    let after = observe(root, &new, true).context("candidate replay")?;
    ensure!(
        before.open == after.open,
        "show --plain changed before completion"
    );
    ensure!(
        before.completed == after.completed,
        "show --plain changed after restart"
    );
    println!("Matched daily responses, conflict, restart and projection across both binaries");
    Ok(())
}

// CI and archive checks need no external download or historical executable.
pub(crate) fn current(root: &Path, bin_dir: &Path) -> Result<()> {
    observe(root, &bin_dir.join("mcbtodo"), true).context("current binary replay")?;
    Ok(())
}

struct Views {
    open: String,
    completed: String,
}

fn observe(root: &Path, executable: &Path, current: bool) -> Result<Views> {
    let scratch = private_dir(Path::new("/tmp"))?;
    // Accept renamed release binaries without changing how Workspace resolves commands.
    std::os::unix::fs::symlink(executable, scratch.path().join("mcbtodo"))?;
    let ws = Workspace::new(scratch.path(), &scratch.path().join("home"))?;
    let banner = ws.cli(&["--version"])?;
    let version = banner
        .trim()
        .strip_prefix("mcbtodo ")
        .context("unexpected version banner")?;
    ensure!(
        !version.is_empty() && !version.contains(char::is_whitespace),
        "invalid version {version:?}"
    );
    ensure!(
        !current || version == VERSION,
        "expected candidate {VERSION}, got {version}"
    );
    ws.cli(&["init"])?;
    copy_fixture(&root.join("tests/fixtures/vault"), &ws.paths.vault_root())?;
    let views = daily_queries(&ws, current)?;
    let count = projection(root, &ws, version)?;
    println!("mcbtodo {version}: verified daily CLI, restart and {count} projection records");
    Ok(views)
}

fn daily_queries(ws: &Workspace, current: bool) -> Result<Views> {
    let mut daemon = ws.start()?;
    let ready = format!("{A}\n");
    let unlocked = format!("{B}\n");
    let next = ["next", "--ids"];
    let why = ["why", B, "--ids"];
    let show = ["show", A, "--plain"];
    ensure!(ws.cli(&next)? == ready, "wrong initial ready set");
    ensure!(ws.cli(&why)? == ready, "wrong initial blocker");
    let open = ws.cli(&show)?;
    ensure!(
        open.lines()
            .next()
            .is_some_and(|s| s.contains("[in progress]")),
        "unexpected initial status"
    );

    let conflict = ws
        .command("mcbtodo")
        .args(["done", A, "--ids", "--revision", &"0".repeat(64)])
        .output()?;
    ensure!(
        conflict.status.code() == Some(4)
            && conflict.stdout.is_empty()
            && !conflict.stderr.is_empty()
            && (!current || conflict.stderr.starts_with(b"mcbtodo: stale_version:")),
        "wrong stale-revision response: {conflict:?}"
    );
    ensure!(
        ws.cli(&why)? == ready && ws.cli(&show)? == open,
        "stale revision changed work"
    );
    ensure!(
        ws.cli(&["done", A, "--ids"])? == unlocked,
        "wrong unlock set"
    );
    ensure!(ws.cli(&why)?.is_empty(), "completed blocker still present");
    ensure!(
        ws.cli(&next)? == unlocked,
        "wrong ready set after completion"
    );
    daemon.stop()?;

    let mut restarted = ws.start()?;
    ensure!(ws.cli(&next)? == unlocked, "restart changed ready set");
    let completed = ws.cli(&show)?;
    ensure!(
        completed
            .lines()
            .next()
            .is_some_and(|s| s.contains("[completed]")),
        "restart lost completion"
    );
    restarted.stop()?;
    Ok(Views { open, completed })
}

fn projection(root: &Path, ws: &Workspace, version: &str) -> Result<usize> {
    let home = ws.paths.home_dir();
    let vault = home.join("projection-vault");
    fs::create_dir(&vault)?;
    copy_fixture(&root.join("tests/fixtures/projection-vault"), &vault)?;
    ws.cli(&[
        "--vault",
        "projection-vault",
        "--timezone",
        "UTC",
        "projection",
        "export",
        "--output",
        "snapshot",
        "--observed-at",
        "2026-11-20T00:00:00Z",
    ])?;
    let output = home.join("snapshot");
    let reference = root.join(SNAPSHOT);
    let entries = fs::read_dir(&output)?.collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        entries.len() == 2
            && entries
                .iter()
                .all(|file| file.file_type().is_ok_and(|t| t.is_file())),
        "projection must contain just manifest.json and records.ndjson as regular files"
    );
    let records = fs::read(output.join("records.ndjson"))?;
    ensure!(
        records == fs::read(reference.join("records.ndjson"))?,
        "projection records.ndjson changed"
    );
    check_manifest(
        &fs::read_to_string(reference.join("manifest.json"))?,
        &fs::read_to_string(output.join("manifest.json"))?,
        &records,
        version,
    )?;
    Ok(records.iter().filter(|&&b| b == b'\n').count())
}

fn check_manifest(reference: &str, actual: &str, records: &[u8], version: &str) -> Result<()> {
    let manifest: Value = serde_json::from_str(actual)?;
    let id = text(&manifest["snapshot_id"])?;
    ensure!(
        manifest["exporter"]["version"] == version,
        "exporter version differs from CLI"
    );
    // Projection v1 §6 hashes the compact ordered manifest without snapshot_id,
    // including its final LF, followed by the exact NDJSON bytes.
    let digest_view = actual.replacen(&format!(",\"snapshot_id\":\"{id}\""), "", 1);
    let digest = Sha256::new()
        .chain_update(digest_view)
        .chain_update(records)
        .finalize();
    ensure!(
        id == format!("sha256:{}", hex::encode(digest)),
        "invalid snapshot_id"
    );
    if version == VERSION {
        ensure!(
            actual == reference,
            "current projection manifest.json changed"
        );
    } else {
        let golden: Value = serde_json::from_str(reference)?;
        let expected = reference
            .replacen(text(&golden["snapshot_id"])?, id, 1)
            .replacen(
                &format!("\"version\":\"{VERSION}\""),
                &format!("\"version\":{}", serde_json::to_string(version)?),
                1,
            );
        ensure!(
            actual == expected,
            "historical manifest.json changed beyond version and snapshot_id"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_reported_version_and_its_derived_id_may_differ() -> Result<()> {
        let records = b"{}\n";
        let snapshot = |version: &str, path: &str| {
            let body = format!(
                r#""exporter":{{"name":"mcbtodo","version":"{version}"}},"sources":["{path}"]"#
            );
            let digest = Sha256::digest(format!("{{\"contract_version\":1,{body}}}\n{{}}\n"));
            format!(
                "{{\"contract_version\":1,\"snapshot_id\":\"sha256:{}\",{body}}}\n",
                hex::encode(digest)
            )
        };
        let current = snapshot(VERSION, "a");
        let old = snapshot("0.1.0", "a");
        check_manifest(&current, &current, records, VERSION)?;
        check_manifest(&current, &old, records, "0.1.0")?;
        assert!(check_manifest(&current, &old, records, VERSION).is_err());
        assert!(check_manifest(&current, &old, b"{}\r\n", "0.1.0").is_err());
        for version in [VERSION, "0.1.0"] {
            let changed = snapshot(version, "b");
            assert!(check_manifest(&current, &changed, records, version).is_err());
            let forged = snapshot(version, "a").replace("sha256:", "sha256:0");
            assert!(check_manifest(&current, &forged, records, version).is_err());
        }
        Ok(())
    }
}
