//! Gradle supplies its NDK, minimum API and generated JNI directory. Keep
//! target linkers and flags out of the host build and discover artifacts via Cargo.
use super::{artifact, cargo, run};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

const ABIS: [(&str, &str); 2] = [("arm64-v8a", "aarch64"), ("x86_64", "x86_64")];
const JNI: &str = "libmcbtodo_mobile.so";

fn compile(ndk: &Path, api: u16, arch: &str) -> Result<PathBuf> {
    let host = match env::consts::OS {
        "linux" => "linux-x86_64",
        "macos" => "darwin-x86_64",
        other => anyhow::bail!("unsupported NDK build host: {other}"),
    };
    let bin = ndk.join("toolchains/llvm/prebuilt").join(host).join("bin");
    let triple = format!("{arch}-linux-android");
    let key = triple.replace('-', "_");
    // A nonstandard build host can supply its own NDK-compatible wrappers.
    let cc = format!("CC_{key}");
    let ar = format!("AR_{key}");
    let linker = format!("CARGO_TARGET_{}_LINKER", key.to_ascii_uppercase());
    let clang = env::var_os(&cc)
        .unwrap_or_else(|| bin.join(format!("{triple}{api}-clang")).into_os_string());
    let mut cmd = cargo();
    cmd.args([
        "build",
        "--locked",
        "--release",
        "-p",
        "mcbtodo-mobile",
        "--lib",
        "--target",
        &triple,
    ])
    .env(&cc, &clang)
    .env(
        &ar,
        env::var_os(&ar).unwrap_or_else(|| bin.join("llvm-ar").into_os_string()),
    )
    .env(&linker, env::var_os(&linker).unwrap_or(clang));
    // Preserve cross sysroots and other caller-supplied target flags.
    const PAGE: &str = "link-arg=-Wl,-z,max-page-size=16384";
    if let Some(mut flags) = env::var_os("CARGO_ENCODED_RUSTFLAGS") {
        if !flags.is_empty() {
            flags.push("\x1f");
        }
        flags.push("-C\x1f");
        flags.push(PAGE);
        cmd.env("CARGO_ENCODED_RUSTFLAGS", flags);
    } else {
        let flags = env::var(format!(
            "CARGO_TARGET_{}_RUSTFLAGS",
            key.to_ascii_uppercase()
        ))
        .or_else(|_| env::var("RUSTFLAGS"))
        .unwrap_or_default();
        cmd.env("RUSTFLAGS", format!("{flags} -C {PAGE}"));
    }
    artifact(&mut cmd, "mcbtodo_mobile", "cdylib", Some(JNI))
}

pub fn build(ndk: &Path, api: u16, output: &Path) -> Result<()> {
    ensure!(
        ndk.is_dir() && api >= 26,
        "expected Android NDK directory and minimum API >= 26"
    );
    let mut libs = Vec::new();
    for (abi, arch) in ABIS {
        libs.push((abi, compile(ndk, api, arch)?));
    }
    for (abi, lib) in libs {
        let destination = output.join(abi);
        fs::create_dir_all(&destination)?;
        fs::copy(lib, destination.join(JNI))?;
    }
    Ok(())
}

fn text(cmd: &mut Command) -> Result<String> {
    let output = cmd.output().with_context(|| format!("running {cmd:?}"))?;
    ensure!(
        output.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn aligned(headers: &str) -> bool {
    let mut seen = false;
    for line in headers
        .lines()
        .filter(|line| line.split_whitespace().next() == Some("LOAD"))
    {
        seen = true;
        if !matches!(
            line.split_whitespace().next_back(),
            Some("0x4000" | "0x10000")
        ) {
            return false;
        }
    }
    seen
}

fn verify_package(name: &str, metadata: &Value, badging: &str) -> Result<()> {
    let id = match name {
        "app-preview-unsigned.apk" => "io.github.mcbsmartboy.mcbtodo.preview",
        "app-release-unsigned.apk" => "io.github.mcbsmartboy.mcbtodo",
        _ => anyhow::bail!("unexpected Android output name: {name}"),
    };
    let package = badging
        .lines()
        .find(|s| s.starts_with("package: "))
        .context("APK has no package declaration")?;
    let entry = &metadata["elements"][0];
    let code = entry["versionCode"]
        .as_u64()
        .context("missing versionCode")?;
    let version = entry["versionName"]
        .as_str()
        .context("missing versionName")?;
    ensure!(
        metadata["applicationId"] == id
            && entry["outputFile"] == name
            && code > 4
            && !version.is_empty(),
        "unexpected APK metadata for {name}"
    );
    for (field, value) in [
        ("name", id),
        ("versionCode", &code.to_string()),
        ("versionName", version),
    ] {
        let expected = format!("{field}='{value}'");
        ensure!(
            package.split_whitespace().any(|s| s == expected),
            "APK lacks {expected}"
        );
    }
    if id.ends_with(".preview") {
        ensure!(
            badging
                .lines()
                .any(|line| line == "application-label:'mcbtodo 预览版迁出'"),
            "unexpected migration app label"
        );
    }
    println!("Checked {id} {version} ({code})");
    Ok(())
}

fn verify_machine(so: &Path, arch: &str) -> Result<()> {
    let mut header = [0; 20];
    fs::File::open(so)?.read_exact(&mut header)?;
    let machine = match arch {
        "aarch64" => 183, // EM_AARCH64
        "x86_64" => 62,   // EM_X86_64
        _ => anyhow::bail!("unknown ABI {arch}"),
    };
    ensure!(
        &header[..6] == b"\x7fELF\x02\x01"
        && u16::from_le_bytes([header[16], header[17]]) == 3 // ET_DYN
        && u16::from_le_bytes([header[18], header[19]]) == machine,
        "expected a 64-bit {arch} ELF shared library"
    );
    Ok(())
}

pub fn check(tools: &Path, apk: &Path) -> Result<()> {
    let dir = apk.parent().context("missing APK directory")?;
    let metadata = dir.join("output-metadata.json");
    let badging = text(
        Command::new(tools.join("aapt"))
            .args(["dump", "badging"])
            .arg(apk),
    )?;
    verify_package(
        apk.file_name()
            .and_then(|s| s.to_str())
            .context("invalid APK name")?,
        &serde_json::from_slice(&fs::read(&metadata)?)?,
        &badging,
    )?;
    run(Command::new(tools.join("zipalign"))
        .args(["-c", "-P", "16", "4"])
        .arg(apk))?;
    let scratch = tempfile::tempdir()?;
    for (abi, arch) in ABIS {
        let so = scratch.path().join(format!("{abi}.so"));
        run(Command::new("unzip")
            .arg("-p")
            .arg(apk)
            .arg(format!("lib/{abi}/{JNI}"))
            .stdout(fs::File::create(&so)?))?;
        verify_machine(&so, arch)?;
        let exports = text(
            Command::new("readelf")
                .args(["--dyn-syms", "--wide"])
                .arg(&so),
        )?;
        ensure!(
            exports
                .split_whitespace()
                .any(|word| word == "Java_io_github_mcbsmartboy_mcbtodo_NativeBridge_dispatch"),
            "missing {abi} JNI entry"
        );
        let headers = text(Command::new("readelf").arg("-lW").arg(&so))?;
        ensure!(aligned(&headers), "bad ELF load alignment for {abi}");
    }
    let mut checksums = String::new();
    for path in [apk, &metadata] {
        let hash = hex::encode(Sha256::digest(fs::read(path)?));
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("invalid APK filename")?;
        checksums.push_str(&format!("{hash}  {name}\n"));
    }
    fs::write(dir.join("unsigned.sha256"), checksums)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_and_metadata_must_identify_the_same_upgrade() {
        let file = "app-preview-unsigned.apk";
        let id = "io.github.mcbsmartboy.mcbtodo.preview";
        let metadata = serde_json::json!({"applicationId":id,
            "elements":[{"versionCode":5, "versionName":"0.3.0-migration.1","outputFile":file}]});
        let manifest = format!(
            "package: name='{id}' versionCode='5' versionName='0.3.0-migration.1'\napplication-label:'mcbtodo 预览版迁出'"
        );
        verify_package(file, &metadata, &manifest).unwrap();
        assert!(verify_package(file, &metadata, &manifest.replace("预览版迁出", "P2")).is_err());
        assert!(verify_package(file, &metadata, &manifest.replace(".preview", "")).is_err());
        assert!(verify_package(file, &metadata, &manifest.replace("'5'", "'4'")).is_err());
        assert!(verify_package("app-release-unsigned.apk", &metadata, &manifest).is_err());
    }

    #[test]
    fn every_load_segment_must_be_aligned() {
        assert!(aligned(" LOAD 0x1 0x4000\n  LOAD 0x2 0x10000"));
        assert!(!aligned(" LOAD 0x1 0x4000\n  LOAD 0x2 0x1000"));
        assert!(!aligned(" NOTE 0x4000"));
    }
}
