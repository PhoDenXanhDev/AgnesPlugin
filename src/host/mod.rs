use std::ffi::{c_char, c_void, CString};

use crate::telemetry::{debug_log, install_retry, log_msg, Api, API};

#[cfg(target_os = "android")]
mod android;
#[cfg(test)]
mod api_guard;
#[cfg(windows)]
mod hachimi;
#[cfg(any(target_os = "android", test))]
mod libs;
#[cfg(any(target_os = "android", test))]
pub(crate) mod proc_maps;

#[cfg(target_os = "android")]
pub(crate) use android::{logcat, plugin_dir, sqlite_symbol};

pub(crate) type GetApiFn = extern "C" fn(name: *const c_char) -> *mut c_void;

fn start(get_api: GetApiFn) {
    unsafe {
        let g = |name: &str| -> *mut c_void {
            let ptr = get_api(CString::new(name).unwrap().as_ptr());
            debug_log(&format!("get_api('{}') -> {:#x}", name, ptr as usize));
            ptr
        };

        let api = Api {
            get_api,
            hachimi_instance: std::mem::transmute(g("hachimi_instance")),
            hachimi_get_interceptor: std::mem::transmute(g("hachimi_get_interceptor")),
            interceptor_hook: std::mem::transmute(g("interceptor_hook")),
            il2cpp_get_assembly_image: std::mem::transmute(g("il2cpp_get_assembly_image")),
            il2cpp_get_class: std::mem::transmute(g("il2cpp_get_class")),
            il2cpp_get_method_addr: std::mem::transmute(g("il2cpp_get_method_addr")),
            log: std::mem::transmute(g("log")),
            il2cpp_object_new: std::mem::transmute(g("il2cpp_object_new")),
            il2cpp_runtime_object_init: std::mem::transmute(g("il2cpp_runtime_object_init")),
            il2cpp_string_new: std::mem::transmute(g("il2cpp_string_new")),
            hachimi_get_data_path: std::mem::transmute(g("hachimi_get_data_path")),
        };
        API = Some(api);
        log_msg(&api, "AgnesPlugin loaded, scheduling install");
        crate::screen::initialize(get_api);
        #[cfg(windows)]
        crate::overlay::register(get_api);
        crate::graphics::start();
    }

    let config = crate::config::init();
    debug_log(&format!("[build] AgnesPlugin {} ({})", env!("CARGO_PKG_VERSION"), crate::BUILD_KIND));
    #[cfg(feature = "debug-api")]
    {
        crate::telemetry::trace_init_mode(config.config.transport_trace);
        crate::debug_api::server::start_server();
    }

    #[cfg(not(feature = "debug-api"))]
    {
        let _ = &config;
        crate::telemetry::trace_init_mode(crate::config::TraceMode::Disable);
    }
    #[cfg(windows)]
    crate::link::start();

    std::thread::spawn(|| unsafe {
        install_retry();
    });
}
