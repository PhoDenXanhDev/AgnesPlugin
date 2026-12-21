//! `system_cleanup`: frees game memory on request.

use std::ffi::{c_char, c_void, CStr};
use std::time::Instant;

use serde_json::{json, Value};

use crate::telemetry::{il2cpp_lookup, Api, API};

type FnGetMethodFromName = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *mut c_void;
type FnRuntimeInvoke = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
    *mut *mut c_void,
) -> *mut c_void;

fn refusal() -> Option<&'static str> {
    if crate::link::mihono_running() {
        return Some("Mihono is running a workflow or career job; clean up when it is idle");
    }
    let state = crate::game_ui::controller_state(0);
    if state["ready"].as_bool() != Some(true) {
        return Some("the game screen has not been read yet; try again in a moment");
    }
    if state["busy"].as_bool() == Some(true) || state["game_locked"].as_bool() == Some(true) {
        return Some("the game is loading or the screen is locked; try again when it is idle");
    }
    if state["screen"]["scene"]["name"].as_str() == Some("Race") {
        return Some("a race is on screen; clean up after the race");
    }
    None
}

unsafe fn invoke_static(
    api: &Api,
    images: &[&CStr],
    ns: &CStr,
    class: &CStr,
    method: &CStr,
) -> Result<(), String> {
    let get_method = il2cpp_lookup(api, "il2cpp_class_get_method_from_name");
    let invoke = il2cpp_lookup(api, "il2cpp_runtime_invoke");
    if get_method.is_null() || invoke.is_null() {
        return Err("IL2CPP method lookup is unavailable".into());
    }
    let get_method = std::mem::transmute::<*mut c_void, FnGetMethodFromName>(get_method);
    let invoke = std::mem::transmute::<*mut c_void, FnRuntimeInvoke>(invoke);
    let name = format!("{}.{}", class.to_string_lossy(), method.to_string_lossy());
    for image in images {
        let img = (api.il2cpp_get_assembly_image)(image.as_ptr());
        if img.is_null() {
            continue;
        }
        let klass = (api.il2cpp_get_class)(img, ns.as_ptr(), class.as_ptr());
        if klass.is_null() {
            continue;
        }
        let m = get_method(klass as *mut c_void, method.as_ptr(), 0);
        if m.is_null() {
            return Err(format!("{name} not found"));
        }
        let mut exc: *mut c_void = std::ptr::null_mut();
        invoke(m, std::ptr::null_mut(), std::ptr::null_mut(), &mut exc);
        return if exc.is_null() {
            Ok(())
        } else {
            Err(format!("{name} threw an exception"))
        };
    }
    Err(format!("class of {name} not found"))
}

pub(crate) fn cleanup() -> Result<Value, String> {
    if let Some(why) = refusal() {
        return Err(why.into());
    }
    let api = unsafe { API }.ok_or("plugin is not ready")?;
    let before = super::gc_heap();
    let ws_before = super::process_memory().map(|m| m.working_set);
    let (unload_ms, gc_ms) = crate::runtime::run_on_main(
        move || unsafe {
            let t = Instant::now();
            invoke_static(
                &api,
                &[c"UnityEngine.CoreModule", c"UnityEngine.CoreModule.dll"],
                c"UnityEngine",
                c"Resources",
                c"UnloadUnusedAssets",
            )?;
            let unload_ms = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            invoke_static(
                &api,
                &[c"mscorlib", c"mscorlib.dll"],
                c"System",
                c"GC",
                c"Collect",
            )?;
            Ok::<_, String>((unload_ms, t.elapsed().as_secs_f64() * 1000.0))
        },
        10_000,
    )??;
    let after = super::gc_heap();
    let round = |ms: f64| (ms * 10.0).round() / 10.0;
    crate::telemetry::debug_log(&format!(
        "[system] cleanup: UnloadUnusedAssets {unload_ms:.1} ms, GC.Collect {gc_ms:.1} ms"
    ));
    Ok(json!({
        "gc_used_before": before.map(|(_, used)| used),
        "gc_used_after": after.map(|(_, used)| used),
        "gc_freed": before.zip(after).map(|((_, b), (_, a))| (b - a).max(0)),
        "working_set_before": ws_before,
        "main_thread_ms": { "unload_unused_assets": round(unload_ms), "gc_collect": round(gc_ms) },
        "note": "Unused assets keep unloading over the next frames; check memory again in a few seconds.",
    }))
}
