//! System widgets on the main thread, with all workspace and provider IO on
//! one worker. The Activity is retained only while attached. The worker owns
//! the application context and the explicit URI, never an old Activity.
use crate::{
    flow::{Flow, MAX_SAVED, REQUEST},
    transfer,
};
use anyhow::{Context, Result, ensure};
use jni::{
    Env, EnvUnowned, NativeMethod, Outcome, jni_sig as sig, jni_str as js,
    objects::{JObject, JString, JValue},
    refs::Global,
};
use ndk_sys::ANativeActivity as Activity;
use std::{
    ffi::c_void,
    ptr,
    sync::{Mutex, MutexGuard},
};

struct Screen {
    owner: Option<Global<JObject<'static>>>,
    state: Flow,
}
static SCREEN: Mutex<Screen> = Mutex::new(Screen {
    owner: None,
    state: Flow::Idle,
});
fn screen() -> MutexGuard<'static, Screen> {
    SCREEN.lock().unwrap_or_else(|e| e.into_inner())
}
fn current(env: &Env, activity: &JObject) -> Result<bool> {
    let active = screen();
    let Some(owner) = &active.owner else {
        return Ok(false);
    };
    Ok(env.is_same_object(owner.as_obj(), activity)?)
}
fn resource(env: &mut Env, a: &JObject, ty: &str, name: &str) -> Result<i32> {
    let resources = env
        .call_method(
            a,
            js!("getResources"),
            sig!("()Landroid/content/res/Resources;"),
            &[],
        )?
        .l()?;
    let pkg = env
        .call_method(a, js!("getPackageName"), sig!("()Ljava/lang/String;"), &[])?
        .l()?;
    let name = env.new_string(name)?;
    let ty = env.new_string(ty)?;
    let id = env
        .call_method(
            resources,
            js!("getIdentifier"),
            sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I"),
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
fn view<'a>(env: &mut Env<'a>, a: &JObject, name: &str) -> Result<JObject<'a>> {
    let id = resource(env, a, "id", name)?;
    let v = env
        .call_method(
            a,
            js!("findViewById"),
            sig!("(I)Landroid/view/View;"),
            &[JValue::Int(id)],
        )?
        .l()?;
    ensure!(!v.is_null(), "missing control");
    Ok(v)
}
fn text(env: &mut Env, a: &JObject, control: &JObject, name: &str) -> Result<()> {
    let id = resource(env, a, "string", name)?;
    env.call_method(control, js!("setText"), sig!("(I)V"), &[JValue::Int(id)])?;
    Ok(())
}
fn render(env: &mut Env, a: &JObject) -> Result<()> {
    if !current(env, a)? {
        return Ok(());
    }
    let state = screen().state.clone();
    let action = view(env, a, "handoff_export")?;
    let status = view(env, a, "handoff_status")?;
    let active = !matches!(state, Flow::Picking | Flow::Writing);
    env.call_method(
        &action,
        js!("setEnabled"),
        sig!("(Z)V"),
        &[JValue::Bool(active)],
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
            .call_method(
                a,
                js!("getString"),
                sig!("(I)Ljava/lang/String;"),
                &[JValue::Int(id)],
            )?
            .l()?;
        let fmt: String = env.cast_local::<JString>(fmt)?.try_to_string(env)?;
        let value = env.new_string(
            fmt.replace("%1$d", &count.to_string())
                .replace("%2$s", &digest),
        )?;
        env.call_method(
            &status,
            js!("setText"),
            sig!("(Ljava/lang/CharSequence;)V"),
            &[JValue::Object(&value)],
        )?;
    }
    env.call_method(
        &status,
        js!("setVisibility"),
        sig!("(I)V"),
        &[JValue::Int(if visible { 0 } else { 8 })],
    )?;
    Ok(())
}

fn attach(env: &mut Env, a: &JObject) -> Result<()> {
    // NativeActivity otherwise routes both drawing and input directly to NDK.
    // Give ownership back to the framework before attaching ordinary Views.
    let w = env
        .call_method(a, js!("getWindow"), sig!("()Landroid/view/Window;"), &[])?
        .l()?;
    env.call_method(
        &w,
        js!("takeSurface"),
        sig!("(Landroid/view/SurfaceHolder$Callback2;)V"),
        &[JValue::Object(&JObject::null())],
    )?;
    env.call_method(
        &w,
        js!("takeInputQueue"),
        sig!("(Landroid/view/InputQueue$Callback;)V"),
        &[JValue::Object(&JObject::null())],
    )?;
    let id = resource(env, a, "layout", "handoff")?;
    env.call_method(a, js!("setContentView"), sig!("(I)V"), &[JValue::Int(id)])?;
    let action = view(env, a, "handoff_export")?;
    env.call_method(
        &action,
        js!("setOnClickListener"),
        sig!("(Landroid/view/View$OnClickListener;)V"),
        &[JValue::Object(a)],
    )?;
    render(env, a)
}

fn choose(env: &mut Env, a: &JObject) -> Result<()> {
    let action = env.new_string("android.intent.action.CREATE_DOCUMENT")?;
    let i = env.new_object(
        js!("android/content/Intent"),
        sig!("(Ljava/lang/String;)V"),
        &[JValue::Object(&action)],
    )?;
    for (method, s) in [
        (js!("addCategory"), "android.intent.category.OPENABLE"),
        (js!("setType"), "application/x-tar"),
    ] {
        let value = env.new_string(s)?;
        env.call_method(
            &i,
            method,
            sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&value)],
        )?;
    }
    let title = env.new_string("android.intent.extra.TITLE")?;
    let name = env.new_string("mcbtodo-preview.tar")?;
    env.call_method(
        &i,
        js!("putExtra"),
        sig!("(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;"),
        &[JValue::Object(&title), JValue::Object(&name)],
    )?;
    env.call_method(
        a,
        js!("startActivityForResult"),
        sig!("(Landroid/content/Intent;I)V"),
        &[JValue::Object(&i), JValue::Int(REQUEST)],
    )?;
    Ok(())
}

fn selected<'a>(env: &mut Env<'a>, intent: &JObject) -> Result<JObject<'a>> {
    ensure!(!intent.is_null(), "missing document");
    let uri = env
        .call_method(intent, js!("getData"), sig!("()Landroid/net/Uri;"), &[])?
        .l()?;
    ensure!(!uri.is_null(), "empty document");
    let scheme = env
        .call_method(&uri, js!("getScheme"), sig!("()Ljava/lang/String;"), &[])?
        .l()?;
    ensure!(!scheme.is_null(), "missing scheme");
    let scheme: String = env.cast_local::<JString>(scheme)?.try_to_string(env)?;
    let flags = env
        .call_method(intent, js!("getFlags"), sig!("()I"), &[])?
        .i()?;
    ensure!(
        scheme == "content" && flags & 3 == 3,
        "read and write grants required"
    );
    Ok(uri)
}

fn write(env: &mut Env, a: &JObject, uri: JObject) -> Result<()> {
    let context = env
        .call_method(
            a,
            js!("getApplicationContext"),
            sig!("()Landroid/content/Context;"),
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
            let summary = vm.attach_current_thread_for_scope(move |worker| {
                transfer::export(worker, app.as_obj(), target.as_obj())
            });
            screen().state = Flow::complete(summary);
        })?;
    Ok(())
}

fn failed(env: &mut Env, a: &JObject, state: Flow) {
    env.exception_clear();
    screen().state = state;
    if render(env, a).is_err() {
        env.exception_clear();
    }
}

fn callback(mut raw: EnvUnowned, run: impl FnOnce(&mut Env)) {
    // Discard callback failures locally. A provider error can contain a document URI.
    let _ = raw
        .with_env(|env| -> jni::errors::Result<()> {
            run(env);
            Ok(())
        })
        .into_outcome();
}

extern "system" fn click(raw: EnvUnowned, a: JObject, _view: JObject) {
    callback(raw, |env| {
        if current(env, &a).unwrap_or(false)
            && screen().state.begin()
            && render(env, &a).and_then(|_| choose(env, &a)).is_err()
        {
            failed(env, &a, Flow::Unavailable);
        }
    });
}

fn schedule_update(env: &mut Env, a: &JObject, view: &JObject) -> Result<()> {
    ensure!(
        env.call_method(
            view,
            js!("postDelayed"),
            sig!("(Ljava/lang/Runnable;J)Z"),
            &[JValue::Object(a), JValue::Long(200)],
        )?
        .z()?,
        "UI thread unavailable"
    );
    Ok(())
}

fn update(env: &mut Env, a: &JObject) -> Result<()> {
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

extern "system" fn refresh(raw: EnvUnowned, a: JObject) {
    callback(raw, |env| {
        if update(env, &a).is_err() {
            env.exception_clear();
        }
    });
}

extern "system" fn result(raw: EnvUnowned, a: JObject, request: i32, code: i32, intent: JObject) {
    callback(raw, |env| {
        if request != REQUEST
            || !current(env, &a).unwrap_or(false)
            || screen().state != Flow::Picking
        {
            return;
        }
        let uri = if code == -1 {
            selected(env, &intent).ok()
        } else {
            None
        };
        env.exception_clear();
        let should_write = screen().state.result(request, code, uri.is_some());
        if render(env, &a).is_err() {
            failed(env, &a, Flow::Failed);
            return;
        }
        if should_write
            && uri
                .context("missing URI")
                .and_then(|target| write(env, &a, target))
                .is_err()
        {
            failed(env, &a, Flow::Failed);
        }
    });
}

fn register(env: &mut Env, a: &JObject) -> Result<()> {
    let class = env.get_object_class(a)?;
    // SAFETY: these are the instance methods and descriptors generated by
    // platform-dex. Each function receives the current JNI attachment and owner.
    unsafe {
        let methods = [
            NativeMethod::from_raw_parts(
                js!("onActivityResult"),
                js!("(IILandroid/content/Intent;)V"),
                result as *mut c_void,
            ),
            NativeMethod::from_raw_parts(
                js!("onClick"),
                js!("(Landroid/view/View;)V"),
                click as *mut c_void,
            ),
            NativeMethod::from_raw_parts(js!("run"), js!("()V"), refresh as *mut c_void),
        ];
        env.register_native_methods(class, &methods)?;
    }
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
    // SAFETY: Android keeps the main thread attachment and Activity alive
    // throughout this callback. The global reference belongs to Android.
    let mut raw = unsafe { EnvUnowned::from_raw((*a).env.cast()) };
    let _ = raw
        .with_env(|env| -> Result<()> {
            let owner = unsafe { env.as_cast_raw::<JObject>(&(*a).clazz)? };
            if current(env, &owner)? {
                screen().owner = None;
            }
            Ok(())
        })
        .into_outcome();
}

/// # Safety
/// Called only by Android with a live activity and an optional saved byte buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ANativeActivity_onCreate(a: *mut Activity, raw: *mut c_void, len: usize) {
    // SAFETY: Android provides this live attachment for the duration of onCreate.
    let mut caller = unsafe { EnvUnowned::from_raw((*a).env.cast()) };
    let saved = if raw.is_null() || len == 0 {
        Flow::Idle
    } else if len > MAX_SAVED {
        Flow::Failed
    } else {
        Flow::restore(unsafe { std::slice::from_raw_parts(raw.cast(), len) })
    };
    let setup = caller.with_env(|env| -> Result<()> {
        let result = env.with_local_frame(64, |env| -> Result<()> {
            // Borrow the NDK reference; only the extra Global below is ours to free.
            let owner = unsafe { env.as_cast_raw::<JObject>(&(*a).clazz)? };
            register(env, &owner)?;
            let reference = env.new_global_ref(&*owner)?;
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
        if result.is_err() {
            env.exception_clear();
        }
        result
    });
    if !matches!(setup.into_outcome(), Outcome::Ok(())) {
        unsafe {
            ndk_sys::ANativeActivity_finish(a);
        }
    }
}
