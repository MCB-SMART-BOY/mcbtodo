//! Build the export-only APK from the workspace, SDK resources and a restricted
//! native callback class. The release signer is managed separately.
mod manifest;
use super::{artifact, cargo, run};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

const ABIS: [(&str, &str); 2] = [("arm64-v8a", "aarch64"), ("x86_64", "x86_64")];
const JNI: &str = "libmcbtodo_preview.so";
const ID: &str = "io.github.mcbsmartboy.mcbtodo.preview";
const CLASS: &str = "io.github.mcbsmartboy.mcbtodo.MainActivity";
const OUTPUT: &str = "app-preview-unsigned.apk";

fn callbacks() -> Result<Vec<u8>> {
    use platform_dex::Callback::{ActivityResult, Click, Run};
    platform_dex::generate(CLASS, &[ActivityResult, Click, Run])
}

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
        "mcbtodo-preview",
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
    artifact(&mut cmd, "mcbtodo_preview", "cdylib", Some(JNI))
}

fn build(ndk: &Path, api: u16, output: &Path) -> Result<()> {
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

/// All intermediates stay on the same filesystem as the eventual artifacts.
pub fn package(sdk: &Path, output: &Path) -> Result<()> {
    use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};
    let tools = env::var_os("MCBTODO_BUILD_TOOLS")
        .map(PathBuf::from)
        .unwrap_or_else(|| sdk.join("build-tools/37.0.0"));
    let ndk = env::var_os("ANDROID_NDK_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| sdk.join("ndk/30.0.16248370"));
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("workspace")?;
    let app = root.join("../app/src");
    fs::create_dir_all(output)?;
    let tmp = tempfile::tempdir_in(output)?;
    let dir = tmp.path();
    let assets = dir.join("assets");
    fs::create_dir(&assets)?;
    for source in ["LICENSE", "docs/third-party-notices.md"] {
        let file = root.join("../../..").join(source);
        fs::copy(
            &file,
            assets.join(file.file_name().context("notice filename")?),
        )?;
    }
    let aapt2 = tools.join("aapt2");
    run(Command::new(&aapt2)
        .args(["compile", "--dir"])
        .arg(app.join("main/res"))
        .arg("-o")
        .arg(dir.join("main.zip")))?;
    let base = dir.join("base.apk");
    run(Command::new(&aapt2)
        .args(["link", "-I"])
        .arg(sdk.join("platforms/android-37.0/android.jar"))
        .arg("--manifest")
        .arg(app.join("main/AndroidManifest.xml"))
        .arg("-A")
        .arg(assets)
        .arg("-o")
        .arg(&base)
        .arg(dir.join("main.zip")))?;
    build(&ndk, 26, dir)?;
    let mut resources = ZipArchive::new(fs::File::open(base)?)?;
    let unaligned = dir.join("unaligned.apk");
    let mut writer = ZipWriter::new(fs::File::create(&unaligned)?);
    for i in 0..resources.len() {
        writer.raw_copy_file(resources.by_index_raw(i)?)?;
    }
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer.start_file("classes.dex", stored)?;
    writer.write_all(&callbacks()?)?;
    for (abi, _) in ABIS {
        writer.start_file(format!("lib/{abi}/{JNI}"), stored)?;
        io::copy(&mut fs::File::open(dir.join(abi).join(JNI))?, &mut writer)?;
    }
    writer.finish()?.sync_all()?;
    let apk = dir.join(OUTPUT);
    run(Command::new(tools.join("zipalign"))
        .args(["-P", "16", "4"])
        .arg(unaligned)
        .arg(&apk))?;
    let metadata = serde_json::json!({"applicationId":ID,"variantName":"preview",
        "elements":[{"versionCode":5, "versionName":"0.3.0-migration.1","outputFile":OUTPUT}]});
    fs::write(
        dir.join("output-metadata.json"),
        serde_json::to_vec_pretty(&metadata)?,
    )?;
    check(&tools, &apk)?;
    for file in [OUTPUT, "output-metadata.json", "unsigned.sha256"] {
        fs::rename(dir.join(file), output.join(file))?;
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
    ensure!(name == OUTPUT, "unexpected APK filename");
    let id = ID;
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
            && code == 5
            && version == "0.3.0-migration.1",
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
    {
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

// Keep old board resources, additional DEX files, fixtures and extra ABIs
// out of the transfer tool. Reject duplicate ZIP entries too.
const MEMBERS: &[&str] = &[
    "AndroidManifest.xml",
    "resources.arsc",
    "classes.dex",
    "assets/LICENSE",
    "assets/third-party-notices.md",
    "lib/arm64-v8a/libmcbtodo_preview.so",
    "lib/x86_64/libmcbtodo_preview.so",
    "res/drawable/brand.xml",
    "res/drawable/brand_mono.xml",
    "res/drawable/card.xml",
    "res/drawable/send.xml",
    "res/drawable/summary.xml",
    "res/drawable/warning.xml",
    "res/layout/handoff.xml",
    "res/mipmap-anydpi-v21/ic_launcher.xml",
    "res/xml/data_extraction_rules.xml",
];

fn verify_members(entries: &str) -> Result<()> {
    let mut expected = MEMBERS.to_vec();
    let mut actual = entries.lines().collect::<Vec<_>>();
    expected.sort_unstable();
    actual.sort_unstable();
    ensure!(
        actual == expected,
        "unexpected preview APK contents: {actual:?}"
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
    let entries = text(Command::new("unzip").arg("-Z1").arg(apk))?;
    verify_members(&entries)?;
    manifest::check(&tools.join("aapt"), apk)?;
    let bytecode = Command::new("unzip")
        .arg("-p")
        .arg(apk)
        .arg("classes.dex")
        .output()?;
    ensure!(
        bytecode.status.success() && bytecode.stdout == callbacks()?,
        "unexpected callback DEX"
    );
    ensure!(
        badging
            .lines()
            .any(|l| l.starts_with(&format!("launchable-activity: name='{CLASS}'")))
            && badging.contains("targetSdkVersion:'37'")
            && badging
                .lines()
                .any(|line| matches!(line, "minSdkVersion:'26'" | "sdkVersion:'26'")),
        "unexpected launcher or SDK"
    );
    let scratch = tempfile::tempdir()?;
    let dex = scratch.path().join("classes.dex");
    fs::write(&dex, &bytecode.stdout)?;
    run(Command::new(tools.join("dexdump")).arg("-c").arg(dex))?;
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
                .any(|word| word == "ANativeActivity_onCreate")
                && !exports.contains("Java_"),
            "missing {abi} JNI entry"
        );
        let binary = fs::read(&so)?;
        ensure!(
            !binary
                .windows(8)
                .any(|v| matches!(&v[..4], b"dex\n" | b"cdex")
                    && v[4..7].iter().all(u8::is_ascii_digit)
                    && v[7] == 0),
            "embedded DEX in {abi}"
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
    fn reject_legacy_layouts_and_extra_executables() {
        let expected = MEMBERS.join("\n");
        verify_members(&expected).unwrap();
        for extra in [
            "res/layout/board.xml",
            "res/layout/item.xml",
            "classes2.dex",
            "classes.dex",
            "lib/x86_64/libmcbtodo_ime_fixture.so",
        ] {
            assert!(verify_members(&format!("{expected}\n{extra}")).is_err());
        }
        assert!(
            verify_members(&expected.replace("res/layout/handoff.xml", "res/layout/board.xml"))
                .is_err()
        );
    }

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
