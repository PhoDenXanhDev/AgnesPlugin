use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::interceptor::INTERCEPTOR;
use crate::telemetry::debug_log;

type OpenV2Fn = unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type KeyFn = unsafe extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int;

static RAW_KEY: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static LIBRARY: AtomicUsize = AtomicUsize::new(0);

static AUTO_UNLOCK_NEXT_DB: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn sqlite3_open_v2_hook(
    filename: *const c_char,
    pp_db: *mut *mut c_void,
    flags: c_int,
    z_vfs: *const c_char,
) -> c_int {
    let orig = INTERCEPTOR.original(sqlite3_open_v2_hook as usize);
    let orig: OpenV2Fn = std::mem::transmute(orig);
    let result = orig(filename, pp_db, flags, z_vfs);
    if result == 0 && !pp_db.is_null() && AUTO_UNLOCK_NEXT_DB.swap(false, Ordering::Relaxed) {
        let key_fn = INTERCEPTOR.original(sqlite3_key_hook as usize);
        let raw_key = RAW_KEY.lock().unwrap_or_else(|e| e.into_inner());
        if !raw_key.is_empty() && key_fn != 0 {
            let key_fn: KeyFn = std::mem::transmute(key_fn);
            key_fn(*pp_db, raw_key.as_ptr().cast(), raw_key.len() as c_int);
        }
    }
    result
}

unsafe extern "C" fn sqlite3_key_hook(db: *mut c_void, p_key: *const c_void, n_key: c_int) -> c_int {
    if !p_key.is_null() && n_key > 0 {
        let mut raw_key = RAW_KEY.lock().unwrap_or_else(|e| e.into_inner());
        if raw_key.is_empty() {
            raw_key.extend_from_slice(std::slice::from_raw_parts(p_key.cast::<u8>(), n_key as usize));
        }
    }
    let orig: KeyFn = std::mem::transmute(INTERCEPTOR.original(sqlite3_key_hook as usize));
    orig(db, p_key, n_key)
}

pub(crate) fn symbol(name: &std::ffi::CStr) -> usize {
    let hook = match name.to_bytes() {
        b"sqlite3_open_v2" => sqlite3_open_v2_hook as usize,
        b"sqlite3_key" => sqlite3_key_hook as usize,
        _ => 0,
    };
    if hook != 0 && INTERCEPTOR.is_hooked(hook) {
        return INTERCEPTOR.original(hook);
    }
    let library = LIBRARY.load(Ordering::Acquire);
    if library == 0 {
        return 0;
    }
    unsafe { super::dlsym(library as *mut c_void, name.as_ptr()) as usize }
}

pub(super) unsafe fn hook(handle: *mut c_void) {
    LIBRARY.store(handle as usize, Ordering::Release);
    let key = super::dlsym(handle, c"sqlite3_key".as_ptr());
    let open = super::dlsym(handle, c"sqlite3_open_v2".as_ptr());
    for (name, addr, hook) in [
        ("sqlite3_key", key, sqlite3_key_hook as usize),
        ("sqlite3_open_v2", open, sqlite3_open_v2_hook as usize),
    ] {
        if INTERCEPTOR.is_hooked(hook) {
            continue;
        }
        if addr.is_null() {
            debug_log(&format!("libnative.so has no {name}"));
            continue;
        }
        match INTERCEPTOR.hook(addr as usize, hook) {
            Ok(_) => debug_log(&format!("hooked {name} of libnative.so")),
            Err(e) => debug_log(&format!("{name} of libnative.so: {e}")),
        }
    }
}
