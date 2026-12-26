//! Host-side engineering tasks for the standalone Android JNI workspace.
mod android;
mod emulator;
mod history;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

const USAGE: &str = "Run from apps/android/native:
  cargo xtask verify
  cargo xtask history [--samples NEW_DIRECTORY]
  cargo xtask low-space
  cargo xtask build-jni NDK_ROOT MIN_SDK JNI_LIBS
  cargo xtask check-apk BUILD_TOOLS APK
  cargo xtask emulator OUTPUT_DIRECTORY";

fn cargo() -> Command {
    Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("starting {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} returned {status}");
    Ok(())
}

/// Read Cargo's artifact stream, including when CARGO_TARGET_DIR, custom
/// profiles or a cross target change the output layout.
fn artifact(cmd: &mut Command, name: &str, kind: &str, library: Option<&str>) -> Result<PathBuf> {
    let out = cmd
        .arg("--message-format=json-render-diagnostics")
        .output()
        .with_context(|| format!("running {cmd:?}"))?;
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    ensure!(out.status.success(), "{cmd:?} returned {}", out.status);
    let mut found = None;
    for line in out.stdout.split(|c| *c == b'\n').filter(|l| !l.is_empty()) {
        let item: Value = serde_json::from_slice(line)?;
        if item["reason"] != "compiler-artifact"
            || item["target"]["name"] != name
            || !item["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k == kind))
        {
            continue;
        }
        let path = if let Some(filename) = library {
            item["filenames"]
                .as_array()
                .context("missing Cargo filenames")?
                .iter()
                .filter_map(Value::as_str)
                .find(|p| Path::new(p).ends_with(filename))
        } else {
            item["executable"].as_str()
        };
        let path = PathBuf::from(path.context("missing built artifact")?);
        ensure!(
            path.is_file() && found.replace(path).is_none(),
            "ambiguous or missing {name} output"
        );
    }
    found.with_context(|| format!("missing {name} ({kind})"))
}

fn verify() -> Result<()> {
    run(cargo().args(["fmt", "--all", "--check"]))?;
    run(cargo().args([
        "clippy",
        "--locked",
        "--workspace",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ]))?;
    run(cargo().args(["test", "--locked", "--workspace"]))?;
    run(cargo().args([
        "test",
        "--locked",
        "-p",
        "mcbtodo-mobile",
        "--no-default-features",
        "--test",
        "handoff",
        "--test",
        "gpui_backup",
    ]))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let command = args.first().map_or(Some("--help"), |s| s.to_str());
    match (command, args.get(1..).unwrap_or_default()) {
        (Some("verify"), []) => verify(),
        (Some("history"), []) => history::check(None),
        (Some("history"), [flag, dir]) if flag == "--samples" => {
            history::check(Some(Path::new(dir)))
        }
        (Some("low-space"), []) => history::low_space(),
        (Some("build-jni"), [ndk, api, out]) => android::build(
            Path::new(ndk),
            api.to_str().context("invalid API")?.parse()?,
            Path::new(out),
        ),
        (Some("check-apk"), [tools, apk]) => android::check(Path::new(tools), Path::new(apk)),
        (Some("emulator"), [out]) => emulator::check(Path::new(out)),
        (Some("--help" | "-h"), []) => {
            println!("{USAGE}");
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}
