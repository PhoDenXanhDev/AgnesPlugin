use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::OnceLock;

use super::il2cpp::*;
use super::interceptor::INTERCEPTOR;

static HOST: u8 = 0;

unsafe extern "C" fn hachimi_instance() -> *const c_void {
    std::ptr::addr_of!(HOST).cast()
}

unsafe extern "C" fn hachimi_get_interceptor(_host: *const c_void) -> *const c_void {
    std::ptr::addr_of!(INTERCEPTOR).cast()
}

unsafe extern "C" fn interceptor_hook(
    _interceptor: *const c_void,
    orig_addr: *mut c_void,
    hook_addr: *mut c_void,
) -> *mut c_void {
    match INTERCEPTOR.hook(orig_addr as usize, hook_addr as usize) {
        Ok(trampoline) => trampoline as *mut c_void,
        Err(e) => {
            super::warn(&format!("interceptor_hook: {e}"));
            null_mut()
        }
    }
}

unsafe extern "C" fn log(level: i32, target: *const c_char, message: *const c_char) {
    let priority: c_int = match level {
        1 => super::LOG_ERROR,
        2 => super::LOG_WARN,
        4 => super::LOG_DEBUG,
        5 => super::LOG_VERBOSE,
        _ => super::LOG_INFO,
    };
    let text = |p: *const c_char| {
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    };
    super::write_logcat(priority, &format!("[{}] {}", text(target), text(message)));
}

unsafe extern "C" fn hachimi_get_data_path() -> *const c_char {
    static PATH: OnceLock<CString> = OnceLock::new();
    PATH.get_or_init(|| CString::new(super::game_files_dir().to_string_lossy().into_owned()).unwrap_or_default())
        .as_ptr()
}

pub(super) extern "C" fn get_api(name: *const c_char) -> *mut c_void {
    if name.is_null() {
        return null_mut();
    }
    let Ok(name) = unsafe { CStr::from_ptr(name) }.to_str() else {
        return null_mut();
    };
    let function = match name {
        "hachimi_instance" => hachimi_instance as usize,
        "hachimi_get_interceptor" => hachimi_get_interceptor as usize,
        "interceptor_hook" => interceptor_hook as usize,
        "il2cpp_resolve_symbol" => il2cpp_resolve_symbol as usize,
        "il2cpp_get_assembly_image" => il2cpp_get_assembly_image as usize,
        "il2cpp_get_class" => il2cpp_get_class as usize,
        "il2cpp_get_method" => il2cpp_get_method as usize,
        "il2cpp_get_method_addr" => il2cpp_get_method_addr as usize,
        "il2cpp_resolve_icall" => il2cpp_resolve_icall as usize,
        "il2cpp_class_get_methods" => il2cpp_class_get_methods as usize,
        "il2cpp_object_new" => il2cpp_object_new as usize,
        "il2cpp_get_main_thread" => il2cpp_get_main_thread as usize,
        "il2cpp_schedule_on_thread" => il2cpp_schedule_on_thread as usize,
        "il2cpp_create_array" => il2cpp_create_array as usize,
        "il2cpp_get_singleton_like_instance" => il2cpp_get_singleton_like_instance as usize,
        "log" => log as usize,
        "il2cpp_runtime_object_init" => il2cpp_runtime_object_init as usize,
        "il2cpp_string_new" => il2cpp_string_new as usize,
        "il2cpp_string_chars" => il2cpp_string_chars as usize,
        "il2cpp_string_length" => il2cpp_string_length as usize,
        "hachimi_get_data_path" => hachimi_get_data_path as usize,
        _ => 0,
    };
    function as *mut c_void
}
