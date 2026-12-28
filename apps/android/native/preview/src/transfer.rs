//! One-way export for the independently signed preview. The Android preferences
//! store and the original workspace remain read-only after platform recovery.
use anyhow::{Context, Result, bail, ensure};
use jni::{
    Env, jni_sig as sig, jni_str as js,
    objects::{JCharArray, JObject, JValue},
    strings::JNIStr,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Mutex,
};

const PREVIEW: &str = "io.github.mcbsmartboy.mcbtodo.preview";
const ARCHIVE_LIMIT: u64 = 256 * 1024 * 1024;
const RECORD_LIMIT: u64 = 4 * 1024 * 1024;
const CHUNK: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Verified {
    pub count: u64,
    pub digest: String,
    pub cleanup_failed: bool,
}

#[derive(Debug)]
pub(crate) struct Cleanup(io::Error);

impl std::fmt::Display for Cleanup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "private cleanup ({:?})", self.0.kind())
    }
}

// Read UTF-16 strictly. A lossy UTF-8 conversion would change the original
// request, including damaged evidence that must never be parsed and resubmitted.
fn text(env: &mut Env, value: &JObject) -> Result<String> {
    ensure!(
        !value.is_null() && env.is_instance_of(value, js!("java/lang/String"))?,
        "expected string"
    );
    let len = env
        .call_method(value, js!("length"), sig!("()I"), &[])?
        .i()?;
    ensure!((0..=RECORD_LIMIT as i32).contains(&len), "string too large");
    let array = env
        .call_method(value, js!("toCharArray"), sig!("()[C"), &[])?
        .l()?;
    let chars = env.cast_local::<JCharArray>(array)?;
    let mut units = vec![0u16; len as usize];
    chars.get_region(env, 0, &mut units)?;
    Ok(String::from_utf16(&units)?)
}

fn property(env: &mut Env, object: &JObject, method: &JNIStr) -> Result<String> {
    let value = env
        .call_method(object, method, sig!("()Ljava/lang/String;"), &[])?
        .l()?;
    text(env, &value)
}

fn directory(env: &mut Env, app: &JObject, method: &JNIStr) -> Result<PathBuf> {
    let file = env
        .call_method(app, method, sig!("()Ljava/io/File;"), &[])?
        .l()?;
    let path = PathBuf::from(property(env, &file, js!("getAbsolutePath"))?);
    ensure!(
        path.is_absolute() && path.symlink_metadata()?.is_dir(),
        "invalid app directory"
    );
    Ok(path.canonicalize()?)
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn verify_journal(data: &Path, empty: bool) -> Result<()> {
    let dir = data.join("shared_prefs");
    if let Some(meta) = metadata(&dir)? {
        ensure!(meta.is_dir(), "invalid preferences directory");
    }
    ensure!(
        metadata(&dir.join("decisions.xml.bak"))?.is_none(),
        "preferences recovery incomplete"
    );
    let xml = dir.join("decisions.xml");
    let Some(meta) = metadata(&xml)? else {
        return Ok(());
    };
    ensure!(meta.is_file() && meta.len() > 0, "invalid preferences file");
    if !empty {
        return Ok(());
    }
    // Android also returns an empty map on a failed decode. Require an actual
    // empty <map/> in that case, not an unparsed journal or a second document.
    let mut source = String::new();
    File::open(xml)?
        .take(RECORD_LIMIT + 1)
        .read_to_string(&mut source)?;
    ensure!(
        source.len() as u64 <= RECORD_LIMIT,
        "oversized empty journal"
    );
    let document = roxmltree::Document::parse_with_options(
        &source,
        roxmltree::ParsingOptions {
            nodes_limit: 4096,
            ..Default::default()
        },
    )
    .map_err(|_| anyhow::anyhow!("unreadable preferences"))?;
    let root = document.root_element();
    ensure!(
        root.has_tag_name("map")
            && root.tag_name().namespace().is_none()
            && root.children().all(|c| c.is_comment()
                || c.is_pi()
                || (c.is_text()
                    && c.text()
                        .is_some_and(|t| t.trim_matches([' ', '\r', '\n', '\t']).is_empty()))),
        "preferences were not decoded"
    );
    Ok(())
}

fn journal(env: &mut Env, app: &JObject) -> Result<Value> {
    let name = env.new_string("decisions")?;
    let prefs = env
        .call_method(
            app,
            js!("getSharedPreferences"),
            sig!("(Ljava/lang/String;I)Landroid/content/SharedPreferences;"),
            &[JValue::Object(&name), JValue::Int(0)],
        )?
        .l()?;
    // getAll waits for Android's .bak recovery. Use this same snapshot for all keys.
    let map = env
        .call_method(&prefs, js!("getAll"), sig!("()Ljava/util/Map;"), &[])?
        .l()?;
    let empty = env
        .call_method(&map, js!("isEmpty"), sig!("()Z"), &[])?
        .z()?;
    verify_journal(&directory(env, app, js!("getDataDir"))?, empty)?;
    let mut command = json!({"op":"export_preview"});
    for field in ["pending", "retired", "acknowledged"] {
        command[field] = env.with_local_frame(8, |env| -> Result<Value> {
            let key = env.new_string(field)?;
            let value = env
                .call_method(
                    &map,
                    js!("get"),
                    sig!("(Ljava/lang/Object;)Ljava/lang/Object;"),
                    &[JValue::Object(&key)],
                )?
                .l()?;
            if value.is_null() {
                ensure!(
                    !env.call_method(
                        &map,
                        js!("containsKey"),
                        sig!("(Ljava/lang/Object;)Z"),
                        &[JValue::Object(&key)]
                    )?
                    .z()?,
                    "null preference"
                );
                Ok(Value::Null)
            } else {
                Ok(Value::String(text(env, &value)?))
            }
        })?;
    }
    Ok(command)
}

// The private source and the reopened provider stream must each match the
// engine digest and the exact byte count. A zero return here always means EOF.
fn checked_copy(
    size: u64,
    expected: &str,
    mut read: impl FnMut(&mut [u8]) -> Result<usize>,
    mut write: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    ensure!((1..=ARCHIVE_LIMIT).contains(&size), "invalid archive size");
    let mut remaining = size;
    let mut sha = Sha256::new();
    let mut buffer = vec![0; CHUNK];
    loop {
        let n = read(&mut buffer)?;
        if n == 0 {
            break;
        }
        ensure!(
            n <= buffer.len() && n as u64 <= remaining,
            "excess archive data"
        );
        remaining -= n as u64;
        sha.update(&buffer[..n]);
        write(&buffer[..n])?;
    }
    ensure!(
        remaining == 0 && hex::encode(sha.finalize()) == expected,
        "archive verification failed"
    );
    Ok(())
}

fn read_count(n: i32) -> Result<usize> {
    match n {
        -1 => Ok(0),
        n if n > 0 && n as usize <= CHUNK => Ok(n as usize),
        _ => bail!("invalid provider read"),
    }
}

// JNI forbids most calls while an exception is pending. Convert the error
// before attempting close, including on a failed read or write.
fn finish<T>(env: &Env, result: Result<T>) -> Result<T> {
    if env.exception_check() {
        env.exception_clear();
        return result.and_then(|_| bail!("Android operation failed"));
    }
    result
}

fn with_stream(
    env: &mut Env,
    stream: &JObject,
    transfer: impl FnOnce(&mut Env) -> Result<()>,
) -> Result<()> {
    ensure!(!stream.is_null(), "provider returned no stream");
    let result = transfer(env);
    let result = finish(env, result);
    let close = env
        .call_method(stream, js!("close"), sig!("()V"), &[])
        .and_then(|v| v.v());
    result.and(finish(env, close.map_err(Into::into)))
}

fn send(
    env: &mut Env,
    resolver: &JObject,
    uri: &JObject,
    file: &mut File,
    size: u64,
    expected: &str,
) -> Result<()> {
    let array = env.new_byte_array(CHUNK)?;
    let mut signed = vec![0i8; CHUNK];
    let mode = env.new_string("wt")?;
    let out = env
        .call_method(
            resolver,
            js!("openOutputStream"),
            sig!("(Landroid/net/Uri;Ljava/lang/String;)Ljava/io/OutputStream;"),
            &[JValue::Object(uri), JValue::Object(&mode)],
        )?
        .l()?;
    with_stream(env, &out, |env| {
        checked_copy(
            size,
            expected,
            |buf| Ok(file.read(buf)?),
            |bytes| {
                for (dst, src) in signed.iter_mut().zip(bytes) {
                    *dst = src.cast_signed();
                }
                array.set_region(env, 0, &signed[..bytes.len()])?;
                env.call_method(
                    &out,
                    js!("write"),
                    sig!("([BII)V"),
                    &[
                        JValue::Object(&array),
                        JValue::Int(0),
                        JValue::Int(bytes.len() as i32),
                    ],
                )?
                .v()?;
                Ok(())
            },
        )
    })?;

    let input = env
        .call_method(
            resolver,
            js!("openInputStream"),
            sig!("(Landroid/net/Uri;)Ljava/io/InputStream;"),
            &[JValue::Object(uri)],
        )?
        .l()?;
    with_stream(env, &input, |env| {
        checked_copy(
            size,
            expected,
            |buf| {
                let n = read_count(
                    env.call_method(
                        &input,
                        js!("read"),
                        sig!("([B)I"),
                        &[JValue::Object(&array)],
                    )?
                    .i()?,
                )?;
                if n != 0 {
                    array.get_region(env, 0, &mut signed[..n])?;
                    for (dst, src) in buf.iter_mut().zip(&signed[..n]) {
                        *dst = src.cast_unsigned();
                    }
                }
                Ok(n)
            },
            |_| Ok(()),
        )
    })
}

fn archive(
    files: &Path,
    command: &Value,
    transfer: impl FnOnce(&mut File, u64, &str) -> Result<()>,
) -> Result<Verified> {
    // The dispatch lock covers snapshot creation only. Keep the fixed output
    // path exclusive through readback and cleanup across activity recreation.
    static BUSY: Mutex<()> = Mutex::new(());
    let _guard = BUSY
        .try_lock()
        .map_err(|_| anyhow::anyhow!("export in progress"))?;
    ensure!(command["op"] == "export_preview", "unexpected transfer");
    let path = files.join("workspace.out.tar");
    if let Some(meta) = metadata(&path)? {
        ensure!(meta.is_file(), "invalid staging file");
        fs::remove_file(&path)?;
    }
    let result = (|| {
        // No list/open fallback. The engine validates the selection and upgrades
        // old SQLite only on a private copy, never through a live owner.
        let raw = mcbtodo_mobile::dispatch(&files.join("workspace"), &command.to_string());
        let reply: Value = serde_json::from_str(&raw)?;
        ensure!(reply["ok"] == true, "preview export failed");
        let count = reply["count"].as_u64().context("missing item count")?;
        let digest = reply["sha256"].as_str().context("missing digest")?;
        ensure!(
            digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid digest"
        );
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && (1..=ARCHIVE_LIMIT).contains(&meta.len()),
            "invalid archive"
        );
        transfer(&mut File::open(&path)?, meta.len(), digest)?;
        Ok(Verified {
            count,
            digest: digest.to_owned(),
            cleanup_failed: false,
        })
    })();
    match fs::remove_file(path) {
        Ok(()) => result,
        Err(e) if e.kind() == io::ErrorKind::NotFound => result,
        Err(e) => result
            .map(|v| Verified {
                cleanup_failed: true,
                ..v
            })
            .context(Cleanup(e)),
    }
}

/// Called on an attached worker thread with application and URI global references.
pub fn export(env: &mut Env<'_>, app: &JObject<'_>, uri: &JObject<'_>) -> Result<Verified> {
    let result = env.with_local_frame(48, |env| -> Result<_> {
        ensure!(
            property(env, app, js!("getPackageName"))? == PREVIEW,
            "wrong package"
        );
        ensure!(
            !uri.is_null() && property(env, uri, js!("getScheme"))? == "content",
            "invalid destination"
        );
        let command = journal(env, app)?;
        let files = directory(env, app, js!("getFilesDir"))?;
        let resolver = env
            .call_method(
                app,
                js!("getContentResolver"),
                sig!("()Landroid/content/ContentResolver;"),
                &[],
            )?
            .l()?;
        archive(&files, &command, |file, size, digest| {
            send(env, &resolver, uri, file, size, digest)
        })
    });
    finish(env, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn empty_snapshot_requires_absent_or_genuinely_empty_preferences() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let data = tmp.path();
        verify_journal(data, true)?;
        let dir = data.join("shared_prefs");
        fs::create_dir(&dir)?;
        let xml = dir.join("decisions.xml");
        for valid in [
            "<map/>",
            "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map> \r\n</map>\n",
        ] {
            fs::write(&xml, valid)?;
            verify_journal(data, true)?;
        }
        for invalid in [
            "",
            "<map>",
            "<map>damaged</map>",
            "<map/><map/>",
            "<map/>garbage",
            "<set/>",
            "<map><string name='pending'>raw</string></map>",
            "<!DOCTYPE map [<!ENTITY e ' ' >]><map>&e;</map>",
        ] {
            fs::write(&xml, invalid)?;
            assert!(verify_journal(data, true).is_err());
        }
        fs::write(&xml, [0xff, 0xfe])?;
        assert!(verify_journal(data, true).is_err());
        fs::write(&xml, "<map><string name='pending'>raw</string></map>")?;
        verify_journal(data, false)?;
        let bak = dir.join("decisions.xml.bak");
        fs::write(&bak, "<map/>")?;
        for empty in [false, true] {
            assert!(verify_journal(data, empty).is_err());
        }
        fs::remove_file(&bak)?;
        symlink(dir.join("absent"), &bak)?;
        assert!(verify_journal(data, false).is_err());
        fs::remove_file(&bak)?;
        fs::remove_file(&xml)?;
        symlink(dir.join("missing"), &xml)?;
        assert!(verify_journal(data, true).is_err());
        Ok(())
    }

    #[test]
    fn readback_requires_matching_length_digest_and_real_eof() -> Result<()> {
        let bytes: Vec<u8> = (0..=255).cycle().take(2 * CHUNK + 3).collect();
        let size = bytes.len() as u64;
        let digest = hex::encode(Sha256::digest(&bytes));
        let mut source = bytes.as_slice();
        let mut written = Vec::new();
        checked_copy(
            size,
            &digest,
            |buf| Ok(source.read(buf)?),
            |part| {
                written.extend_from_slice(part);
                Ok(())
            },
        )?;
        assert_eq!(written, bytes);
        let verify =
            |mut data: &[u8]| checked_copy(size, &digest, |buf| Ok(data.read(buf)?), |_| Ok(()));
        verify(&written)?;
        assert!(verify(&written[..written.len() - 1]).is_err());
        written.push(0);
        assert!(verify(&written).is_err());
        written.pop();
        written[CHUNK] ^= 1;
        assert!(verify(&written).is_err());
        for n in [-2, 0, CHUNK as i32 + 1] {
            assert!(read_count(n).is_err());
        }
        assert_eq!(read_count(-1)?, 0);
        assert_eq!(read_count(CHUNK as i32)?, CHUNK);
        for invalid in [0, ARCHIVE_LIMIT + 1] {
            assert!(
                checked_copy(invalid, &digest, |_| panic!("unexpected read"), |_| Ok(())).is_err()
            );
        }
        assert!(checked_copy(size, &digest, |_| bail!("read failed"), |_| Ok(())).is_err());
        let mut source = bytes.as_slice();
        assert!(
            checked_copy(
                size,
                &digest,
                |buf| Ok(source.read(buf)?),
                |_| bail!("write failed")
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn preview_export_is_read_only_and_cleans_up_after_provider_errors() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let files = tmp.path();
        let stage = files.join("workspace.out.tar");
        let root = files.join("workspace");
        let raw = "  {未完成\n \"保留\": \"<&>🙂\"  ";
        let command = json!({
            "op":"export_preview", "pending":raw, "retired":"原文\n\n旧记录",
            "acknowledged":"00000000-0000-4000-8000-000000000099"
        });
        fs::write(&stage, "interrupted")?;
        assert!(archive(files, &command, |_, _, _| panic!("no workspace")).is_err());
        assert!(!root.exists() && !stage.exists());

        let list = || mcbtodo_mobile::dispatch(&root, r#"{"op":"list"}"#);
        let original = list();
        let board: Value = serde_json::from_str(&original)?;
        assert_eq!(board["ok"], true);
        assert!(archive(files, &command, |_, _, _| bail!("provider unavailable")).is_err());
        assert!(!stage.exists());

        // Inject a real unlink error only after the provider has finished.
        let obstruct = || -> Result<()> {
            fs::remove_file(&stage)?;
            fs::create_dir(&stage)?;
            Ok(())
        };
        let verified = archive(files, &command, |file, size, digest| {
            checked_copy(size, digest, |buf| Ok(file.read(buf)?), |_| Ok(()))?;
            obstruct()
        });
        assert!(verified?.cleanup_failed);
        fs::remove_dir(&stage)?;
        let failed = archive(files, &command, |_, _, _| {
            obstruct()?;
            Err(io::Error::from(io::ErrorKind::UnexpectedEof).into())
        })
        .unwrap_err();
        assert_eq!(
            failed.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert!(failed.is::<Cleanup>());
        fs::remove_dir(&stage)?;

        let dest = tempfile::tempdir()?;
        let input = dest.path().join("workspace.in.tar");
        let Verified {
            count,
            digest,
            cleanup_failed,
        } = archive(files, &command, |file, size, sha| {
            assert!(archive(files, &command, |_, _, _| Ok(())).is_err());
            let mut output = File::create(&input)?;
            checked_copy(
                size,
                sha,
                |buf| Ok(file.read(buf)?),
                |bytes| {
                    use std::io::Write;
                    Ok(output.write_all(bytes)?)
                },
            )
        })?;
        assert_eq!(count, 0);
        assert!(!cleanup_failed);
        assert!(!stage.exists());
        let review: Value = serde_json::from_str(&mcbtodo_mobile::handoff::dispatch(
            dest.path(),
            r#"{"op":"import","pending":null}"#,
        ))?;
        assert_eq!(review["status"], "review");
        assert_eq!(review["pending"], raw);
        assert_eq!(review["receipt"], "unverified");
        assert_eq!(review["sha256"], digest);
        let record: Value = serde_json::from_slice(&fs::read(
            dest.path()
                .join(".mcbtodo/android-handoff/android-handoff.json"),
        )?)?;
        for field in ["pending", "retired", "acknowledged"] {
            assert_eq!(record["source"]["decisions"][field], command[field]);
        }
        assert_eq!(list(), original);
        Ok(())
    }
}
