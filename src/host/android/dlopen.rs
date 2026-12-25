use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};

use super::interceptor::{find_symbol, INTERCEPTOR};
use crate::host::libs::{classify, GameLib};
use crate::telemetry::debug_log;

const LINKER_MODULE: &str = "linker64";
const DO_DLOPEN_V24: &str = "__dl__Z9do_dlopenPKciPK17android_dlextinfoPv";
const DO_DLOPEN_V26: &str = "__dl__Z9do_dlopenPKciPK17android_dlextinfoPKv";

static STARTED: AtomicBool = AtomicBool::new(false);

type DlopenFn = unsafe extern "C" fn(*const c_char, c_int) -> *mut c_void;
type DoDlopenFn = unsafe extern "C" fn(*const c_char, c_int, *const c_void, *const c_void) -> *mut c_void;

unsafe extern "C" fn dlopen_hook(filename: *const c_char, flags: c_int) -> *mut c_void {
    let orig: DlopenFn = std::mem::transmute(INTERCEPTOR.original(dlopen_hook as usize));
    let handle = orig(filename, flags);
    if on_dlopen(filename, handle) {
        INTERCEPTOR.unhook(dlopen_hook as usize);
    }
    handle
}

unsafe extern "C" fn do_dlopen_hook(
    filename: *const c_char,
    flags: c_int,
    extinfo: *const c_void,
    caller_addr: *const c_void,
) -> *mut c_void {
    let orig: DoDlopenFn = std::mem::transmute(INTERCEPTOR.original(do_dlopen_hook as usize));
    let handle = orig(filename, flags, extinfo, caller_addr);
    if on_dlopen(filename, handle) {
        INTERCEPTOR.unhook(do_dlopen_hook as usize);
    }
    handle
}

unsafe fn on_dlopen(filename: *const c_char, handle: *mut c_void) -> bool {
    if filename.is_null() || handle.is_null() {
        return false;
    }
    let filename = CStr::from_ptr(filename).to_string_lossy();
    let lib = classify(&filename);
    if lib == Some(GameLib::Native) {
        super::sqlite::hook(handle);
    }
    if STARTED.load(Ordering::Acquire) {
        return false;
    }
    match lib {
        Some(GameLib::Il2Cpp) => {
            debug_log("libil2cpp.so loaded");
            super::il2cpp::set_handle(handle);
            false
        }
        Some(GameLib::CriWare) => {
            if STARTED.swap(true, Ordering::AcqRel) {
                return false;
            }
            debug_log("libcri_ware_unity.so loaded: IL2CPP is ready, starting AgnesPlugin");
            let spawned = std::thread::Builder::new()
                .name("agnes-start".into())
                .spawn(|| {
                    crate::touch_overlay::load_settings();
                    super::egl::init();
                    crate::touch_overlay::notify(&format!(
                        "AgnesPlugin loaded. {}",
                        crate::touch_overlay::how_to_open()
                    ));
                    crate::host::start(super::api::get_api)
                });
            if let Err(e) = spawned {
                debug_log(&format!("could not start AgnesPlugin: {e}"));
            }
            true
        }
        _ => false,
    }
}

unsafe fn device_api_level(env: *mut jni::sys::JNIEnv) -> Result<i32, String> {
    let mut env = jni::JNIEnv::from_raw(env).map_err(|e| e.to_string())?;
    let level = env
        .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")
        .and_then(|value| value.i());
    if level.is_err() {
        let _ = env.exception_clear();
    }
    level.map_err(|e| format!("Build.VERSION.SDK_INT: {e}"))
}

unsafe fn init_internal(env: *mut jni::sys::JNIEnv) -> Result<(), String> {
    let api_level = device_api_level(env)?;
    debug_log(&format!("Android API level {api_level}"));

    let waydroid = std::fs::metadata("/vendor/waydroid.prop").is_ok_and(|m| m.is_file());
    let (orig, hook, name) = if !waydroid && api_level >= 26 {
        (find_symbol(LINKER_MODULE, DO_DLOPEN_V26)?, do_dlopen_hook as usize, DO_DLOPEN_V26)
    } else if !waydroid && api_level >= 24 {
        (find_symbol(LINKER_MODULE, DO_DLOPEN_V24)?, do_dlopen_hook as usize, DO_DLOPEN_V24)
    } else {
        (super::dlopen as usize, dlopen_hook as usize, "dlopen")
    };
    debug_log(&format!("hooking {name} at {orig:#x}"));
    INTERCEPTOR.hook(orig, hook)?;
    Ok(())
}

pub(super) fn init(env: *mut jni::sys::JNIEnv) {
    if let Err(e) = unsafe { init_internal(env) } {
        debug_log(&format!("loader hook failed ({e}): AgnesPlugin does not start"));
    }
}
