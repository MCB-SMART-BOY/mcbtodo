//! Build the selected Android framework subclasses. Only the listed platform entry points
//! can be declared. The parent initializes NativeActivity and loads the .so.
//! Activity results are synchronous JNI calls, including null cancellation data.
mod gpui;
mod writer;

use anyhow::{Result, ensure};
use writer::{Class, Method, Proto};

const VOID: &str = "V";
const VIEW: &str = "Landroid/view/View;";
const CLICK: &str = "Landroid/view/View$OnClickListener;";
const ACTIVITY: &str = "Landroid/app/NativeActivity;";
const RUN: &str = "Ljava/lang/Runnable;";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callback {
    ActivityResult,
    Click,
    Run,
    GpuiIme,
    GpuiAccessibility,
}

/// `class_name` must be a fully qualified, dot-separated application class.
/// Register the instance methods in ANativeActivity_onCreate before first use.
pub fn generate(class_name: &str, callbacks: &[Callback]) -> Result<Vec<u8>> {
    ensure!(
        matches!(
            class_name,
            "dev.gpui.mobile.GpuiActivity"
                | "io.github.mcbsmartboy.mcbtodo.MainActivity"
                | "io.github.mcbsmartboy.mcbtodo.probe.native13.CallbackActivity"
        ),
        "unknown Android host class"
    );
    ensure!(!callbacks.is_empty(), "no platform callback selected");
    let owner = format!("L{};", class_name.replace('.', "/"));
    let mut interfaces = Vec::new();
    let mut methods = Vec::new();
    let mut classes = Vec::new();
    for (i, &callback) in callbacks.iter().enumerate() {
        ensure!(!callbacks[..i].contains(&callback), "duplicate callback");
        let method = match callback {
            Callback::GpuiIme | Callback::GpuiAccessibility => {
                ensure!(
                    class_name == "dev.gpui.mobile.GpuiActivity",
                    "GPUI callbacks require the GPUI host"
                );
                if callback == Callback::GpuiIme {
                    classes.extend(gpui::ime());
                } else {
                    classes.extend(gpui::accessibility());
                }
                continue;
            }
            Callback::ActivityResult => Method::new(
                &owner,
                "onActivityResult",
                Proto(VOID, &["I", "I", "Landroid/content/Intent;"]),
            ),
            Callback::Click => {
                interfaces.push(CLICK);
                Method::new(&owner, "onClick", Proto(VOID, &[VIEW]))
            }
            Callback::Run => {
                interfaces.push(RUN);
                Method::new(&owner, "run", Proto(VOID, &[]))
            }
        };
        methods.push(method);
    }
    ensure!(!methods.is_empty(), "missing Activity callback");
    classes.push(Class {
        owner: &owner,
        parent: ACTIVITY,
        arguments: &[],
        interfaces,
        callbacks: methods,
    });
    writer::emit(classes, None)
}

/// This test-only component is never part of a shipping application.
#[cfg(feature = "ime-fixture")]
pub fn generate_test_ime() -> Result<Vec<u8>> {
    let owner = "Lio/github/mcbsmartboy/mcbtodo/imefixture/TestIme;";
    writer::emit(
        vec![Class {
            owner,
            parent: "Landroid/inputmethodservice/InputMethodService;",
            arguments: &[],
            interfaces: vec![CLICK],
            callbacks: vec![
                Method::new(owner, "onEvaluateFullscreenMode", Proto("Z", &[])),
                Method::new(owner, "onEvaluateInputViewShown", Proto("Z", &[])),
                Method::new(owner, "onCreateInputView", Proto(VIEW, &[])),
                Method::new(owner, "onClick", Proto(VOID, &[VIEW])),
            ],
        }],
        Some("mcbtodo_ime_fixture"),
    )
}

#[cfg(test)]
mod tests;
