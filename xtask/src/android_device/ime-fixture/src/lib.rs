//! Disposable emulator fixture. Every outgoing operation has a fixed payload.
//! The input connection is used only for composing or committing that payload.
mod view;

use jni::{
    JNIEnv,
    errors::Result,
    objects::{JObject, JString, JValue},
    sys::{jboolean, jobject},
};

const APP: &str = "io.github.mcbsmartboy.mcbtodo";
const TEXT: &str = "安卓排程验证";
const PLUS: &str = "安卓排程验证🙂";
const NO_EXTRACT_UI: i32 = 0x1000_0000;
const NO_PERSONALIZED_LEARNING: i32 = 0x0100_0000;
const NO_FULLSCREEN: i32 = 0x0200_0000;
const REQUIRED: i32 = NO_EXTRACT_UI | NO_PERSONALIZED_LEARNING | NO_FULLSCREEN;
const MULTILINE_TEXT: i32 = 0x0002_0001;
// android.text.InputType.TYPE_TEXT_FLAG_ENABLE_TEXT_SUGGESTION_SELECTED (API 37).
// No other optional inputType bits are accepted.
const MULTILINE_WITH_SELECTION: i32 = MULTILINE_TEXT | 0x0020_0000;

#[derive(Debug, PartialEq, Eq)]
struct Key {
    label: &'static str,
    payload: &'static str,
    composing: bool,
}

const KEYS: [Key; 4] = [
    Key {
        label: "预编辑",
        payload: TEXT,
        composing: true,
    },
    Key {
        label: "确认",
        payload: TEXT,
        composing: false,
    },
    Key {
        label: "预编辑+",
        payload: PLUS,
        composing: true,
    },
    Key {
        label: "确认+",
        payload: PLUS,
        composing: false,
    },
];

fn fixture_vm(arm: bool, hardware: &str, device: &str, product: &str, build: &str) -> bool {
    if arm {
        hardware == "cutf_cvm"
            && device == "vsoc_arm64_only"
            && product == "aosp_cf_arm64_only_phone"
            && build == "CP4A.261205.010"
    } else {
        hardware == "ranchu" && product.starts_with("sdk_gphone") && product.ends_with("x86_64")
    }
}

fn allowed_vm(env: &mut JNIEnv) -> Result<bool> {
    let mut property = |field: &str| -> Result<String> {
        let value = env
            .get_static_field("android/os/Build", field, "Ljava/lang/String;")?
            .l()?;
        Ok(env.get_string(&JString::from(value))?.into())
    };
    Ok(cfg!(all(
        target_os = "android",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )) && fixture_vm(
        cfg!(target_arch = "aarch64"),
        &property("HARDWARE")?,
        &property("DEVICE")?,
        &property("PRODUCT")?,
        &property("ID")?,
    ))
}

// Match the native host's exact title EditText. No type variation, including any
// password or web-password variant, is allowed. Never request editor contents.
fn accepts(package: &str, kind: i32, field: i32, options: i32, private: bool) -> bool {
    package == APP
        && matches!(kind, MULTILINE_TEXT | MULTILINE_WITH_SELECTION)
        && field == -1
        && options & REQUIRED == REQUIRED
        && !private
}

fn send(env: &mut JNIEnv, service: &JObject, button: &JObject) -> Result<()> {
    if !allowed_vm(env)? || !env.is_instance_of(button, "android/widget/Button")? {
        return Ok(());
    }
    let id = env.call_method(button, "getId", "()I", &[])?.i()?;
    let Some(key) = id.checked_sub(1).and_then(|i| KEYS.get(i as usize)) else {
        return Ok(());
    };
    let editor = env
        .call_method(
            service,
            "getCurrentInputEditorInfo",
            "()Landroid/view/inputmethod/EditorInfo;",
            &[],
        )?
        .l()?;
    if editor.is_null() {
        return Ok(());
    }
    let target = env
        .get_field(&editor, "packageName", "Ljava/lang/String;")?
        .l()?;
    if target.is_null() {
        return Ok(());
    }
    let package: String = env.get_string(&JString::from(target))?.into();
    if !accepts(
        &package,
        env.get_field(&editor, "inputType", "I")?.i()?,
        env.get_field(&editor, "fieldId", "I")?.i()?,
        env.get_field(&editor, "imeOptions", "I")?.i()?,
        !env.get_field(&editor, "privateImeOptions", "Ljava/lang/String;")?
            .l()?
            .is_null(),
    ) {
        return Ok(());
    }
    let connection = env
        .call_method(
            service,
            "getCurrentInputConnection",
            "()Landroid/view/inputmethod/InputConnection;",
            &[],
        )?
        .l()?;
    if !connection.is_null() {
        let text = env.new_string(key.payload)?;
        let method = if key.composing {
            "setComposingText"
        } else {
            "commitText"
        };
        env.call_method(
            &connection,
            method,
            "(Ljava/lang/CharSequence;I)Z",
            &[JValue::Object(&text), JValue::Int(1)],
        )?;
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mcbsmartboy_mcbtodo_imefixture_TestIme_onEvaluateFullscreenMode(
    _: JNIEnv,
    _: JObject,
) -> jboolean {
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mcbsmartboy_mcbtodo_imefixture_TestIme_onEvaluateInputViewShown(
    mut env: JNIEnv,
    _: JObject,
) -> jboolean {
    allowed_vm(&mut env).unwrap_or(false).into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mcbsmartboy_mcbtodo_imefixture_TestIme_onCreateInputView(
    mut env: JNIEnv,
    service: JObject,
) -> jobject {
    if !allowed_vm(&mut env).unwrap_or(false) {
        return std::ptr::null_mut();
    }
    view::panel(&mut env, &service)
        .map(JObject::into_raw)
        .unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mcbsmartboy_mcbtodo_imefixture_TestIme_onClick(
    mut env: JNIEnv,
    service: JObject,
    button: JObject,
) {
    let _ = send(&mut env, &service, &button);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_designated_virtual_machines() {
        let arm = (
            "cutf_cvm",
            "vsoc_arm64_only",
            "aosp_cf_arm64_only_phone",
            "CP4A.261205.010",
        );
        let avd = ("ranchu", "emu64xa", "sdk_gphone64_x86_64", "AVD");
        assert!(fixture_vm(true, arm.0, arm.1, arm.2, arm.3));
        assert!(fixture_vm(false, avd.0, avd.1, avd.2, avd.3));
        assert!(!fixture_vm(false, arm.0, arm.1, arm.2, arm.3));
        assert!(!fixture_vm(true, arm.0, arm.1, arm.2, "other"));
        assert!(!fixture_vm(false, "physical", avd.1, avd.2, avd.3));
        assert!(!fixture_vm(
            false,
            avd.0,
            avd.1,
            "sdk_gphone64_arm64",
            avd.3
        ));
    }

    #[test]
    fn only_the_disposable_title_field_can_receive_text() {
        assert!(accepts(APP, MULTILINE_TEXT, -1, REQUIRED | 6, false));
        for package in [
            "",
            "other",
            "io.github.mcbsmartboy.mcbtodo.preview",
            "io.github.mcbsmartboy.mcbtodo.desktop.lab",
        ] {
            assert!(!accepts(package, MULTILINE_TEXT, -1, REQUIRED, false));
        }
        // Exhaust all class + variation combinations including visible, web and number passwords.
        for kind in [0x20001, 0x220001] {
            assert!(accepts(APP, kind, -1, 0x53000006, false));
            assert!(!accepts(APP, kind, -1, 0x52000006, false));
            for bits in 0..=0xfff {
                assert_eq!(
                    accepts(APP, kind & !0xfff | bits, -1, REQUIRED, false),
                    bits == 1
                );
            }
            for bit in 12..32 {
                let changed = kind ^ (1 << bit);
                assert_eq!(accepts(APP, changed, -1, REQUIRED, false), bit == 21);
            }
        }
        for options in [
            0,
            REQUIRED ^ NO_FULLSCREEN,
            REQUIRED ^ NO_EXTRACT_UI,
            REQUIRED ^ NO_PERSONALIZED_LEARNING,
        ] {
            assert!(!accepts(APP, MULTILINE_TEXT, -1, options, false));
        }
        assert!(!accepts(APP, MULTILINE_TEXT, 42, REQUIRED, false));
        assert!(!accepts(APP, MULTILINE_TEXT, -1, REQUIRED, true));
        assert_eq!(
            KEYS.each_ref().map(|k| (k.label, k.payload, k.composing)),
            [
                ("预编辑", TEXT, true),
                ("确认", TEXT, false),
                ("预编辑+", PLUS, true),
                ("确认+", PLUS, false)
            ]
        );
    }
}
