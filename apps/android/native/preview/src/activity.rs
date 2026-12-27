//! System widgets on the main thread, with all workspace and provider IO on
//! one worker. The Activity is retained only while attached. The worker owns
//! the application context and the explicit URI, never an old Activity.
use crate::{
    flow::{Flow, MAX_SAVED, REQUEST},
    transfer,
};
use anyhow::{Context, Result, ensure};
use jni::{
    JNIEnv, NativeMethod,
    objects::{GlobalRef, JObject, JString, JValue},
};
use ndk_sys::ANativeActivity as Activity;
use std::{
    ffi::c_void,
    ptr,
    sync::{Mutex, MutexGuard},
};

struct Screen {
    owner: Option<GlobalRef>,
    state: Flow,
}
static SCREEN: Mutex<Screen> = Mutex::new(Screen {
    owner: None,
    state: Flow::Idle,
});
fn screen() -> MutexGuard<'static, Screen> {
    SCREEN.lock().unwrap_or_else(|e| e.into_inner())
}
fn current(env: &JNIEnv, activity: &JObject) -> Result<bool> {
    let owner = screen().owner.clone();
    Ok(owner.is_some_and(|o| env.is_same_object(o.as_obj(), activity).unwrap_or(false)))
}
fn resource(env: &mut JNIEnv, a: &JObject, ty: &str, name: &str) -> Result<i32> {
    let resources = env
        .call_method(a, "getResources", "()Landroid/content/res/Resources;", &[])?
        .l()?;
    let pkg = env
        .call_method(a, "getPackageName", "()Ljava/lang/String;", &[])?
        .l()?;
    let name = env.new_string(name)?;
    let ty = env.new_string(ty)?;
    let id = env
        .call_method(
            resources,
            "getIdentifier",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
            &[
                JValue::Object(&name),
                JValue::Object(&ty),
                JValue::Object(&pkg),
            ],
        )?
        .i()?;
    ensure!(id != 0, "missing resource");
    Ok(id)
}
fn view<'a>(env: &mut JNIEnv<'a>, a: &JObject, name: &str) -> Result<JObject<'a>> {
    let id = resource(env, a, "id", name)?;
    let v = env
        .call_method(
            a,
            "findViewById",
            "(I)Landroid/view/View;",
            &[JValue::Int(id)],
        )?
        .l()?;
    ensure!(!v.is_null(), "missing control");
    Ok(v)
}
fn text(env: &mut JNIEnv, a: &JObject, control: &JObject, name: &str) -> Result<()> {
    let id = resource(env, a, "string", name)?;
    env.call_method(control, "setText", "(I)V", &[JValue::Int(id)])?;
    Ok(())
}
fn render(env: &mut JNIEnv, a: &JObject) -> Result<()> {
    if !current(env, a)? {
        return Ok(());
    }
    let state = screen().state.clone();
    let action = view(env, a, "handoff_export")?;
    let status = view(env, a, "handoff_status")?;
    let active = !matches!(state, Flow::Picking | Flow::Writing);
    env.call_method(
        &action,
        "setEnabled",
        "(Z)V",
        &[JValue::Bool(active.into())],
    )?;
    let (caption, message) = match state {
        Flow::Idle | Flow::Picking => ("handoff_choice", None),
        Flow::Writing => ("handoff_writing", None),
        Flow::Unavailable => ("handoff_retry", Some("provider_missing")),
        Flow::Failed => ("handoff_retry", Some("handoff_failed")),
        Flow::FailedCleanup => ("handoff_retry", Some("handoff_failed_cleanup")),
        Flow::Cancelled => ("handoff_retry", Some("handoff_cancelled")),
        Flow::Done(_) => ("handoff_again", None),
    };
    text(env, a, &action, caption)?;
    if state == Flow::Writing {
        schedule_update(env, a, &action)?;
    }
    let visible = message.is_some() || matches!(state, Flow::Done(_));
    if let Some(name) = message {
        text(env, a, &status, name)?;
    }
    if let Flow::Done(transfer::Verified {
        count,
        digest,
        cleanup_failed,
    }) = state
    {
        let name = if cleanup_failed {
            "handoff_done_cleanup"
        } else {
            "handoff_done"
        };
        let id = resource(env, a, "string", name)?;
        let fmt = env
            .call_method(a, "getString", "(I)Ljava/lang/String;", &[JValue::Int(id)])?
            .l()?;
        let fmt: String = env.get_string(&JString::from(fmt))?.into();
        let value = env.new_string(
            fmt.replace("%1$d", &count.to_string())
                .replace("%2$s", &digest),
        )?;
        env.call_method(
            &status,
            "setText",
            "(Ljava/lang/CharSequence;)V",
            &[JValue::Object(&value)],
        )?;
    }
    env.call_method(
        &status,
        "setVisibility",
        "(I)V",
        &[JValue::Int(if visible { 0 } else { 8 })],
    )?;
    Ok(())
}

fn attach(env: &mut JNIEnv, a: &JObject) -> Result<()> {
    // NativeActivity otherwise routes both drawing and input directly to NDK.
    // Give ownership back to the framework before attaching ordinary Views.
    let w = env
        .call_method(a, "getWindow", "()Landroid/view/Window;", &[])?
        .l()?;
    env.call_method(
        &w,
        "takeSurface",
        "(Landroid/view/SurfaceHolder$Callback2;)V",
        &[JValue::Object(&JObject::null())],
    )?;
    env.call_method(
        &w,
        "takeInputQueue",
        "(Landroid/view/InputQueue$Callback;)V",
        &[JValue::Object(&JObject::null())],
    )?;
    let id = resource(env, a, "layout", "handoff")?;
    env.call_method(a, "setContentView", "(I)V", &[JValue::Int(id)])?;
    let action = view(env, a, "handoff_export")?;
    env.call_method(
        &action,
        "setOnClickListener",
        "(Landroid/view/View$OnClickListener;)V",
        &[JValue::Object(a)],
    )?;
    render(env, a)
}

fn choose(env: &mut JNIEnv, a: &JObject) -> Result<()> {
    let action = env.new_string("android.intent.action.CREATE_DOCUMENT")?;
    let i = env.new_object(
        "android/content/Intent",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&action)],
    )?;
    for (method, s) in [
        ("addCategory", "android.intent.category.OPENABLE"),
        ("setType", "application/x-tar"),
    ] {
        let value = env.new_string(s)?;
        env.call_method(
            &i,
            method,
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&value)],
        )?;
    }
    let title = env.new_string("android.intent.extra.TITLE")?;
    let name = env.new_string("mcbtodo-preview.tar")?;
    env.call_method(
        &i,
        "putExtra",
        "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
        &[JValue::Object(&title), JValue::Object(&name)],
    )?;
    env.call_method(
        a,
        "startActivityForResult",
        "(Landroid/content/Intent;I)V",
        &[JValue::Object(&i), JValue::Int(REQUEST)],
    )?;
    Ok(())
}

fn selected<'a>(env: &mut JNIEnv<'a>, intent: &JObject) -> Result<JObject<'a>> {
    ensure!(!intent.is_null(), "missing document");
    let uri = env
        .call_method(intent, "getData", "()Landroid/net/Uri;", &[])?
        .l()?;
    ensure!(!uri.is_null(), "empty document");
    let scheme = env
        .call_method(&uri, "getScheme", "()Ljava/lang/String;", &[])?
        .l()?;
    ensure!(!scheme.is_null(), "missing scheme");
    let scheme: String = env.get_string(&JString::from(scheme))?.into();
    let flags = env.call_method(intent, "getFlags", "()I", &[])?.i()?;
    ensure!(
        scheme == "content" && flags & 3 == 3,
        "read and write grants required"
    );
    Ok(uri)
}

fn write(env: &mut JNIEnv, a: &JObject, uri: JObject) -> Result<()> {
    let context = env
        .call_method(
            a,
            "getApplicationContext",
            "()Landroid/content/Context;",
            &[],
        )?
        .l()?;
    let app = env.new_global_ref(context)?;
    let target = env.new_global_ref(uri)?;
    let vm = env.get_java_vm()?;
    std::thread::Builder::new()
        .name("preview-export".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            // A failed VM attachment also needs to wake the retry UI. The
            // foreground View schedules its own update while a write is active.
            let summary = vm
                .attach_current_thread()
                .map_err(anyhow::Error::from)
                .and_then(|mut worker| {
                    let result = transfer::export(&mut worker, app.as_obj(), target.as_obj());
                    drop((app, target));
                    result
                });
            screen().state = Flow::complete(summary);
        })?;
    Ok(())
}

fn failed(env: &mut JNIEnv, a: &JObject, state: Flow) {
    let _ = env.exception_clear();
    screen().state = state;
    if render(env, a).is_err() {
        let _ = env.exception_clear();
    }
}

extern "system" fn click(mut env: JNIEnv, a: JObject, _view: JObject) {
    if current(&env, &a).unwrap_or(false)
        && screen().state.begin()
        && render(&mut env, &a)
            .and_then(|_| choose(&mut env, &a))
            .is_err()
    {
        failed(&mut env, &a, Flow::Unavailable);
    }
}

fn schedule_update(env: &mut JNIEnv, a: &JObject, view: &JObject) -> Result<()> {
    ensure!(
        env.call_method(
            view,
            "postDelayed",
            "(Ljava/lang/Runnable;J)Z",
            &[JValue::Object(a), JValue::Long(200)],
        )?
        .z()?,
        "UI thread unavailable"
    );
    Ok(())
}

fn update(env: &mut JNIEnv, a: &JObject) -> Result<()> {
    if !current(env, a)? {
        return Ok(());
    }
    // This reads only our in-memory worker state. No URI is saved or reopened.
    if screen().state == Flow::Writing {
        let button = view(env, a, "handoff_export")?;
        schedule_update(env, a, &button)
    } else {
        render(env, a)
    }
}

extern "system" fn refresh(mut env: JNIEnv, a: JObject) {
    if update(&mut env, &a).is_err() {
        let _ = env.exception_clear();
    }
}

extern "system" fn result(mut env: JNIEnv, a: JObject, request: i32, code: i32, intent: JObject) {
    if request != REQUEST || !current(&env, &a).unwrap_or(false) || screen().state != Flow::Picking
    {
        return;
    }
    let uri = if code == -1 {
        selected(&mut env, &intent).ok()
    } else {
        None
    };
    let _ = env.exception_clear();
    let should_write = screen().state.result(request, code, uri.is_some());
    if render(&mut env, &a).is_err() {
        failed(&mut env, &a, Flow::Failed);
        return;
    }
    if should_write
        && uri
            .context("missing URI")
            .and_then(|target| write(&mut env, &a, target))
            .is_err()
    {
        failed(&mut env, &a, Flow::Failed);
    }
}

fn register(env: &mut JNIEnv, a: &JObject) -> Result<()> {
    let class = env.get_object_class(a)?;
    let methods = [
        (
            "onActivityResult",
            "(IILandroid/content/Intent;)V",
            result as *const (),
        ),
        ("onClick", "(Landroid/view/View;)V", click as *const ()),
        ("run", "()V", refresh as *const ()),
    ]
    .map(|(name, sig, entry)| NativeMethod {
        name: name.into(),
        sig: sig.into(),
        fn_ptr: entry.cast_mut().cast(),
    });
    // NativeActivity dlopen does not install Java_* symbols into ART's class loader.
    env.register_native_methods(class, &methods)?;
    Ok(())
}

unsafe extern "C" fn save(_a: *mut Activity, len: *mut usize) -> *mut c_void {
    let Ok(bytes) = serde_json::to_vec(&screen().state) else {
        return ptr::null_mut();
    };
    if bytes.len() > MAX_SAVED {
        return ptr::null_mut();
    }
    // Android takes ownership and releases the saved buffer with free().
    let out = unsafe { libc::malloc(bytes.len()) };
    if !out.is_null() {
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), bytes.len());
            *len = bytes.len();
        }
    }
    out
}

unsafe extern "C" fn destroy(a: *mut Activity) {
    // Only one window owns the export operation. Keep its state across rotation.
    if let Ok(env) = unsafe { JNIEnv::from_raw((*a).env) } {
        let owner = unsafe { JObject::from_raw((*a).clazz) };
        if current(&env, &owner).unwrap_or(false) {
            screen().owner = None;
        }
    }
}

/// # Safety
/// Called only by Android with a live activity and an optional saved byte buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ANativeActivity_onCreate(a: *mut Activity, raw: *mut c_void, len: usize) {
    let Ok(mut env) = (unsafe { JNIEnv::from_raw((*a).env) }) else {
        return;
    };
    let owner = unsafe { JObject::from_raw((*a).clazz) };
    let saved = if raw.is_null() || len == 0 {
        Flow::Idle
    } else if len > MAX_SAVED {
        Flow::Failed
    } else {
        Flow::restore(unsafe { std::slice::from_raw_parts(raw.cast(), len) })
    };
    let setup = env.with_local_frame(64, |env| -> Result<()> {
        register(env, &owner)?;
        let reference = env.new_global_ref(&owner)?;
        {
            let mut active = screen();
            ensure!(active.owner.is_none(), "already running");
            active.owner = Some(reference);
            active.state.reattach(saved);
        }
        unsafe {
            let callbacks = &mut *(*a).callbacks;
            callbacks.onSaveInstanceState = Some(save);
            callbacks.onDestroy = Some(destroy);
        }
        attach(env, &owner)
    });
    if setup.is_err() {
        let _ = env.exception_clear();
        unsafe {
            ndk_sys::ANativeActivity_finish(a);
        }
    }
}
