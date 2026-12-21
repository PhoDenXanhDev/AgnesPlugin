//! Stops the plugin's threads as soon as the game quits.

// SAFETY: IL2CPP waits for every attached foreground thread on quit; without this hook the plugin's
// dispatcher kept the game in "Not Responding".
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::telemetry::{debug_log, find_method_addr, Api};

static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
static ORIG_QUIT: AtomicUsize = AtomicUsize::new(0);

type QuitFn = unsafe extern "C" fn(*const c_void);

pub(crate) fn is_shutting_down() -> bool {
    SHUTTING_DOWN.load(Ordering::Acquire)
}

pub(crate) fn begin(reason: &str) {
    if SHUTTING_DOWN.swap(true, Ordering::AcqRel) {
        return;
    }
    debug_log(&format!("[shutdown] {reason}: stopping the plugin's threads"));
    super::main_thread::stop_dispatcher();
}

unsafe extern "C" fn quit_hook(method: *const c_void) {
    begin("Application.Internal_ApplicationQuit");
    let orig = ORIG_QUIT.load(Ordering::Acquire);
    if orig != 0 {
        std::mem::transmute::<usize, QuitFn>(orig)(method);
    }
}

pub(crate) unsafe fn install_quit_hook(api: &Api) {
    if ORIG_QUIT.load(Ordering::Acquire) != 0 {
        return;
    }
    let addr = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"]
        .iter()
        .find_map(|image| {
            find_method_addr(
                api,
                image,
                "UnityEngine",
                "Application",
                "Internal_ApplicationQuit",
                0,
            )
        });
    let Some(addr) = addr else {
        debug_log("[shutdown] Application.Internal_ApplicationQuit not found: quitting may be slow");
        return;
    };
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, quit_hook as *mut c_void);
    if ret.is_null() {
        debug_log("[shutdown] Application.Internal_ApplicationQuit hook FAILED (null)");
        return;
    }
    ORIG_QUIT.store(ret as usize, Ordering::Release);
    debug_log("[shutdown] Application.Internal_ApplicationQuit hooked");
}
