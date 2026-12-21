//! Debug: feeds an existing image into the game's photo save flow.

use std::ffi::{c_void, CString};

use serde_json::{json, Value};

use crate::runtime::run_on_main;
use crate::telemetry::{debug_log, il2cpp_lookup, Api, API};

const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAIN_TIMEOUT_MS: u64 = 8000;
const GAME_IMAGES: [&str; 2] = ["umamusume.dll", "umamusume"];

const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];

const RAWIMAGE_TEXTURE_OFFSET: usize = 0xe0;

type ObjFn0 = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type StringLenFn = unsafe extern "C" fn(*mut c_void) -> i32;
type StringCharsFn = unsafe extern "C" fn(*mut c_void) -> *const u16;
type GcSetFieldFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_void);
type RuntimeInvokeFn = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
    *mut *mut c_void,
) -> *mut c_void;
type GetMethodFn =
    unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char, i32) -> *const c_void;

fn validate_image(image: &[u8]) -> Result<(), String> {
    if image.is_empty() {
        return Err("empty image".to_string());
    }
    if image.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "image too large (limit {} MB)",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    let is_png = image.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let is_jpg = image.starts_with(&[0xff, 0xd8, 0xff]);
    if !is_png && !is_jpg {
        return Err("unsupported format: only PNG or JPG".to_string());
    }
    Ok(())
}

pub(crate) fn photo_inject(image: &[u8], place: i32) -> Result<Value, String> {
    validate_image(image)?;
    let ext = if image.starts_with(&[0x89]) { "png" } else { "jpg" };
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let temp_path = std::env::temp_dir().join(format!(
        "agnes_photo_inject_{}_{}.{}",
        std::process::id(),
        millis,
        ext
    ));
    std::fs::write(&temp_path, image).map_err(|e| format!("could not write the temp file: {e}"))?;
    let image_len = image.len();
    let cleanup_path = temp_path.clone();
    let result = run_on_main(
        move || unsafe { inject_on_main(&temp_path, place, image_len) },
        MAIN_TIMEOUT_MS,
    )
    .and_then(|inner| inner);
    let _ = std::fs::remove_file(cleanup_path);
    result
}

unsafe fn inject_on_main(
    temp_path: &std::path::Path,
    place: i32,
    image_len: usize,
) -> Result<Value, String> {
    let api = unsafe { API }.ok_or("plugin not ready")?;
    let invoke: RuntimeInvokeFn = sym(&api, "il2cpp_runtime_invoke")?;
    let string_length: StringLenFn = sym(&api, "il2cpp_string_length")?;
    let string_chars: StringCharsFn = sym(&api, "il2cpp_string_chars")?;
    let class_get_type: ObjFn0 = sym(&api, "il2cpp_class_get_type")?;
    let type_get_object: ObjFn0 = sym(&api, "il2cpp_type_get_object")?;

    let bcss_class = find_class(&api, &GAME_IMAGES, "Gallop", "BuisinessCardScreenShot")?;
    let loader_class = find_class(&api, &GAME_IMAGES, "Gallop", "TextureSaveLoaderUtil")?;
    let ric_class = find_class(&api, &GAME_IMAGES, "Gallop", "RawImageCommon")?;
    let go_class = find_class(&api, &UNITY_IMAGES, "UnityEngine", "GameObject")?;
    let object_class = find_class(&api, &UNITY_IMAGES, "UnityEngine", "Object")?;

    let get_method: GetMethodFn = sym(&api, "il2cpp_get_method")?;
    let get_or_create = method_info(get_method, bcss_class, "GetOrCreateInstance", 0)?;
    let sync_load = method_info(get_method, loader_class, "SyncLoadImageFile", 2)?;
    let go_ctor = method_info(get_method, go_class, ".ctor", 1)?;
    let go_set_active = method_info(get_method, go_class, "SetActive", 1)?;
    let add_component = method_info(get_method, go_class, "AddComponent", 1)?;
    let save_shot = method_info(get_method, bcss_class, "SaveScreenShotToProperDir", 3)?;
    let destroy = method_info(get_method, object_class, "Destroy", 1).ok();

    let mut no_params: [*mut c_void; 0] = [];
    let bcss = call(
        invoke,
        get_or_create,
        std::ptr::null_mut(),
        &mut no_params,
        "GetOrCreateInstance",
    )?;
    if bcss.is_null() {
        return Err("could not get the BuisinessCardScreenShot instance".to_string());
    }

    let path_str = new_string(&api, &temp_path.to_string_lossy())?;
    let mut hash_slot: *mut c_void = std::ptr::null_mut();
    let mut load_params = [path_str, &mut hash_slot as *mut *mut c_void as *mut c_void];
    let tex = call(
        invoke,
        sync_load,
        std::ptr::null_mut(),
        &mut load_params,
        "SyncLoadImageFile",
    )?;
    if tex.is_null() {
        return Err("could not read the image (not a valid PNG/JPG?)".to_string());
    }

    let go = new_object(&api, go_class, "GameObject")?;
    let name_str = new_string(&api, "AgnesInjectPhoto")?;
    let mut ctor_params = [name_str];
    call(invoke, go_ctor, go, &mut ctor_params, "GameObject..ctor")?;

    let mut active = false;
    let mut active_params: [*mut c_void; 1] = [&mut active as *mut bool as *mut c_void];
    let _ = call(invoke, go_set_active, go, &mut active_params, "SetActive");

    let ric_type = type_get_object(class_get_type(ric_class as *mut c_void));
    if ric_type.is_null() {
        return Err("could not get typeof(RawImageCommon)".to_string());
    }
    let mut add_params = [ric_type];
    let ric = call(invoke, add_component, go, &mut add_params, "AddComponent")?;
    if ric.is_null() {
        return Err("could not attach RawImageCommon to the temp GameObject".to_string());
    }

    let set_field: GcSetFieldFn = sym(&api, "il2cpp_gc_wbarrier_set_field")?;
    set_field(ric, ric.add(RAWIMAGE_TEXTURE_OFFSET) as *mut *mut c_void, tex);

    let mut save_path_slot: *mut c_void = std::ptr::null_mut();
    let mut place_value: i32 = place;
    let mut save_params = [
        ric,
        &mut place_value as *mut i32 as *mut c_void,
        &mut save_path_slot as *mut *mut c_void as *mut c_void,
    ];
    let ret = call(
        invoke,
        save_shot,
        bcss as *mut c_void,
        &mut save_params,
        "SaveScreenShotToProperDir",
    )?;
    if save_path_slot.is_null() {
        return Err(format!(
            "SaveScreenShotToProperDir returned no savePath (result {ret:p})"
        ));
    }
    let save_path = read_string(string_length, string_chars, save_path_slot)
        .ok_or_else(|| "could not read the saved savePath".to_string())?;

    if let Some(destroy) = destroy {
        let mut destroy_params = [go];
        let _ = call(invoke, destroy, std::ptr::null_mut(), &mut destroy_params, "Destroy");
    }

    debug_log(&format!("[photo] injected the image into {save_path}"));
    Ok(json!({
        "ok": true,
        "save_path": save_path,
        "bytes": image_len,
        "place": place,
    }))
}

unsafe fn sym<T: Copy>(api: &Api, name: &str) -> Result<T, String> {
    let p = il2cpp_lookup(api, name);
    if p.is_null() {
        return Err(format!("missing {name}"));
    }
    Ok(std::mem::transmute_copy(&p))
}

unsafe fn find_class(api: &Api, images: &[&str], ns: &str, name: &str) -> Result<usize, String> {
    let ns_c = CString::new(ns).map_err(|e| e.to_string())?;
    let name_c = CString::new(name).map_err(|e| e.to_string())?;
    for image in images {
        let image_c = CString::new(*image).map_err(|e| e.to_string())?;
        let image_handle = (api.il2cpp_get_assembly_image)(image_c.as_ptr());
        if image_handle.is_null() {
            continue;
        }
        let class =
            (api.il2cpp_get_class)(image_handle as *const c_void, ns_c.as_ptr(), name_c.as_ptr());
        if !class.is_null() {
            return Ok(class as usize);
        }
    }
    Err(format!("{ns}.{name} not found"))
}

// SAFETY: `il2cpp_runtime_invoke` needs a MethodInfo, not a code address; passing code makes it
// read machine code as metadata and crash.
unsafe fn method_info(
    get_method: GetMethodFn,
    class: usize,
    name: &str,
    argc: i32,
) -> Result<usize, String> {
    let name_c = CString::new(name).map_err(|e| e.to_string())?;
    let m = get_method(class as *mut c_void, name_c.as_ptr(), argc);
    if m.is_null() {
        return Err(format!("method {name} not found"));
    }
    Ok(m as usize)
}

unsafe fn new_string(api: &Api, value: &str) -> Result<*mut c_void, String> {
    let value_c = CString::new(value).map_err(|e| e.to_string())?;
    let s = (api.il2cpp_string_new)(value_c.as_ptr());
    if s.is_null() {
        return Err("could not create an IL2CPP string".to_string());
    }
    Ok(s)
}

unsafe fn new_object(api: &Api, class: usize, what: &str) -> Result<*mut c_void, String> {
    let o = (api.il2cpp_object_new)(class as *mut c_void);
    if o.is_null() {
        return Err(format!("could not create the {what} object"));
    }
    Ok(o)
}

unsafe fn call(
    invoke: RuntimeInvokeFn,
    method: usize,
    obj: *mut c_void,
    params: &mut [*mut c_void],
    what: &str,
) -> Result<*mut c_void, String> {
    let mut exception: *mut c_void = std::ptr::null_mut();
    let args = if params.is_empty() {
        std::ptr::null_mut()
    } else {
        params.as_mut_ptr()
    };
    let result = invoke(method as *mut c_void, obj, args, &mut exception);
    if !exception.is_null() {
        return Err(format!("the game threw an exception calling {what}"));
    }
    Ok(result)
}

unsafe fn read_string(
    string_length: StringLenFn,
    string_chars: StringCharsFn,
    string: *mut c_void,
) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let len = string_length(string);
    if !(0..=1_000_000).contains(&len) {
        return None;
    }
    let chars = string_chars(string);
    if chars.is_null() {
        return None;
    }
    let slice = std::slice::from_raw_parts(chars, len as usize);
    Some(String::from_utf16_lossy(slice))
}
