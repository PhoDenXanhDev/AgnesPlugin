use std::sync::{Mutex, OnceLock};

use jni::objects::{GlobalRef, JObject, JValue};
use jni::{JNIEnv, JavaVM};

use crate::telemetry::debug_log;

const SHOW_FORCED: i32 = 2;

static VM: OnceLock<JavaVM> = OnceLock::new();
static VIEW: Mutex<Option<GlobalRef>> = Mutex::new(None);

pub(super) fn set_view(env: &mut JNIEnv, view: &JObject) -> jni::errors::Result<()> {
    let mut current = VIEW.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = current.as_ref() {
        if env.is_same_object(known, view)? {
            return Ok(());
        }
    }
    if VM.get().is_none() {
        let _ = VM.set(env.get_java_vm()?);
    }
    *current = Some(env.new_global_ref(view)?);
    Ok(())
}

pub(super) fn set_visible(visible: bool) {
    let view = VIEW.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (Some(vm), Some(view)) = (VM.get(), view) else {
        debug_log("[overlay] keyboard: the game's view is unknown");
        return;
    };
    let _ = std::thread::Builder::new().name("agnes-keyboard".into()).spawn(move || {
        let Ok(mut env) = vm.attach_current_thread() else { return };
        if let Err(e) = request(&mut env, view.as_obj(), visible) {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            debug_log(&format!("[overlay] keyboard: {e}"));
        }
    });
}

fn request(env: &mut JNIEnv, view: &JObject, visible: bool) -> jni::errors::Result<()> {
    let context = env.call_method(view, "getContext", "()Landroid/content/Context;", &[])?.l()?;
    let name = env.new_string("input_method")?;
    let manager = env
        .call_method(&context, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[JValue::from(&name)])?
        .l()?;
    if !visible {
        let token = env.call_method(view, "getWindowToken", "()Landroid/os/IBinder;", &[])?.l()?;
        env.call_method(
            &manager,
            "hideSoftInputFromWindow",
            "(Landroid/os/IBinder;I)Z",
            &[JValue::from(&token), JValue::Int(0)],
        )?;
        return Ok(());
    }
    let root = env.call_method(view, "getRootView", "()Landroid/view/View;", &[])?.l()?;
    let focused = env.call_method(&root, "findFocus", "()Landroid/view/View;", &[])?.l()?;
    let target = if focused.is_null() { view } else { &focused };
    let shown = env
        .call_method(
            &manager,
            "showSoftInput",
            "(Landroid/view/View;I)Z",
            &[JValue::from(target), JValue::Int(SHOW_FORCED)],
        )?
        .z()?;
    if !shown {
        debug_log("[overlay] keyboard: not shown for the game's view, toggling it");
        env.call_method(&manager, "toggleSoftInput", "(II)V", &[JValue::Int(SHOW_FORCED), JValue::Int(0)])?;
    }
    Ok(())
}
