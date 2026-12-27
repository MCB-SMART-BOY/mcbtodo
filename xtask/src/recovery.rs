//! Check the current CLI in an isolated home, including extracted release binaries.
#[cfg(target_os = "linux")]
pub(crate) mod install;
#[cfg(target_os = "linux")]
mod service;

use anyhow::{Context, Result, ensure};
use mcbtodo_platform::workspace::{BACKUP_MANIFEST, WORKSPACE_DIR};
use serde_json::Value;
use std::{
    env::consts::EXE_SUFFIX,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn command(home: &Path, binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("TZ", "UTC")
        .stdin(Stdio::null());
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin");
    #[cfg(windows)]
    {
        cmd.env("USERPROFILE", home)
            .env("TEMP", home)
            .env("TMP", home);
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", system_root);
        }
    }
    cmd
}

struct Cli<'a> {
    home: &'a Path,
    bin: PathBuf,
}

impl Cli<'_> {
    fn execute(&self, args: &[&str]) -> Result<String> {
        let out = command(self.home, &self.bin).args(args).output()?;
        ensure!(
            out.status.success(),
            "{} {args:?}: {out:?}",
            self.bin.display()
        );
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    fn json(&self, args: &[&str]) -> Result<Value> {
        Ok(serde_json::from_str(&self.execute(args)?)?)
    }

    fn reject(&self, args: &[&str], code: Option<&str>) -> Result<()> {
        let out = command(self.home, &self.bin).args(args).output()?;
        ensure!(
            out.status.code() == Some(1)
                && out.stdout.is_empty()
                && !out.stderr.is_empty()
                && code.is_none_or(|expected| out
                    .stderr
                    .starts_with(format!("mcbtodo: {expected}:").as_bytes())),
            "expected rejection of {args:?}: {out:?}"
        );
        Ok(())
    }
}

fn check_head(source: &Value, restored: &Value) -> Result<()> {
    for key in ["root", "epoch", "digest"] {
        ensure!(
            source[key].is_string() && restored[key].is_string(),
            "missing {key}"
        );
    }
    let sequence = source["seq"]
        .as_u64()
        .context("missing source sequence")?
        .checked_add(1)
        .context("source sequence overflow")?;
    ensure!(
        source["root"] == restored["root"]
            && source["epoch"] != restored["epoch"]
            && source["digest"] != restored["digest"]
            && restored["seq"] == sequence,
        "invalid restored cursor"
    );
    Ok(())
}

pub(crate) fn check(bin: &Path) -> Result<()> {
    #[cfg(unix)]
    let home = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()?;
    #[cfg(windows)]
    let home =
        mcbtodo_platform::private_file::private_tempdir_in(&std::env::temp_dir(), "mcb-recovery-")?;
    let cli = Cli {
        home: home.path(),
        bin: bin.join(format!("mcbtodo{EXE_SUFFIX}")).canonicalize()?,
    };
    cli.json(&["--vault", "source", "workspace", "init", "Recovery"])?;
    let first = cli.json(&["--vault", "source", "add", "Alpha", "--json"])?;
    let second = cli.json(&[
        "--vault", "source", "add", "Beta", "--after", "Alpha", "--json",
    ])?;
    let mut snapshot = cli.json(&["--vault", "source", "workspace", "show"])?;
    let saved = cli.json(&["--vault", "source", "backup", "snapshot"])?;
    let verify = ["backup", "--verify", "snapshot"];
    ensure!(saved["cursor"] == second["cursor"] && saved["cursor"] == snapshot["cursor"]);
    ensure!(cli.json(&verify)? == saved);
    let restore = ["restore", "snapshot", "copy"];
    let report = cli.json(&restore)?;
    let head = &report["head"];
    ensure!(report["snapshot"] == saved);
    check_head(&saved["cursor"], head)?;
    snapshot["cursor"] = head.clone();
    ensure!(
        cli.json(&["--vault", "copy", "workspace", "show"])? == snapshot,
        "restored data changed"
    );
    for receipt in [&first, &second] {
        let id = receipt["request_id"]
            .as_str()
            .context("missing request ID")?;
        ensure!(
            cli.json(&["--vault", "copy", "workspace", "receipt", id])? == *receipt,
            "restored receipt changed"
        );
    }
    let done = cli.json(&["--vault", "copy", "done", "Alpha", "--json"])?;
    ensure!(
        done["completed"] == first["created"]
            && done["unlocked"] == second["created"]
            && done["cursor"]["epoch"] == head["epoch"]
            && done["cursor"]["root"] == head["root"]
            && done["cursor"]["seq"].as_u64()
                == head["seq"].as_u64().and_then(|n| n.checked_add(1)),
        "dependency did not survive restore"
    );
    cli.reject(&restore, None)?;
    ensure!(cli.json(&["--vault", "copy", "workspace", "head"])? == done["cursor"]);
    ensure!(cli.json(&["--vault", "source", "workspace", "head"])? == saved["cursor"]);
    ensure!(cli.json(&verify)? == saved);

    // Change only the contract, keeping the manifest's exact serialization.
    let manifest = home.path().join("snapshot").join(BACKUP_MANIFEST);
    let contract = saved["contract"]
        .as_str()
        .context("missing backup contract")?;
    let unsupported = |file: &Path| -> Result<String> {
        let bytes = fs::read_to_string(file)?;
        ensure!(contract.len() == 64 && bytes.matches(contract).count() == 1);
        let changed = bytes.replace(contract, &"0".repeat(64));
        fs::write(file, &changed)?;
        Ok(changed)
    };
    let malformed = unsupported(&manifest)?;
    cli.reject(&verify, None)?;
    cli.reject(&["restore", "snapshot", "invalid"], None)?;
    ensure!(fs::read_to_string(&manifest)? == malformed);
    ensure!(!home.path().join("invalid").try_exists()?);
    let live = home
        .path()
        .join("source")
        .join(WORKSPACE_DIR)
        .join("manifest.toml");
    let invalid = unsupported(&live)?;
    cli.reject(
        &["--vault", "source", "workspace", "head"],
        Some("incompatible"),
    )?;
    ensure!(fs::read_to_string(live)? == invalid);
    println!(
        "Verified current SQLite backup, restored receipts and dependency, overwrite and format rejection"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restore_keeps_root_but_advances_epoch_and_sequence() {
        let source = json!({"root":"r","seq":2,"epoch":"a","digest":"x"});
        let restored = json!({"root":"r","seq":3,"epoch":"b","digest":"y"});
        check_head(&source, &restored).unwrap();
        for (key, value) in [
            ("root", json!("other")),
            ("epoch", json!("a")),
            ("seq", json!(4)),
            ("digest", json!("x")),
        ] {
            let mut invalid = restored.clone();
            invalid[key] = value;
            assert!(check_head(&source, &invalid).is_err());
        }
    }
}
