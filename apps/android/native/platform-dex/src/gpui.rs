//! Signatures shared with GPUI's RegisterNatives table. A framework method
//! that is not listed here keeps the platform's original implementation.
use super::{Class, Method, Proto, VIEW};
const CONNECTION: &str = "Landroid/view/inputmethod/InputConnection;";
const KEY: &str = "Landroid/view/KeyEvent;";
const NODE: &str = "Landroid/view/accessibility/AccessibilityNodeInfo;";
const PROVIDER: &str = "Landroid/view/accessibility/AccessibilityNodeProvider;";

pub(super) fn ime() -> [Class<'static>; 2] {
    let input = "Lio/github/mcbsmartboy/mcbtodo/bridge/GpuiInput;";
    let wrapper = "Lio/github/mcbsmartboy/mcbtodo/bridge/GpuiConnection;";
    let connection = |name, args| Method::new(wrapper, name, Proto("Z", args));
    [
        Class {
            owner: input,
            parent: "Landroid/widget/EditText;",
            arguments: &["Landroid/content/Context;"],
            interfaces: vec![],
            callbacks: vec![
                Method::new(
                    input,
                    "onCreateInputConnection",
                    Proto(CONNECTION, &["Landroid/view/inputmethod/EditorInfo;"]),
                ),
                Method::new(input, "onKeyPreIme", Proto("Z", &["I", KEY])),
            ],
        },
        Class {
            owner: wrapper,
            parent: "Landroid/view/inputmethod/InputConnectionWrapper;",
            arguments: &[CONNECTION, "Z"],
            interfaces: vec![],
            callbacks: vec![
                connection("beginBatchEdit", &[]),
                connection("endBatchEdit", &[]),
                connection("setComposingText", &["Ljava/lang/CharSequence;", "I"]),
                connection("setComposingRegion", &["I", "I"]),
                connection("finishComposingText", &[]),
                connection("commitText", &["Ljava/lang/CharSequence;", "I"]),
                connection("setSelection", &["I", "I"]),
                connection("deleteSurroundingText", &["I", "I"]),
                connection("deleteSurroundingTextInCodePoints", &["I", "I"]),
                connection("sendKeyEvent", &[KEY]),
                connection("performEditorAction", &["I"]),
            ],
        },
    ]
}

pub(super) fn accessibility() -> [Class<'static>; 2] {
    let delegate = "Lio/github/mcbsmartboy/mcbtodo/bridge/GpuiAccessibility;";
    let provider = "Lio/github/mcbsmartboy/mcbtodo/bridge/GpuiProvider;";
    [
        Class {
            owner: delegate,
            parent: "Landroid/view/View$AccessibilityDelegate;",
            arguments: &[],
            interfaces: vec!["Landroid/view/View$OnHoverListener;"],
            callbacks: vec![
                Method::new(
                    delegate,
                    "getAccessibilityNodeProvider",
                    Proto(PROVIDER, &[VIEW]),
                ),
                Method::new(
                    delegate,
                    "onHover",
                    Proto("Z", &[VIEW, "Landroid/view/MotionEvent;"]),
                ),
            ],
        },
        Class {
            owner: provider,
            parent: PROVIDER,
            arguments: &[],
            interfaces: vec![],
            callbacks: vec![
                Method::new(provider, "createAccessibilityNodeInfo", Proto(NODE, &["I"])),
                Method::new(provider, "findFocus", Proto(NODE, &["I"])),
                Method::new(
                    provider,
                    "performAction",
                    Proto("Z", &["I", "I", "Landroid/os/Bundle;"]),
                ),
            ],
        },
    ]
}
