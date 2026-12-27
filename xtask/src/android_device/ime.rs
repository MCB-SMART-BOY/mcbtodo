//! Build the reviewed fixture from this checkout. Nothing is fetched by the APK
//! builder, and no prebuilt input method can be supplied to the device command.
use super::*;
use std::{io::Read, os::unix::fs::PermissionsExt};

pub(super) const IME_PACKAGE: &str = "io.github.mcbsmartboy.mcbtodo.imefixture";
pub(super) const IME: &str = "io.github.mcbsmartboy.mcbtodo.imefixture/.TestIme";

pub(super) struct Fixture {
    pub(super) apk: PathBuf,
    pub(super) sha: String,
}

fn check_manifest(badging: &str, manifest: &str) -> Result<()> {
    let flag = |name: &str, value: &str| {
        manifest.lines().any(|line| {
            line.contains(&format!(":{name}(")) && line.ends_with(&format!(")={value}"))
        })
    };
    ensure!(
        badging.starts_with(&format!(
            "package: name='{IME_PACKAGE}' versionCode='1' versionName='1-test'"
        )) && badging.lines().any(|s| s == "native-code: 'x86_64'")
            && !badging.contains("uses-permission")
            && !badging.contains("application-debuggable")
            && !badging.contains("launchable-activity")
            && manifest.matches("E: service (").count() == 1
            && manifest.contains("\"android.permission.BIND_INPUT_METHOD\"")
            && manifest.contains("\"android.view.InputMethod\"")
            && manifest.contains("\".TestIme\"")
            && flag("testOnly", "true")
            && flag("allowBackup", "false")
            && flag("extractNativeLibs", "false")
            && [
                "uses-permission",
                "E: activity",
                "E: receiver",
                "E: provider"
            ]
            .iter()
            .all(|s| !manifest.contains(s)),
        "unexpected test input service, signature requirements or permissions"
    );
    Ok(())
}

impl Job {
    fn build_unsigned_ime(&self, dir: &Path) -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/android_device/ime-fixture");
        let cargo = Path::new(env!("CARGO"));
        let bin = cargo
            .parent()
            .context("missing stable toolchain directory")?;
        let cache = env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))
            .context("missing offline Cargo cache")?;
        ensure!(
            cargo.is_absolute() && cache.is_absolute(),
            "absolute Cargo paths required"
        );
        let unsigned = dir.join("aligned.apk");
        let mut build = self.command("/usr/bin/timeout");
        build
            .current_dir(root)
            .env_remove("JAVA_TOOL_OPTIONS")
            .env_remove("JAVA_HOME")
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("CARGO_HOME", cache)
            .env("CARGO_NET_OFFLINE", "true")
            .env("CARGO_TARGET_DIR", dir.join("host"))
            .env("CARGO_BUILD_JOBS", "2")
            .env("CARGO_PROFILE_DEV_DEBUG", "0")
            .env("CARGO_INCREMENTAL", "0")
            .args(["--kill-after=10", "360"])
            .arg(cargo)
            .args(["xtask", "x86_64"])
            .arg(&unsigned);
        output(&mut build)?;
        let meta = private(&unsigned)?;
        ensure!(
            meta.is_file() && meta.nlink() == 1,
            "expected one private fixture APK"
        );
        let tool = |name: &str| self.tool(self.sdk.join("build-tools/37.0.0").join(name));
        let badge = output(tool("aapt2").args(["dump", "badging"]).arg(&unsigned))?;
        let manifest = output(
            tool("aapt2")
                .args(["dump", "xmltree", "--file", "AndroidManifest.xml"])
                .arg(&unsigned),
        )?;
        check_manifest(&badge, &manifest)?;
        output(
            tool("zipalign")
                .args(["-c", "-P", "16", "4"])
                .arg(&unsigned),
        )?;
        Ok(())
    }

    pub(super) fn prepare_ime(&self) -> Result<Fixture> {
        let work = tempfile::Builder::new()
            .prefix("test-ime-")
            .tempdir_in(&self.stage)?;
        let dir = work.path();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        self.build_unsigned_ime(dir)?;
        let tools = self.sdk.join("build-tools/37.0.0");
        let run = |exe: PathBuf| {
            let mut cmd = self.tool(exe);
            cmd.current_dir(dir);
            cmd
        };
        let android = |name: &str| run(tools.join(name));
        // Credentials are generated for this test only, confined to the private build
        // directory, and removed before any emulator is started.
        let mut random = [0u8; 32];
        fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
        fs::write(dir.join("pass"), hex::encode(random))?;
        output(run(self.java.join("bin/keytool")).args([
            "-genkeypair",
            "-keystore",
            "fixture.p12",
            "-storetype",
            "PKCS12",
            "-storepass:file",
            "pass",
            "-alias",
            "fixture",
            "-keyalg",
            "RSA",
            "-keysize",
            "2048",
            "-validity",
            "1",
            "-dname",
            "CN=Disposable mcbtodo input test",
        ]))?;
        // Match this run's public certificate exactly, independent of release identities.
        output(run(self.java.join("bin/keytool")).args([
            "-exportcert",
            "-keystore",
            "fixture.p12",
            "-storepass:file",
            "pass",
            "-alias",
            "fixture",
            "-file",
            "fixture.cer",
        ]))?;
        let signer = crate::engineering::digest(&dir.join("fixture.cer"))?;
        let apk = self.stage.join("ime-test.apk");
        output(
            android("apksigner")
                .args([
                    "sign",
                    "--ks",
                    "fixture.p12",
                    "--ks-key-alias",
                    "fixture",
                    "--ks-pass",
                    "file:pass",
                    "--v4-signing-enabled",
                    "false",
                    "--out",
                ])
                .arg(&apk)
                .arg("aligned.apk"),
        )?;
        let cert = output(
            android("apksigner")
                .args(["verify", "--verbose", "--print-certs"])
                .arg(&apk),
        )?;
        check_signer(&cert, &signer)?;
        ensure!(
            signer != SIGNER && cert.contains("CN=Disposable mcbtodo input test"),
            "expected a separate test signer"
        );
        output(android("zipalign").args(["-c", "-P", "16", "4"]).arg(&apk))?;
        fs::set_permissions(&apk, fs::Permissions::from_mode(0o600))?;
        work.close()?;
        let sha = crate::engineering::digest(&apk)?;
        self.record(&format!(
            "Verified local Rust testOnly x86_64 IME, 16 KiB alignment and disposable signature, sha256={sha}"
        ))?;
        Ok(Fixture { apk, sha })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_x86_64_test_service_without_permissions() -> Result<()> {
        let badge = format!(
            "package: name='{IME_PACKAGE}' versionCode='1' versionName='1-test'\nnative-code: 'x86_64'"
        );
        let manifest = r#"E: application (line=4)
A: android:testOnly(1)=true
A: android:allowBackup(2)=false
A: android:extractNativeLibs(3)=false
E: service (line=5)
A: android:name(4)=".TestIme"
A: android:permission(5)="android.permission.BIND_INPUT_METHOD"
A: android:name(6)="android.view.InputMethod""#;
        check_manifest(&badge, manifest)?;
        for wrong in [
            badge.replace(IME_PACKAGE, PACKAGE),
            badge.replace("x86_64", "arm64-v8a"),
            format!("{badge}\nlaunchable-activity: name='external'"),
            format!("{badge}\nuses-permission: name='android.permission.INTERNET'"),
        ] {
            assert!(check_manifest(&wrong, manifest).is_err());
        }
        for wrong in [
            manifest.replace(".TestIme", ".Other"),
            manifest.replace("BIND_INPUT_METHOD", "INTERNET"),
            manifest.replace("testOnly(1)=true", "testOnly(1)=false"),
            manifest.replace("allowBackup(2)=false", "allowBackup(2)=true"),
            format!("{manifest}\nE: service (line=8)"),
            format!("{manifest}\nE: uses-permission (line=8)"),
            format!("{manifest}\nE: provider (line=8)"),
        ] {
            assert!(check_manifest(&badge, &wrong).is_err());
        }
        Ok(())
    }
}
