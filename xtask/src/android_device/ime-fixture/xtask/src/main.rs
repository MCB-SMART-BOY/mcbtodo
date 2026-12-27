//! Build a single-ABI, unsigned, testOnly input service. No install or signing commands.
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail, ensure};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const LIB: &str = "libmcbtodo_ime_fixture.so";
const NDK: &str = "ndk/30.0.16248370/toolchains/llvm/prebuilt/linux-x86_64/bin";

fn checked(command: &mut Command) -> Result<()> {
    let result = command.status().context("starting fixture tool")?;
    ensure!(result.success(), "fixture tool failed with {result}");
    Ok(())
}

fn native(abi: &str, sdk: &Path, dir: &Path) -> Result<Vec<u8>> {
    let (target, machine) = match abi {
        "arm64-v8a" => ("aarch64-linux-android", 183u16),
        "x86_64" => ("x86_64-linux-android", 62),
        _ => bail!("expected arm64-v8a or x86_64"),
    };
    let prefix = format!("CARGO_TARGET_{}", target.to_uppercase().replace('-', "_"));
    let linker = format!("{prefix}_LINKER");
    let flags = format!("{prefix}_RUSTFLAGS");
    let target_dir = dir.join("target");
    let mut build = Command::new(env!("CARGO"));
    build
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
        .args([
            "build",
            "--locked",
            "--offline",
            "--release",
            "-p",
            "mcbtodo-ime-fixture",
            "--target",
            target,
            "--target-dir",
        ])
        .arg(&target_dir);
    // The isolated ARM build host supplies a compatible NDK tool wrapper and sysroot.
    if env::var_os(&linker).is_none() {
        build.env(&linker, sdk.join(NDK).join(format!("{target}26-clang")));
    }
    build.env(
        &flags,
        format!(
            "{} -C link-arg=-Wl,-z,max-page-size=16384",
            env::var(&flags).unwrap_or_default()
        ),
    );
    checked(&mut build)?;
    let lib = fs::read(target_dir.join(target).join("release").join(LIB))?;
    ensure!(
        lib.starts_with(b"\x7fELF\x02\x01")
            && lib.get(18..20) == Some(machine.to_le_bytes().as_slice()),
        "wrong ELF target"
    );
    for method in [
        "onCreateInputView",
        "onClick",
        "onEvaluateFullscreenMode",
        "onEvaluateInputViewShown",
    ] {
        let name = format!("Java_io_github_mcbsmartboy_mcbtodo_imefixture_TestIme_{method}\0");
        ensure!(
            lib.windows(name.len()).any(|w| w == name.as_bytes()),
            "missing JNI callback {method}"
        );
    }
    Ok(lib)
}

fn build(abi: &str, sdk: &Path, output: &Path) -> Result<()> {
    ensure!(
        sdk.is_absolute() && output.is_absolute(),
        "absolute SDK and output paths required"
    );
    ensure!(!output.try_exists()?, "fixture output already exists");
    let tmp = tempfile::Builder::new()
        .prefix("mcbtodo-ime-")
        .tempdir_in(output.parent().unwrap())?;
    let dir = tmp.path();
    let lib = native(abi, sdk, dir)?;
    let dex = platform_dex::generate_test_ime()?;
    fs::create_dir_all(dir.join("res/xml"))?;
    fs::write(
        dir.join("res/xml/method.xml"),
        include_bytes!("../../res/xml/method.xml"),
    )?;
    fs::write(
        dir.join("AndroidManifest.xml"),
        include_bytes!("../../AndroidManifest.xml"),
    )?;
    fs::create_dir(dir.join("compiled"))?;
    let sdk_tool = |name: &str| {
        let mut command = Command::new(sdk.join("build-tools/37.0.0").join(name));
        command.current_dir(dir);
        command
    };
    checked(sdk_tool("aapt2").args(["compile", "res/xml/method.xml", "-o", "compiled"]))?;
    checked(
        sdk_tool("aapt2")
            .args(["link", "-I"])
            .arg(sdk.join("platforms/android-37.0/android.jar"))
            .args([
                "--manifest",
                "AndroidManifest.xml",
                "--version-code",
                "1",
                "--version-name",
                "1-test",
                "-o",
                "base.apk",
                "compiled/xml_method.xml.flat",
            ]),
    )?;
    // Re-emit the SDK's ZIP headers together. Appending a new central directory
    // to the untouched resource headers can produce inconsistent version fields.
    let mut resources = ZipArchive::new(File::open(dir.join("base.apk"))?)?;
    let mut apk = ZipWriter::new(File::create_new(dir.join("packed.apk"))?);
    for i in 0..resources.len() {
        apk.raw_copy_file(resources.by_index_raw(i)?)?;
    }
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    apk.start_file("classes.dex", stored)?;
    apk.write_all(&dex)?;
    let library = format!("lib/{abi}/{LIB}");
    apk.start_file(&library, stored)?;
    apk.write_all(&lib)?;
    apk.finish()?;
    checked(sdk_tool("zipalign").args(["-P", "16", "4", "packed.apk", "aligned.apk"]))?;
    checked(sdk_tool("zipalign").args(["-c", "-P", "16", "4", "aligned.apk"]))?;
    let aligned = dir.join("aligned.apk");
    let zip = ZipArchive::new(File::open(&aligned)?)?;
    let expected = [
        "AndroidManifest.xml",
        "res/xml/method.xml",
        "resources.arsc",
        "classes.dex",
        &library,
    ];
    ensure!(
        zip.len() == expected.len()
            && expected.iter().all(|file| zip
                .file_names()
                .any(|entry| entry.is_ok_and(|name| name == *file))),
        "unexpected fixture payload"
    );
    // The link is created only after all checks. Removing the temporary directory
    // leaves a single private unsigned APK and can never overwrite an existing file.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&aligned, fs::Permissions::from_mode(0o600))?;
    }
    fs::hard_link(&aligned, output)?;
    tmp.close()?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [abi, output] = args.as_slice() else {
        bail!("use cargo xtask <arm64-v8a|x86_64> <absolute output path>");
    };
    let sdk = PathBuf::from(env::var_os("ANDROID_HOME").context("missing ANDROID_HOME")?);
    build(
        abi.to_str().context("expected ABI")?,
        &sdk,
        Path::new(output),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_small_test_adapter_is_in_the_dex() -> Result<()> {
        let dex = platform_dex::generate_test_ime()?;
        let contains = |symbol: &[u8]| dex.windows(symbol.len()).any(|w| w == symbol);
        for entry in [
            b"Landroid/inputmethodservice/InputMethodService;".as_slice(),
            b"Landroid/view/View$OnClickListener;",
            b"mcbtodo_ime_fixture",
            b"Lio/github/mcbsmartboy/mcbtodo/imefixture/TestIme;",
        ] {
            assert!(contains(entry));
        }
        assert!(!contains(b"NativeActivity"));
        assert!(!contains(b"InputConnection"));
        assert_eq!(dex, platform_dex::generate_test_ime()?);
        Ok(())
    }

    #[test]
    fn no_input_apk_and_no_overwrite() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let out = temp.path().join("out.apk");
        assert!(build("other", temp.path(), &out).is_err());
        assert!(!out.exists());
        fs::write(&out, "sentinel")?;
        assert!(build("x86_64", temp.path(), &out).is_err());
        assert_eq!(fs::read(&out)?, b"sentinel");
        Ok(())
    }
}
