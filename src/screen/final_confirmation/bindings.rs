//! IL2CPP functions used by the final confirmation screen.

use super::*;

pub(super) type GetImageFn = unsafe extern "C" fn(*const c_char) -> *const c_void;

pub(super) type GetMethodFn = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *mut c_void;

pub(super) type GetObjectClassFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type GetFrontDialogFn = unsafe extern "C" fn() -> *mut c_void;

pub(super) type ClassGetTypeFn = unsafe extern "C" fn(*mut c_void) -> *const c_void;

pub(super) type TypeGetObjectFn = unsafe extern "C" fn(*const c_void) -> *mut c_void;

pub(super) type GetComponentInChildrenFn = unsafe extern "C" fn(*mut c_void, *mut c_void, bool) -> *mut c_void;

pub(super) type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type GetObjectFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type GetIdFn = unsafe extern "C" fn(*mut c_void) -> i32;

pub(super) type GetLegacyFn = unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void;

pub(super) type GetSkillFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;

pub(super) type StringLengthFn = unsafe extern "C" fn(*mut c_void) -> i32;

pub(super) type StringCharsFn = unsafe extern "C" fn(*mut c_void) -> *const u16;

pub(super) type GetMainThreadFn = unsafe extern "C" fn() -> *mut c_void;

pub(super) type ScheduleOnThreadFn = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());

pub(super) type ArrayNewFn = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;

pub(super) type ObjectNewFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type ObjectInitFn = unsafe extern "C" fn(*mut c_void);

pub(super) type GcWriteBarrierSetFieldFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_void);

pub(super) unsafe fn read_object_array(array: *mut c_void) -> Result<Vec<*mut c_void>, String> {
    if array.is_null() {
        return Ok(Vec::new());
    }
    let count = read_i32(array, 0x18);
    if !(0..=MAX_ARRAY_LENGTH).contains(&count) {
        return Err(format!("managed array length is invalid: {count}"));
    }
    let mut items = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        items.push(read_ptr(
            array,
            0x20 + index * std::mem::size_of::<*mut c_void>(),
        ));
    }
    Ok(items)
}

pub(super) unsafe fn write_i32(value: *mut c_void, offset: usize, data: i32) {
    (value as *mut u8)
        .add(offset)
        .cast::<i32>()
        .write_unaligned(data);
}

pub(super) unsafe fn managed_string(value: *mut c_void, get_api: GetApiFn) -> Result<String, String> {
    if value.is_null() {
        return Ok(String::new());
    }
    let length: StringLengthFn = load_api(get_api, "il2cpp_string_length")
        .ok_or_else(|| "IL2CPP string length API unavailable".to_owned())?;
    let chars: StringCharsFn = load_api(get_api, "il2cpp_string_chars")
        .ok_or_else(|| "IL2CPP string character API unavailable".to_owned())?;
    let length = length(value);
    if !(0..=4096).contains(&length) {
        return Err(format!("managed string length is invalid: {length}"));
    }
    if length == 0 {
        return Ok(String::new());
    }
    let chars = chars(value);
    if chars.is_null() {
        return Err("managed string character buffer is unavailable".to_owned());
    }
    Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
        chars,
        length as usize,
    )))
}

pub(super) unsafe fn get_class(
    get_api: GetApiFn,
    image: *const c_void,
    namespace: &CString,
    name: &str,
) -> Result<*mut c_void, String> {
    let name = CString::new(name).map_err(|_| "invalid game class name".to_owned())?;
    trainees::get_class_by_name(get_api, image, namespace, &name).map_err(|_| {
        format!(
            "required game class is unavailable: {}",
            name.to_string_lossy()
        )
    })
}

pub(super) unsafe fn get_assembly_image(get_api: GetApiFn, name: &str) -> Result<*const c_void, String> {
    let get_image: GetImageFn = load_api(get_api, "il2cpp_get_assembly_image")
        .ok_or_else(|| "assembly image API unavailable".to_owned())?;
    let name = CString::new(name).map_err(|_| "invalid assembly image name".to_owned())?;
    let image = get_image(name.as_ptr());
    if image.is_null() {
        Err("system assembly image unavailable".to_owned())
    } else {
        Ok(image)
    }
}

pub(super) unsafe fn get_method<T: Copy>(class: *mut c_void, name: &str, argument_count: i32) -> Option<T> {
    let get_api = *GET_API.get()?;
    let get_method: GetMethodFn = load_api(get_api, "il2cpp_get_method_addr")?;
    let name = CString::new(name).ok()?;
    let pointer = get_method(class, name.as_ptr(), argument_count);
    (!pointer.is_null()).then(|| std::mem::transmute_copy(&pointer))
}

pub(super) unsafe fn load_api<T: Copy>(get_api: GetApiFn, name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let pointer = get_api(name.as_ptr());
    (!pointer.is_null()).then(|| std::mem::transmute_copy(&pointer))
}

pub(super) unsafe fn load_api_with_symbol<T: Copy>(get_api: GetApiFn, name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let mut pointer = get_api(name.as_ptr());
    if pointer.is_null() {
        let resolver: unsafe extern "C" fn(*const c_char) -> *mut c_void =
            load_api(get_api, "il2cpp_resolve_symbol")?;
        pointer = resolver(name.as_ptr());
    }
    (!pointer.is_null()).then(|| std::mem::transmute_copy(&pointer))
}
