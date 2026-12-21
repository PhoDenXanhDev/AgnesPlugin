//! IL2CPP class and method lookup through the Hachimi API.

use std::ffi::{c_char, c_void, CString};

use crate::telemetry::Api;

type FnResolveSymbol = unsafe extern "C" fn(*const c_char) -> *mut c_void;

pub(crate) unsafe fn lookup(api: &Api, name: &str) -> *mut c_void {
    let Ok(name_c) = CString::new(name) else {
        return std::ptr::null_mut();
    };
    let mut pointer = (api.get_api)(name_c.as_ptr());
    if pointer.is_null() {
        let resolver_name = CString::new("il2cpp_resolve_symbol").expect("static name");
        let resolver = (api.get_api)(resolver_name.as_ptr());
        if !resolver.is_null() {
            let resolver: FnResolveSymbol = std::mem::transmute(resolver);
            pointer = resolver(name_c.as_ptr());
        }
    }
    pointer
}

pub(crate) unsafe fn require(api: &Api, name: &str) -> Result<usize, String> {
    let pointer = lookup(api, name);
    if pointer.is_null() {
        Err(format!("API {name} not found"))
    } else {
        Ok(pointer as usize)
    }
}

pub(crate) unsafe fn find_class(
    api: &Api,
    images: &[&str],
    ns: &str,
    name: &str,
) -> Result<usize, String> {
    let ns_c = CString::new(ns).map_err(|_| "invalid namespace".to_string())?;
    let name_c = CString::new(name).map_err(|_| "invalid class name".to_string())?;
    for image in images {
        let Ok(image_c) = CString::new(*image) else {
            continue;
        };
        let handle = (api.il2cpp_get_assembly_image)(image_c.as_ptr());
        if handle.is_null() {
            continue;
        }
        let class = (api.il2cpp_get_class)(handle, ns_c.as_ptr(), name_c.as_ptr());
        if !class.is_null() {
            return Ok(class as usize);
        }
    }
    Err(format!("class {ns}.{name} not found"))
}
