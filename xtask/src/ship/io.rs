//! Only the child that consumes a credential receives it. Never debug-print
//! a Command here, since Debug includes environment overrides.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub(super) const SECRETS: &[&str] = &[
    "GH_TOKEN",
    "CARGO_REGISTRY_TOKEN",
    "ANDROID_KEYSTORE_B64",
    "ANDROID_KEY_ALIAS",
    "ANDROID_STORE_PASSWORD",
    "ANDROID_KEY_PASSWORD",
    "AUR_SSH_KEY",
    "AUR_KNOWN_HOSTS",
];

pub(super) fn child(name: &str) -> Command {
    let mut c = Command::new(name);
    for key in SECRETS.iter().copied().chain([
        "GITHUB_TOKEN",
        "CARGO_REGISTRIES_CRATES_IO_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENV",
        "GITHUB_OUTPUT",
        "GITHUB_STEP_SUMMARY",
        "GITHUB_PATH",
        "GIT_SSH_COMMAND",
        "GH_DEBUG",
        "BASH_ENV",
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_BUILD_DIR",
    ]) {
        c.env_remove(key);
    }
    c.env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1");
    c
}

/// Linux tar extraction must retain the package's 0755/0644 modes even on
/// hosts that launch the coordinator with a restrictive umask. The workspace
/// enclosing the extracted files remains private.
pub(super) fn packaging(program: &str) -> Command {
    let mut c = child("sh");
    c.args(["-c", r#"umask 022; exec "$@""#, "packaging", program]);
    c
}

pub(super) fn secret(key: &str) -> Result<String> {
    env::var(key)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .with_context(|| format!("missing {key}"))
}

pub(super) fn run(c: &mut Command) -> Result<()> {
    let status = c.status()?;
    ensure!(
        status.success(),
        "{}: {status}",
        c.get_program().to_string_lossy()
    );
    Ok(())
}

pub(super) fn output(c: &mut Command) -> Result<Vec<u8>> {
    let o = c.stderr(Stdio::inherit()).output()?;
    ensure!(
        o.status.success(),
        "{}: {}",
        c.get_program().to_string_lossy(),
        o.status
    );
    Ok(o.stdout)
}

pub(super) fn text(c: &mut Command) -> Result<String> {
    Ok(String::from_utf8(output(c)?)?.trim().to_owned())
}

pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    text(child("git").current_dir(dir).args(args))
}

pub(super) fn checked_hex(s: &str, digits: usize) -> bool {
    s.len() == digits
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) use crate::engineering::digest;

pub(super) fn json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_reader(
        fs::File::open(path).with_context(|| format!("opening {}", path.display()))?,
    )?)
}

pub(super) fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("missing {key}"))
}

pub(super) fn id(value: &Value) -> Result<u64> {
    value["id"]
        .as_u64()
        .filter(|&n| n > 0)
        .context("missing positive ID")
}

/// A retry here must be observational. No mutation passes through this function.
pub(super) fn lookup<T>(mut get: impl FnMut() -> Result<T>) -> Result<T> {
    for delay in [2, 5] {
        match get() {
            Ok(v) => return Ok(v),
            Err(e) => eprintln!("Read failed ({e:#}), retrying in {delay}s"),
        }
        thread::sleep(Duration::from_secs(delay));
    }
    get()
}

fn github() -> Command {
    let mut c = child("gh");
    if let Ok(token) = secret("GH_TOKEN") {
        c.env("GH_TOKEN", token);
    }
    c.args(["api", "--hostname", "github.com"]);
    c
}

pub(super) fn get(path: &str) -> Result<Value> {
    lookup(|| Ok(serde_json::from_slice(&output(github().arg(path))?)?))
}

// Actions returns a redirect for its JSON API, while a release asset needs
// the binary media type to avoid receiving the asset metadata instead.
fn download_accept(path: &str) -> Result<&'static str> {
    match path.split('/').collect::<Vec<_>>().as_slice() {
        ["repos", _, _, "actions", "artifacts", _, "zip"] => {
            Ok("Accept: application/vnd.github+json")
        }
        ["repos", _, _, "releases", "assets", _] => Ok("Accept: application/octet-stream"),
        _ => bail!("unknown GitHub download endpoint"),
    }
}

// A transport failure can include a signed redirect URL for a private
// artifact or draft APK. Only report a numeric HTTP status from gh.
fn download_status(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.split("HTTP ")
        .skip(1)
        .filter_map(|s| s.get(..3))
        .find(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .map(|s| format!(", HTTP {s}"))
        .unwrap_or_default()
}

pub(super) fn download_api(path: &str, dest: &Path, expected: &str) -> Result<()> {
    ensure!(checked_hex(expected, 64), "bad GitHub digest");
    let accept = download_accept(path)?;
    lookup(|| {
        let response = github()
            .args(["-H", accept, path])
            .stdout(fs::File::create(dest)?)
            .output()?;
        ensure!(
            response.status.success(),
            "GitHub download failed: {path} ({}{})",
            response.status,
            download_status(&response.stderr)
        );
        ensure!(digest(dest)? == expected, "GitHub download changed: {path}");
        Ok(())
    })
}

/// Make a single request. On an ambiguous outcome the caller must read back
/// its exact resource before resuming. Never automatically repeat a write.
pub(super) fn write_api(method: &str, path: &str, payload: &Value) -> Result<Value> {
    let mut c = github();
    c.args(["-X", method, path]);
    if !payload.is_null() {
        c.args(["--input", "-"]).stdin(Stdio::piped());
    }
    let mut proc = c.stdout(Stdio::piped()).spawn()?;
    if let Some(mut input) = proc.stdin.take() {
        input.write_all(&serde_json::to_vec(payload)?)?;
    }
    let o = proc.wait_with_output()?;
    ensure!(
        o.status.success(),
        "{method} {path}: {}. Inspect remote state before resuming.",
        o.status
    );
    if o.stdout.is_empty() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&o.stdout)?)
}

pub(super) fn upload(repo: &str, release: u64, file: &Path, name: &str) -> Result<()> {
    let url =
        format!("https://uploads.github.com/repos/{repo}/releases/{release}/assets?name={name}");
    run(github()
        .args([
            "-X",
            "POST",
            "-H",
            "Content-Type: application/octet-stream",
            "--silent",
            "--input",
        ])
        .arg(file)
        .arg(url))
}

/// Only a literal 404 is an absent registry version. Rate limits, timeouts
/// and invalid responses must not be interpreted as permission to upload.
pub(super) fn download(url: &str, file: &Path, allow_missing: bool) -> Result<bool> {
    lookup(|| {
        let status = text(
            child("curl")
                .args([
                    "-q",
                    "-sSL",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--connect-timeout",
                    "25",
                    "--max-time",
                    "360",
                    "--max-filesize",
                    "536870912",
                    "-A",
                    "mcbtodo-xtask (https://github.com/MCB-SMART-BOY/mcbtodo)",
                    "-w",
                    "%{http_code}",
                    "-o",
                ])
                .arg(file)
                .arg(url),
        )?;
        match status.as_str() {
            "200" => Ok(true),
            "404" if allow_missing => Ok(false),
            _ => bail!("HTTP {status} fetching {url}"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirected_download_errors_do_not_disclose_signed_urls() {
        let failure = "GET https://example.invalid/archive?sig=sensitive: EOF";
        assert_eq!(download_status(failure.as_bytes()), "");
        assert_eq!(
            download_status(format!("{failure} (HTTP 415)").as_bytes()),
            ", HTTP 415"
        );
        assert_eq!(download_status(b"HTTP secret"), "");
    }

    #[test]
    fn actions_zip_and_release_assets_request_different_representations() -> Result<()> {
        assert_eq!(
            download_accept("repos/a/b/actions/artifacts/1/zip")?,
            "Accept: application/vnd.github+json"
        );
        assert_eq!(
            download_accept("repos/a/b/releases/assets/2")?,
            "Accept: application/octet-stream"
        );
        assert!(download_accept("repos/a/b/actions/artifacts/1").is_err());
        Ok(())
    }

    #[test]
    fn external_builds_receive_no_release_secrets() {
        let cmd = child("cargo");
        for key in SECRETS.iter().copied().chain([
            "GITHUB_TOKEN",
            "GITHUB_ENV",
            "GITHUB_PATH",
            "GITHUB_OUTPUT",
            "GITHUB_STEP_SUMMARY",
            "CARGO_REGISTRIES_CRATES_IO_TOKEN",
            "GIT_SSH_COMMAND",
        ]) {
            assert!(
                cmd.get_envs().any(|(k, v)| k == key && v.is_none()),
                "inherited {key}"
            );
        }
    }
}
