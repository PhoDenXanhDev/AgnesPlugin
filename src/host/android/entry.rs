use std::ffi::c_void;

use jni::sys::{jint, JavaVM, JNI_VERSION_1_6};

use crate::telemetry::debug_log;

type JniOnLoadFn = unsafe extern "system" fn(vm: *mut JavaVM, reserved: *mut c_void) -> jint;

#[no_mangle]
pub unsafe extern "system" fn JNI_OnLoad(vm: *mut JavaVM, reserved: *mut c_void) -> jint {
    super::init_files();
    debug_log(&format!(
        "=== AgnesPlugin {} ({}) JNI_OnLoad ===",
        env!("CARGO_PKG_VERSION"),
        crate::BUILD_KIND
    ));
    let original = original_on_load();
    if original.is_none() {
        debug_log("libmain_orig.so or its JNI_OnLoad is missing: the game cannot start");
    }

    match jni::JavaVM::from_raw(vm).and_then(|vm| vm.get_env().map(|env| env.get_raw())) {
        Ok(env) => {
            super::dlopen::init(env);
            super::touch::init(env);
        }
        Err(e) => debug_log(&format!("no JNI env in JNI_OnLoad ({e}): AgnesPlugin does not start")),
    }

    match original {
        Some(on_load) => on_load(vm, reserved),
        None => JNI_VERSION_1_6,
    }
}

unsafe fn original_on_load() -> Option<JniOnLoadFn> {
    let handle = super::dlopen(c"libmain_orig.so".as_ptr(), super::RTLD_LAZY);
    if handle.is_null() {
        return None;
    }
    let symbol = super::dlsym(handle, c"JNI_OnLoad".as_ptr());
    (!symbol.is_null()).then(|| std::mem::transmute::<*mut c_void, JniOnLoadFn>(symbol))
}
