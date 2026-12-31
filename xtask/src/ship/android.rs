//! Build in a normalized sibling pair. Only the isolated signing process
//! receives the password. The device runner reads the signed APK by asset ID.
use super::{
    Pair, actions, assets,
    checks::{self, Table},
    io::*,
};
use crate::android_device::{self, PACKAGE, SIGNER, VERSION, VERSION_CODE};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
};

mod draft;
mod locks;

const SHELL: &str = "mcbtodo-desktop/android/shell/Cargo.lock";

const PROOF: &str = "provenance-android.json";
const SUMS: &str = "SHA256SUMS-android";
const LOCKS: [&str; 7] = [
    "mcbtodo-desktop/Cargo.lock",
    "mcbtodo-desktop/android/Cargo.lock",
    "mcbtodo-desktop/android/gpui-test/Cargo.lock",
    "mcbtodo-desktop/android/history-tests/Cargo.lock",
    SHELL,
    "mcbtodo/apps/android-owner/Cargo.lock",
    "mcbtodo/apps/android/native/Cargo.lock",
];
const PUBLIC: [&str; 10] = [
    "mcbtodo-application",
    "mcbtodo-client",
    "mcbtodo-domain",
    "mcbtodo-platform",
    "mcbtodo-ports",
    "mcbtodo-protocol",
    "mcbtodo-storage-sqlite",
    "mcbtodo-vault",
    "mcbtodo-workflow",
    "meros-dag",
];

fn apk_name(pair: &Pair) -> String {
    format!("mcbtodo-android-{}.apk", pair.desktop.version)
}

fn keystore() -> Result<tempfile::NamedTempFile> {
    let mut key = tempfile::NamedTempFile::new()?;
    let data = STANDARD
        .decode(secret("ANDROID_KEYSTORE_B64")?.trim())
        .context("invalid base64 Android keystore")?;
    key.write_all(&data)?;
    let der = output(
        child("keytool")
            .env("ANDROID_STORE_PASSWORD", secret("ANDROID_STORE_PASSWORD")?)
            .args(["-exportcert", "-keystore"])
            .arg(key.path())
            .args([
                "-alias",
                &secret("ANDROID_KEY_ALIAS")?,
                "-storepass:env",
                "ANDROID_STORE_PASSWORD",
            ]),
    )?;
    ensure!(
        hex::encode(Sha256::digest(der)) == SIGNER,
        "Android production signing identity mismatch"
    );
    Ok(key)
}

pub(super) fn preflight(pair: &Pair) -> Result<()> {
    ensure!(
        pair.desktop.version == VERSION,
        "update the reviewed device version and version code first"
    );
    let dir = pair.desktop.root.join("android");
    let id = text(
        child("cargo")
            .current_dir(&dir)
            .args(["xtask", "production-id"]),
    )?;
    ensure!(
        id == format!("{PACKAGE}\t{VERSION}\t{VERSION_CODE}"),
        "Desktop production app ID, version or code differs from the Android device test"
    );
    drop(keystore()?);
    run(child("apksigner").arg("version"))?;
    run(child("aapt2").arg("version"))?;
    run(child("cargo")
        .current_dir(pair.desktop.root.join("android"))
        .args(["xtask", "build", "--check"]))?;
    Ok(())
}

fn signing_identity(file: &Path) -> Result<()> {
    let certs = text(
        child("apksigner")
            .args(["verify", "--verbose", "--print-certs"])
            .arg(file),
    )?;
    let badging = text(child("aapt2").args(["dump", "badging"]).arg(file))?;
    android_device::check_identity(&badging, &certs)?;
    ensure!(
        certs
            .lines()
            .any(|l| l.starts_with("Verified using v3 scheme ") && l.ends_with(": true")),
        "missing APK v3 signature"
    );
    run(child("zipalign").args(["-c", "-P", "16", "4"]).arg(file))
}

fn registry(lock: &str) -> Result<BTreeMap<String, Value>> {
    let doc: toml::Value = toml::from_str(lock)?;
    let mut out = BTreeMap::new();
    for item in doc["package"].as_array().context("Android package list")? {
        let name = item["name"].as_str().context("name")?;
        if !PUBLIC.contains(&name) {
            continue;
        }
        let sha = item
            .get("checksum")
            .and_then(|v| v.as_str())
            .context("Android checksum")?;
        let version = item["version"].as_str().context("version")?;
        ensure!(
            checked_hex(sha, 64)
                && item["source"].as_str()
                    == Some("registry+https://github.com/rust-lang/crates.io-index")
                && out
                    .insert(name.into(), json!({"sha256":sha,"version":version}))
                    .is_none(),
            "ambiguous Android registry package"
        );
    }
    ensure!(
        out.len() == PUBLIC.len(),
        "incomplete Android registry inputs"
    );
    Ok(out)
}

fn member(file: &Path, name: &str) -> Result<(usize, String)> {
    let b = output(child("unzip").arg("-p").arg(file).arg(name))?;
    Ok((b.len(), hex::encode(Sha256::digest(&b))))
}

fn native(file: &Path) -> Result<Table> {
    ["arm64-v8a", "x86_64"]
        .map(|abi| {
            let key = format!("lib/{abi}/libmcbtodo_desktop.so");
            Ok((key.clone(), member(file, &key)?.1))
        })
        .into_iter()
        .collect()
}

fn artifact(pair: &Pair, signed: &Path, unsigned_hash: &str) -> Result<Value> {
    let (bytes, hash) = member(signed, "classes.dex")?;
    ensure!(
        checked_hex(unsigned_hash, 64),
        "invalid unsigned APK digest"
    );
    Ok(json!({
        "filename":apk_name(pair),"application_id":PACKAGE,
        "version_name":pair.desktop.version,"version_code":VERSION_CODE.parse::<u32>()?,
        "min_sdk":26,"target_sdk":37,"declared_permissions":["android.permission.POST_NOTIFICATIONS"],
        "bytes":signed.metadata()?.len(),"sha256":digest(signed)?,"signer_certificate_sha256":SIGNER,
        "unsigned_sha256":unsigned_hash,"classes_dex_bytes":bytes,"classes_dex_sha256":hash,
        "native_library_sha256":native(signed)?
    }))
}

fn build(pair: &Pair, out: &Path) -> Result<Value> {
    let work = pair.tmp.path().join("registry-build");
    let target = pair.tmp.path().join("android-target");
    run(child("cargo")
        .current_dir(pair.desktop.root.join("android"))
        .env("CARGO_TARGET_DIR", &target)
        .args(["xtask", "registry-release"])
        .arg(&work))?;
    let unsigned = work.join("mcbtodo-unsigned.apk");
    let signed = out.join(apk_name(pair));
    let locks = LOCKS
        .iter()
        .map(|name| Ok((*name, digest(&work.join(name))?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let inputs = registry(&fs::read_to_string(work.join(SHELL))?)?;
    {
        let store = keystore()?;
        run(child("apksigner")
            .env("ANDROID_STORE_PASSWORD", secret("ANDROID_STORE_PASSWORD")?)
            .env("ANDROID_KEY_PASSWORD", secret("ANDROID_KEY_PASSWORD")?)
            .args(["sign", "--ks"])
            .arg(store.path())
            .args([
                "--ks-key-alias",
                &secret("ANDROID_KEY_ALIAS")?,
                "--ks-pass",
                "env:ANDROID_STORE_PASSWORD",
                "--key-pass",
                "env:ANDROID_KEY_PASSWORD",
                "--v2-signing-enabled",
                "true",
                "--v3-signing-enabled",
                "true",
                "--v4-signing-enabled",
                "false",
                "--out",
            ])
            .arg(&signed)
            .arg(&unsigned))?;
    }
    signing_identity(&signed)?;
    let content = |path: &Path| -> Result<BTreeSet<String>> {
        let text = text(child("unzip").arg("-Z1").arg(path))?;
        let all = text.lines().collect::<BTreeSet<_>>();
        ensure!(all.len() == text.lines().count(), "duplicate APK entry");
        Ok(all
            .into_iter()
            .filter(|f| !f.starts_with("META-INF/"))
            .map(str::to_owned)
            .collect())
    };
    let before = content(&unsigned)?;
    ensure!(before == content(&signed)?, "signing changed APK entries");
    for name in before {
        ensure!(
            member(&unsigned, &name)? == member(&signed, &name)?,
            "signing changed {name}"
        );
    }
    let proof = json!({
        "tag":pair.android_tag(),"source":{"mcbtodo":pair.core.sha,"mcbtodo-desktop":pair.desktop.sha},
        "toolchain":"stable","packaging":"cargo xtask","core_version":pair.core.version,"core_commit":pair.core.sha,
        "registry_lock_sha256":locks,"registry_packages":inputs,
        "artifacts":[artifact(pair,&signed,&digest(&unsigned)?)?]
    });
    fs::remove_dir_all(target)?;
    Ok(proof)
}

pub(super) fn verify(pair: &Pair, dir: &Path, crates: &Table) -> Result<()> {
    let name = apk_name(pair);
    let file = dir.join(&name);
    checks::check(dir, SUMS, &BTreeSet::from([PROOF.to_owned(), name]))?;
    signing_identity(&file)?;
    let proof = json(&dir.join(PROOF))?;
    let inputs = locks::verify(pair, &proof["registry_lock_sha256"], crates)?;
    for (n, v) in inputs.as_object().context("Android dependencies")? {
        if n == "meros-dag" {
            continue;
        }
        let stem = format!("{n}-{}", field(v, "version")?);
        ensure!(
            crates.get(&stem).is_some_and(|h| v["sha256"] == *h),
            "unverified Android input {stem}"
        );
    }
    let unsigned = field(&proof["artifacts"][0], "unsigned_sha256")?;
    ensure!(
        proof["tag"] == pair.android_tag()
            && proof["core_version"] == pair.core.version
            && proof["source"]["mcbtodo"] == pair.core.sha
            && proof["core_commit"] == pair.core.sha
            && proof["source"]["mcbtodo-desktop"] == pair.desktop.sha
            && proof["registry_packages"] == inputs
            && proof["toolchain"] == "stable"
            && proof["artifacts"] == json!([artifact(pair, &file, unsigned)?]),
        "inconsistent Android provenance"
    );
    pair.record(
        "android verified",
        json!({"signer_sha256":SIGNER,"sha256":digest(&file)?,"code":VERSION_CODE}),
    )
}

pub(super) fn ship(pair: &Pair, crates: &Table) -> Result<()> {
    for p in [&pair.core, &pair.desktop] {
        actions::tag(pair, p, &pair.android_tag())?;
    }
    actions::pushed(pair, &pair.core, "android.yml", &pair.android_tag(), 1)?;
    draft::deliver(pair, crates)
}
