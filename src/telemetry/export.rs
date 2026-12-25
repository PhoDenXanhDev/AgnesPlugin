use std::{
    collections::{HashMap, HashSet},
    ffi::{c_char, c_void, CStr, CString},
    ptr, slice,
    sync::{
        atomic::{AtomicI64, AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
};

use serde_json::{Map, Number, Value};

use super::*;

const FIELD_ATTRIBUTE_STATIC: u32 = 0x0010;
const FIELD_ATTRIBUTE_LITERAL: u32 = 0x0040;
const MAX_OBJECT_DEPTH: usize = 50;
const MAX_ARRAY_LENGTH: usize = 2_000;
const VETERAN_OWNER_FILE: &str = "veterans_owner.json";

const GUEST_VETERAN_OWNER_FILE: &str = "guest_veteran_owner.json";
const VIEWER_ID_FIELDS: &[&str] = &[
    "_ownerViewerId",
    "_viewerId",
    "OwnerViewerId",
    "ViewerId",
    "owner_viewer_id",
    "viewer_id",
];
const BLACKLISTED_FIELDS: &[&str] = &[
    "<SimData>k__BackingField",
    "<SimReader>k__BackingField",
    "CreateTime",
    "succession_history_array",
];

static VETERAN_JSON: OnceLock<Mutex<Option<Value>>> = OnceLock::new();

static VETERAN_OWNER: AtomicI64 = AtomicI64::new(0);
static REFLECTION_API: OnceLock<ReflectionApi> = OnceLock::new();
static ORIG_SET_RACE_INFO: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_RACE_INFO: AtomicUsize = AtomicUsize::new(0);
static ORIG_ADD_TRAINED_CHARA_ARRAY: AtomicUsize = AtomicUsize::new(0);
static ORIG_PRE_SINGLE_MODE_INDEX_RESPONSE: AtomicUsize = AtomicUsize::new(0);
static LAST_EXPORTED_RACE: Mutex<Option<(usize, usize)>> = Mutex::new(None);

type FnObjectGetClass = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnClassGetName = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type FnClassGetParent = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnClassGetNestedTypes = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type FnClassGetFields = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type FnClassGetElementClass = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnClassIsEnum = unsafe extern "C" fn(*const c_void) -> bool;
type FnClassIsValueType = unsafe extern "C" fn(*const c_void) -> bool;
type FnClassValueSize = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type FnFieldGetFlags = unsafe extern "C" fn(*mut c_void) -> i32;
type FnFieldGetName = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type FnFieldGetOffset = unsafe extern "C" fn(*mut c_void) -> usize;
type FnFieldGetType = unsafe extern "C" fn(*mut c_void) -> *const c_void;
type FnFieldStaticGetValue = unsafe extern "C" fn(*mut c_void, *mut c_void);
type FnTypeGetType = unsafe extern "C" fn(*const c_void) -> i32;
type FnClassFromType = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type FnArrayLength = unsafe extern "C" fn(*mut c_void) -> u32;
type FnStringLength = unsafe extern "C" fn(*mut c_void) -> i32;
type FnStringChars = unsafe extern "C" fn(*mut c_void) -> *mut u16;
type FnResolveSymbol = unsafe extern "C" fn(*const c_char) -> *mut c_void;

#[cfg(test)]
mod veteran_merge_tests {
    use super::merge_veterans;
    use serde_json::json;

    #[test]
    fn rental_and_ghost_records_are_not_trainer_veterans() {
        use super::{is_own_veteran, own_veterans};
        assert!(is_own_veteran(&json!({"trained_chara_id": 1})));
        assert!(is_own_veteran(&json!({"trained_chara_id": 1, "use_type": 0})));
        assert!(!is_own_veteran(&json!({"trained_chara_id": 2, "use_type": 1})));
        assert!(!is_own_veteran(&json!({"trained_chara_id": 3, "use_type": 2})));
        let list = json!([{"trained_chara_id": 1}, {"trained_chara_id": 2, "use_type": 1}]);
        assert_eq!(own_veterans(list), json!([{"trained_chara_id": 1}]));

        let old = json!([{"trained_chara_id": 9, "use_type": 1}, {"trained_chara_id": 5}]);
        assert_eq!(merge_veterans(Some(old), &[]), json!([{"trained_chara_id": 5}]));
    }

    #[test]
    fn small_add_keeps_earlier_records() {
        let full = json!([{"trained_chara_id": 990, "rank": 1}, {"trained_chara_id": 55, "rank": 2}]);
        let added = [json!({"trained_chara_id": 3219}), json!({"trained_chara_id": 55, "rank": 9})];
        let out = merge_veterans(Some(full), &added);
        let ids: Vec<i64> = out
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["trained_chara_id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, vec![990, 55, 3219]);
        assert_eq!(out[1]["rank"], 9);
    }

    #[test]
    fn first_capture_is_the_added_list() {
        let added = [json!({"trained_chara_id": 1})];
        assert_eq!(merge_veterans(None, &added), json!([{"trained_chara_id": 1}]));
    }

    #[test]
    fn owner_comes_from_the_records() {
        use super::trained_chara_owner;
        let one = json!([{"viewer_id": 7, "trained_chara_id": 1}, {"viewer_id": 7, "trained_chara_id": 2}]);
        assert_eq!(trained_chara_owner(&one), Some(7));
        let mixed = json!([{"viewer_id": 7}, {"viewer_id": 8}]);
        assert_eq!(trained_chara_owner(&mixed), None);
        assert_eq!(trained_chara_owner(&json!([{"trained_chara_id": 1}])), None);
        assert_eq!(trained_chara_owner(&json!([{"viewer_id": 0}])), None);
    }

    #[test]
    fn stripped_records_keep_no_viewer_ids() {
        let mut v = json!([{"viewer_id": 7, "trained_chara_id": 1,
            "succession_chara_array": [{"owner_viewer_id": 9, "trained_chara_id": 3}]}]);
        super::strip_viewer_ids(&mut v);
        assert_eq!(v, json!([{"trained_chara_id": 1, "succession_chara_array": [{"trained_chara_id": 3}]}]));
    }
}

#[derive(Clone, Copy)]
struct ReflectionApi {
    object_get_class: FnObjectGetClass,
    class_get_name: FnClassGetName,
    class_get_parent: FnClassGetParent,
    class_get_nested_types: Option<FnClassGetNestedTypes>,
    class_get_fields: FnClassGetFields,
    class_get_element_class: FnClassGetElementClass,
    class_is_enum: FnClassIsEnum,
    class_is_valuetype: FnClassIsValueType,
    class_value_size: FnClassValueSize,
    field_get_flags: FnFieldGetFlags,
    field_get_name: FnFieldGetName,
    field_get_offset: FnFieldGetOffset,
    field_get_type: FnFieldGetType,
    field_static_get_value: FnFieldStaticGetValue,
    type_get_type: FnTypeGetType,
    class_from_type: FnClassFromType,
    array_length: FnArrayLength,
    string_length: FnStringLength,
    string_chars: FnStringChars,
}

impl ReflectionApi {
    unsafe fn load(api: &Api) -> Result<Self, String> {
        let resolver_name = CString::new("il2cpp_resolve_symbol").expect("static API name");
        let resolver_pointer = (api.get_api)(resolver_name.as_ptr());
        if resolver_pointer.is_null() {
            return Err("Hachimi API 'il2cpp_resolve_symbol' is unavailable".to_string());
        }
        let resolve_symbol: FnResolveSymbol = std::mem::transmute(resolver_pointer);

        macro_rules! resolve {
            ($name:literal, $kind:ty) => {{
                let name = CString::new($name).expect("static API name");
                let mut pointer = (api.get_api)(name.as_ptr());
                if pointer.is_null() {
                    pointer = resolve_symbol(name.as_ptr());
                    if !pointer.is_null() {
                        debug_log(&format!(
                            "resolved IL2CPP function '{}' via il2cpp_resolve_symbol",
                            $name
                        ));
                    }
                }
                if pointer.is_null() {
                    return Err(format!(
                        "Hachimi API and IL2CPP symbol '{}' are unavailable",
                        $name
                    ));
                }
                std::mem::transmute::<*mut c_void, $kind>(pointer)
            }};
        }

        let nested_types_name =
            CString::new("il2cpp_class_get_nested_types").expect("static API name");
        let mut nested_types_pointer = (api.get_api)(nested_types_name.as_ptr());
        if nested_types_pointer.is_null() {
            nested_types_pointer = resolve_symbol(nested_types_name.as_ptr());
        }

        Ok(Self {
            object_get_class: resolve!("il2cpp_object_get_class", FnObjectGetClass),
            class_get_name: resolve!("il2cpp_class_get_name", FnClassGetName),
            class_get_parent: resolve!("il2cpp_class_get_parent", FnClassGetParent),
            class_get_nested_types: (!nested_types_pointer.is_null())
                .then(|| std::mem::transmute(nested_types_pointer)),
            class_get_fields: resolve!("il2cpp_class_get_fields", FnClassGetFields),
            class_get_element_class: resolve!(
                "il2cpp_class_get_element_class",
                FnClassGetElementClass
            ),
            class_is_enum: resolve!("il2cpp_class_is_enum", FnClassIsEnum),
            class_is_valuetype: resolve!("il2cpp_class_is_valuetype", FnClassIsValueType),
            class_value_size: resolve!("il2cpp_class_value_size", FnClassValueSize),
            field_get_flags: resolve!("il2cpp_field_get_flags", FnFieldGetFlags),
            field_get_name: resolve!("il2cpp_field_get_name", FnFieldGetName),
            field_get_offset: resolve!("il2cpp_field_get_offset", FnFieldGetOffset),
            field_get_type: resolve!("il2cpp_field_get_type", FnFieldGetType),
            field_static_get_value: resolve!(
                "il2cpp_field_static_get_value",
                FnFieldStaticGetValue
            ),
            type_get_type: resolve!("il2cpp_type_get_type", FnTypeGetType),
            class_from_type: resolve!("il2cpp_class_from_type", FnClassFromType),
            array_length: resolve!("il2cpp_array_length", FnArrayLength),
            string_length: resolve!("il2cpp_string_length", FnStringLength),
            string_chars: resolve!("il2cpp_string_chars", FnStringChars),
        })
    }

    unsafe fn class_name(&self, klass: *mut c_void) -> Option<String> {
        if klass.is_null() {
            return None;
        }
        let name = (self.class_get_name)(klass);
        if name.is_null() {
            None
        } else {
            Some(CStr::from_ptr(name).to_string_lossy().into_owned())
        }
    }
}

struct Converter<'a> {
    api: &'a ReflectionApi,
    normalize_names: bool,
    include_viewer_ids: bool,
    include_create_time: bool,
    visited: HashSet<usize>,
    enum_cache: HashMap<String, HashMap<i32, String>>,
}

impl<'a> Converter<'a> {
    fn new(api: &'a ReflectionApi, normalize_names: bool, include_viewer_ids: bool) -> Self {
        Self::with_create_time(api, normalize_names, include_viewer_ids, false)
    }

    fn with_create_time(
        api: &'a ReflectionApi,
        normalize_names: bool,
        include_viewer_ids: bool,
        include_create_time: bool,
    ) -> Self {
        Self {
            api,
            normalize_names,
            include_viewer_ids,
            include_create_time,
            visited: HashSet::new(),
            enum_cache: HashMap::new(),
        }
    }

    unsafe fn object_to_value(&mut self, obj: *mut c_void, depth: usize) -> Value {
        if obj.is_null() {
            return Value::Null;
        }
        if depth > MAX_OBJECT_DEPTH {
            return Value::String("<Max Depth>".to_string());
        }

        let address = obj as usize;
        if !self.visited.insert(address) {
            return Value::String(format!("<Cycle: {obj:p}>"));
        }

        let klass = (self.api.object_get_class)(obj);
        let value = match self.api.class_name(klass).as_deref() {
            Some("String") => self.string_to_value(obj),
            Some(name) if name.ends_with("[]") => self.array_to_value(obj, klass, depth),
            Some(_) if !klass.is_null() => self.object_fields_to_value(obj, klass, depth),
            _ => Value::Null,
        };
        self.visited.remove(&address);
        value
    }

    unsafe fn string_to_value(&self, string: *mut c_void) -> Value {
        let length = (self.api.string_length)(string);
        if length <= 0 {
            return Value::String(String::new());
        }
        if length > 10_000_000 {
            return Value::String(format!("<String length={length} (Truncated)>"));
        }
        let chars = (self.api.string_chars)(string);
        if chars.is_null() {
            return Value::Null;
        }
        Value::String(String::from_utf16_lossy(slice::from_raw_parts(
            chars,
            length as usize,
        )))
    }

    unsafe fn array_to_value(
        &mut self,
        array: *mut c_void,
        klass: *mut c_void,
        depth: usize,
    ) -> Value {
        let length = (self.api.array_length)(array) as usize;
        if length > MAX_ARRAY_LENGTH {
            return Value::String(format!("<Array len={length} (Truncated)>"));
        }

        let element_class = (self.api.class_get_element_class)(klass);
        if element_class.is_null() {
            return Value::String("<Array with unknown element type>".to_string());
        }
        let element_name = self.api.class_name(element_class).unwrap_or_default();
        let data = (array as *mut u8).add(0x20);

        if let Some(value) = self.primitive_array(data, length, &element_name) {
            return value;
        }

        let is_value_type = (self.api.class_is_valuetype)(element_class);
        let mut values = Vec::with_capacity(length);
        if !is_value_type {
            let elements = data as *const *mut c_void;
            for index in 0..length {
                values.push(self.object_to_value(*elements.add(index), depth + 1));
            }
            return Value::Array(values);
        }

        let mut alignment = 0;
        let stride = (self.api.class_value_size)(element_class, &mut alignment);
        if stride <= 0 {
            return Value::String(format!("<Array: {element_name} (Unknown element size)>"));
        }

        for index in 0..length {
            let element = data.add(index * stride as usize);
            let value = if (self.api.class_is_enum)(element_class) {
                self.enum_to_value(element, element_class)
            } else if element_name.starts_with("Obscured") {
                self.try_decrypt_obscured(element, element_class, &element_name)
                    .unwrap_or_else(|| self.struct_to_value(element, element_class, depth + 1))
            } else {
                self.struct_to_value(element, element_class, depth + 1)
            };
            values.push(value);
        }
        Value::Array(values)
    }

    unsafe fn primitive_array(
        &self,
        data: *mut u8,
        length: usize,
        element_name: &str,
    ) -> Option<Value> {
        macro_rules! array {
            ($ty:ty, $map:expr) => {{
                let values = slice::from_raw_parts(data as *const $ty, length)
                    .iter()
                    .map($map)
                    .collect();
                Some(Value::Array(values))
            }};
        }

        match element_name {
            "Boolean" | "System.Boolean" => array!(bool, |value| Value::Bool(*value)),
            "Byte" | "System.Byte" => {
                array!(u8, |value| Value::Number(Number::from(*value)))
            }
            "SByte" | "System.SByte" => {
                array!(i8, |value| Value::Number(Number::from(*value)))
            }
            "Int16" | "System.Int16" => {
                array!(i16, |value| Value::Number(Number::from(*value)))
            }
            "UInt16" | "System.UInt16" => {
                array!(u16, |value| Value::Number(Number::from(*value)))
            }
            "Int32" | "System.Int32" => {
                array!(i32, |value| Value::Number(Number::from(*value)))
            }
            "UInt32" | "System.UInt32" => {
                array!(u32, |value| Value::Number(Number::from(*value)))
            }
            "Int64" | "System.Int64" => {
                array!(i64, |value| Value::Number(Number::from(*value)))
            }
            "UInt64" | "System.UInt64" => {
                array!(u64, |value| Value::Number(Number::from(*value)))
            }
            "Single" | "System.Single" => array!(f32, |value| {
                Number::from_f64(*value as f64)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            }),
            "Double" | "System.Double" => array!(f64, |value| {
                Number::from_f64(*value)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            }),
            _ => None,
        }
    }

    unsafe fn object_fields_to_value(
        &mut self,
        obj: *mut c_void,
        klass: *mut c_void,
        depth: usize,
    ) -> Value {
        let mut values = Map::new();
        let mut current_class = klass;
        while !current_class.is_null() {
            let mut iterator = ptr::null_mut();
            loop {
                let field = (self.api.class_get_fields)(current_class, &mut iterator);
                if field.is_null() {
                    break;
                }
                if (self.api.field_get_flags)(field) as u32 & FIELD_ATTRIBUTE_STATIC != 0 {
                    continue;
                }

                let name = self.field_name(field);
                if name.is_empty() || self.is_blacklisted_field(&name) {
                    continue;
                }
                let offset = (self.api.field_get_offset)(field);
                if offset < 0x10 {
                    continue;
                }
                let value = self.field_to_value((obj as *mut u8).add(offset), field, depth);
                values.insert(self.output_field_name(&name), value);
            }

            current_class = (self.api.class_get_parent)(current_class);
            match self.api.class_name(current_class).as_deref() {
                Some("Object" | "ValueType") | None => break,
                _ => {}
            }
        }
        Value::Object(values)
    }

    unsafe fn struct_to_value(
        &mut self,
        struct_ptr: *mut u8,
        klass: *mut c_void,
        depth: usize,
    ) -> Value {
        if depth > MAX_OBJECT_DEPTH {
            return Value::String("<Max Depth>".to_string());
        }
        let mut values = Map::new();
        let mut iterator = ptr::null_mut();
        loop {
            let field = (self.api.class_get_fields)(klass, &mut iterator);
            if field.is_null() {
                break;
            }
            if (self.api.field_get_flags)(field) as u32 & FIELD_ATTRIBUTE_STATIC != 0 {
                continue;
            }

            let name = self.field_name(field);
            if name.is_empty() || self.is_blacklisted_field(&name) {
                continue;
            }
            let offset = (self.api.field_get_offset)(field);
            if offset < 0x10 {
                continue;
            }
            let address = struct_ptr.add(offset - 0x10);
            let value = self.field_to_value(address, field, depth);
            values.insert(self.output_field_name(&name), value);
        }
        Value::Object(values)
    }

    unsafe fn field_to_value(
        &mut self,
        address: *mut u8,
        field: *mut c_void,
        depth: usize,
    ) -> Value {
        let field_type = (self.api.field_get_type)(field);
        if field_type.is_null() {
            return Value::Null;
        }
        let type_enum = (self.api.type_get_type)(field_type);
        match type_enum {
            0x02 => Value::Bool(*(address as *const bool)),
            0x03 => Value::Number(Number::from(*(address as *const u16))),
            0x04 => Value::Number(Number::from(*(address as *const i8))),
            0x05 => Value::Number(Number::from(*(address as *const u8))),
            0x06 => Value::Number(Number::from(*(address as *const i16))),
            0x07 => Value::Number(Number::from(*(address as *const u16))),
            0x08 => Value::Number(Number::from(*(address as *const i32))),
            0x09 => Value::Number(Number::from(*(address as *const u32))),
            0x0a => Value::Number(Number::from(*(address as *const i64))),
            0x0b => Value::Number(Number::from(*(address as *const u64))),
            0x0c => Number::from_f64(*(address as *const f32) as f64)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            0x0d => Number::from_f64(*(address as *const f64))
                .map(Value::Number)
                .unwrap_or(Value::Null),
            0x11 => {
                let klass = (self.api.class_from_type)(field_type);
                if klass.is_null() {
                    return Value::Null;
                }
                if (self.api.class_is_enum)(klass) {
                    return self.enum_to_value(address, klass);
                }
                let name = self.api.class_name(klass).unwrap_or_default();
                self.try_decrypt_obscured(address, klass, &name)
                    .unwrap_or_else(|| self.struct_to_value(address, klass, depth + 1))
            }
            0x0e | 0x12 | 0x14 | 0x15 | 0x1c | 0x1d => {
                let obj = *(address as *const *mut c_void);
                self.object_to_value(obj, depth + 1)
            }
            _ => Value::Null,
        }
    }

    unsafe fn enum_to_value(&mut self, value: *const u8, klass: *mut c_void) -> Value {
        let current = *(value as *const i32);
        let Some(class_name) = self.api.class_name(klass) else {
            return Value::Number(Number::from(current));
        };
        if !self.enum_cache.contains_key(&class_name) {
            let mut entries = HashMap::new();
            let mut iterator = ptr::null_mut();
            loop {
                let field = (self.api.class_get_fields)(klass, &mut iterator);
                if field.is_null() {
                    break;
                }
                let flags = (self.api.field_get_flags)(field) as u32;
                if flags & FIELD_ATTRIBUTE_STATIC == 0 || flags & FIELD_ATTRIBUTE_LITERAL == 0 {
                    continue;
                }
                let mut enum_value = 0i32;
                (self.api.field_static_get_value)(
                    field,
                    &mut enum_value as *mut i32 as *mut c_void,
                );
                let name = self.field_name(field);
                if !name.is_empty() {
                    entries.insert(enum_value, name);
                }
            }
            self.enum_cache.insert(class_name.clone(), entries);
        }
        self.enum_cache
            .get(&class_name)
            .and_then(|entries| entries.get(&current))
            .cloned()
            .map(Value::String)
            .unwrap_or_else(|| Value::Number(Number::from(current)))
    }

    unsafe fn try_decrypt_obscured(
        &self,
        struct_ptr: *mut u8,
        klass: *mut c_void,
        class_name: &str,
    ) -> Option<Value> {
        let mut hidden_offset = None;
        let mut key_offset = None;
        let mut iterator = ptr::null_mut();
        loop {
            let field = (self.api.class_get_fields)(klass, &mut iterator);
            if field.is_null() {
                break;
            }
            if (self.api.field_get_flags)(field) as u32 & FIELD_ATTRIBUTE_STATIC != 0 {
                continue;
            }
            let offset = (self.api.field_get_offset)(field);
            if offset < 0x10 {
                continue;
            }
            match self.field_name(field).as_str() {
                "hiddenValue" => hidden_offset = Some(offset - 0x10),
                "currentCryptoKey" => key_offset = Some(offset - 0x10),
                _ => {}
            }
        }

        let (Some(hidden_offset), Some(key_offset)) = (hidden_offset, key_offset) else {
            return None;
        };
        let hidden = struct_ptr.add(hidden_offset);
        let key = struct_ptr.add(key_offset);
        match class_name.rsplit('.').next().unwrap_or(class_name) {
            "ObscuredInt" => Some(Value::Number(Number::from(
                *(hidden as *const i32) ^ *(key as *const i32),
            ))),
            "ObscuredLong" => Some(Value::Number(Number::from(
                *(hidden as *const i64) ^ *(key as *const i64),
            ))),
            "ObscuredBool" => Some(Value::Bool(
                (*(hidden as *const i32) ^ *(key as *const i32)) != 0,
            )),
            "ObscuredFloat" => {
                let bits = (*(hidden as *const u32)) ^ (*(key as *const u32));
                Number::from_f64(f32::from_bits(bits) as f64).map(Value::Number)
            }
            "ObscuredDouble" => {
                let bits = (*(hidden as *const u64)) ^ (*(key as *const u64));
                Number::from_f64(f64::from_bits(bits)).map(Value::Number)
            }
            _ => None,
        }
    }

    unsafe fn field_name(&self, field: *mut c_void) -> String {
        let name = (self.api.field_get_name)(field);
        if name.is_null() {
            String::new()
        } else {
            CStr::from_ptr(name).to_string_lossy().into_owned()
        }
    }

    fn output_field_name(&self, name: &str) -> String {
        if self.normalize_names {
            normalize_field_name(name)
        } else {
            name.to_string()
        }
    }

    fn is_blacklisted_field(&self, name: &str) -> bool {
        (BLACKLISTED_FIELDS.contains(&name) && !(self.include_create_time && name == "CreateTime"))
            || (!self.include_viewer_ids && VIEWER_ID_FIELDS.contains(&name))
    }
}

pub(crate) fn veteran_owner() -> Option<i64> {
    let live = VETERAN_OWNER.load(Ordering::Acquire);
    if live > 0 {
        return Some(live);
    }
    if veteran_json().is_some() {
        return None;
    }
    let text = std::fs::read_to_string(output_path(VETERAN_OWNER_FILE)).ok()?;
    serde_json::from_str::<Value>(&text)
        .ok()?
        .get("viewer_id")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0)
}

pub(crate) fn veteran_json() -> Option<Value> {
    VETERAN_JSON
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|cached| cached.clone())
}

pub(crate) unsafe fn serialize_game_objects(objects: &[*mut c_void]) -> Result<Vec<Value>, String> {
    let reflection = REFLECTION_API
        .get()
        .ok_or_else(|| "game object reflection API is not initialized".to_string())?;
    let mut converter = Converter::with_create_time(reflection, true, false, true);
    Ok(objects
        .iter()
        .map(|object| converter.object_to_value(*object, 0))
        .collect())
}

pub(crate) unsafe fn object_value(object: *mut c_void) -> Option<Value> {
    if object.is_null() {
        return None;
    }
    let reflection = REFLECTION_API.get()?;
    let mut converter = Converter::new(reflection, false, false);
    Some(converter.object_to_value(object, 0))
}

pub(crate) unsafe fn initialize_reflection_api(api: &Api) -> Result<(), String> {
    if REFLECTION_API.get().is_none() {
        let reflection = ReflectionApi::load(api)?;
        let _ = REFLECTION_API.set(reflection);
    }
    Ok(())
}

/// Hooks the game data setters that trigger the automatic JSON exports.
pub(crate) unsafe fn install_auto_exports(api: &Api) {
    if let Err(error) = initialize_reflection_api(api) {
        debug_log(&format!("automatic export disabled: {error}"));
        return;
    }

    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    if interceptor.is_null() {
        debug_log("automatic export hooks not installed: interceptor is null");
        return;
    }

    let mut race_setter_attempted = false;
    let mut race_getter_attempted = false;
    let mut veteran_array_attempted = false;
    let mut guest_response_attempted = false;
    let mut race_setter_installed = false;
    let mut race_getter_installed = false;
    let mut veteran_array_installed = false;
    let mut guest_response_installed = false;

    for attempt in 0..120 {
        if !race_setter_attempted {
            if let Some(addr) = resolve_export_method(api, "RaceManager", "set_RaceInfo", 1) {
                race_setter_attempted = true;
                let result = (api.interceptor_hook)(
                    interceptor,
                    addr as *mut c_void,
                    set_race_info_hook as *mut c_void,
                );
                if result.is_null() {
                    debug_log("RaceManager.set_RaceInfo hook installation failed");
                } else {
                    ORIG_SET_RACE_INFO.store(result as usize, Ordering::Release);
                    race_setter_installed = true;
                    debug_log("automatic race export hooked RaceManager.set_RaceInfo");
                }
            }
        }

        if !race_getter_attempted {
            if let Some(addr) = resolve_export_method(api, "RaceManager", "get_RaceInfo", 0) {
                race_getter_attempted = true;
                let result = (api.interceptor_hook)(
                    interceptor,
                    addr as *mut c_void,
                    get_race_info_hook as *mut c_void,
                );
                if result.is_null() {
                    debug_log("RaceManager.get_RaceInfo hook installation failed");
                } else {
                    ORIG_GET_RACE_INFO.store(result as usize, Ordering::Release);
                    race_getter_installed = true;
                    debug_log("automatic race export hooked RaceManager.get_RaceInfo");
                }
            }
        }

        if !veteran_array_attempted {
            if let Some(addr) =
                resolve_export_method(api, "WorkTrainedCharaData", "AddTrainedCharaArray", 1)
            {
                veteran_array_attempted = true;
                let result = (api.interceptor_hook)(
                    interceptor,
                    addr as *mut c_void,
                    add_trained_chara_array_hook as *mut c_void,
                );
                if result.is_null() {
                    debug_log("WorkTrainedCharaData.AddTrainedCharaArray hook installation failed");
                } else {
                    ORIG_ADD_TRAINED_CHARA_ARRAY.store(result as usize, Ordering::Release);
                    veteran_array_installed = true;
                    debug_log(
                        "automatic veteran export hooked WorkTrainedCharaData.AddTrainedCharaArray",
                    );
                }
            }
        }

        if !guest_response_attempted {
            let callback = resolve_callback(
                api,
                "SingleModeStartViewController",
                "<RequestIndex>b__0",
                "PreSingleModeIndexResponse",
            );
            if let Callback::Found(addr) = callback {
                guest_response_attempted = true;
                let result = (api.interceptor_hook)(
                    interceptor,
                    addr as *mut c_void,
                    pre_single_mode_index_response_hook as *mut c_void,
                );
                if result.is_null() {
                    debug_log(
                        "SingleModeStartViewController.RequestIndex response hook installation failed",
                    );
                } else {
                    ORIG_PRE_SINGLE_MODE_INDEX_RESPONSE.store(result as usize, Ordering::Release);
                    guest_response_installed = true;
                    debug_log("automatic guest veteran export hooked Career Start index response");
                }
            } else if let Callback::Missing(similar) = callback {
                guest_response_attempted = true;
                debug_log(&format!(
                    "Career Start index response hook unavailable: callback not found (similar: {})",
                    if similar.is_empty() { "none".to_owned() } else { similar.join(", ") }
                ));
            }
        }

        if race_setter_attempted
            && race_getter_attempted
            && veteran_array_attempted
            && guest_response_attempted
        {
            if !race_setter_installed || !race_getter_installed || !veteran_array_installed {
                debug_log(&format!(
                    "automatic export hook install incomplete (RaceManager.set_RaceInfo={}, RaceManager.get_RaceInfo={}, WorkTrainedCharaData.AddTrainedCharaArray={})",
                    race_setter_installed, race_getter_installed,
                    veteran_array_installed
                ));
            }
            if !guest_response_installed {
                debug_log("automatic guest veteran export hook install incomplete");
            }
            return;
        }
        if attempt % 20 == 19 {
            debug_log(&format!(
                "waiting for automatic export hooks (attempt {})",
                attempt + 1
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }

    debug_log(&format!(
        "automatic export hook install timed out (RaceManager.set_RaceInfo={}, RaceManager.get_RaceInfo={}, WorkTrainedCharaData.AddTrainedCharaArray={}, Career Start index response={})",
        race_setter_installed, race_getter_installed,
        veteran_array_installed, guest_response_installed
    ));
}

unsafe fn resolve_export_method(
    api: &Api,
    class_name: &str,
    method_name: &str,
    arg_count: i32,
) -> Option<usize> {
    let image = (api.il2cpp_get_assembly_image)(c_str("umamusume"));
    if image.is_null() {
        return None;
    }
    let klass = (api.il2cpp_get_class)(image, c_str("Gallop"), c_str(class_name));
    if klass.is_null() {
        return None;
    }
    let method = (api.il2cpp_get_method_addr)(klass, c_str(method_name), arg_count);
    if method.is_null() {
        None
    } else {
        Some(method as usize)
    }
}

enum Callback {
    NotReady,
    Missing(Vec<String>),
    Found(usize),
}

unsafe fn resolve_callback(api: &Api, outer_class_name: &str, callback: &str, arg_class: &str) -> Callback {
    type MethodNameFn = unsafe extern "C" fn(*const c_void) -> *const c_char;
    type MethodParamCountFn = unsafe extern "C" fn(*const c_void) -> u32;
    type MethodParamFn = unsafe extern "C" fn(*const c_void, u32) -> *const c_void;
    type ClassMethodsFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *const c_void;

    let image = (api.il2cpp_get_assembly_image)(c_str("umamusume"));
    if image.is_null() {
        return Callback::NotReady;
    }
    let outer_class = (api.il2cpp_get_class)(image, c_str("Gallop"), c_str(outer_class_name));
    if outer_class.is_null() {
        return Callback::NotReady;
    }
    let Some(reflection) = REFLECTION_API.get() else {
        return Callback::NotReady;
    };
    let symbols = [
        "il2cpp_class_get_methods",
        "il2cpp_method_get_name",
        "il2cpp_method_get_param_count",
        "il2cpp_method_get_param",
    ]
    .map(|name| super::il2cpp_lookup(api, name));
    let (Some(get_nested_types), false) = (reflection.class_get_nested_types, symbols.iter().any(|p| p.is_null()))
    else {
        return Callback::Missing(vec!["(IL2CPP method listing unavailable)".to_owned()]);
    };
    let get_methods: ClassMethodsFn = std::mem::transmute(symbols[0]);
    let method_name: MethodNameFn = std::mem::transmute(symbols[1]);
    let param_count: MethodParamCountFn = std::mem::transmute(symbols[2]);
    let get_param: MethodParamFn = std::mem::transmute(symbols[3]);

    let source_method = callback.split('>').next().unwrap_or(callback);
    let mut similar = Vec::new();
    let mut classes = ptr::null_mut();
    loop {
        let nested = get_nested_types(outer_class, &mut classes);
        if nested.is_null() {
            return Callback::Missing(similar);
        }
        let mut methods = ptr::null_mut();
        loop {
            let method = get_methods(nested, &mut methods);
            if method.is_null() {
                break;
            }
            let name = method_name(method);
            if name.is_null() {
                continue;
            }
            let name = CStr::from_ptr(name).to_string_lossy();
            if !name.starts_with(source_method) {
                continue;
            }
            let args: Vec<String> = (0..param_count(method))
                .map(|i| {
                    let arg = get_param(method, i);
                    let class = if arg.is_null() { ptr::null_mut() } else { (reflection.class_from_type)(arg) };
                    reflection.class_name(class).unwrap_or_default()
                })
                .collect();
            if name == callback && args == [arg_class] {
                let addr = (api.il2cpp_get_method_addr)(nested, c_str(callback), 1);
                if !addr.is_null() {
                    return Callback::Found(addr as usize);
                }
            }
            let class = reflection.class_name(nested).unwrap_or_default();
            similar.push(format!("{class}.{name}({})", args.join(", ")));
        }
    }
}

unsafe extern "C" fn set_race_info_hook(value: *mut c_void, method: *const c_void) {
    let original = ORIG_SET_RACE_INFO.load(Ordering::Acquire);
    if original != 0 {
        let original: unsafe extern "C" fn(*mut c_void, *const c_void) =
            std::mem::transmute(original);
        original(value, method);
    }
    export_race_info(value, "RaceManager.set_RaceInfo");
}

unsafe extern "C" fn get_race_info_hook(method: *const c_void) -> *mut c_void {
    let original = ORIG_GET_RACE_INFO.load(Ordering::Acquire);
    if original != 0 {
        let original: unsafe extern "C" fn(*const c_void) -> *mut c_void =
            std::mem::transmute(original);
        let race_info = original(method);
        export_race_info(race_info, "RaceManager.get_RaceInfo");
        race_info
    } else {
        ptr::null_mut()
    }
}

unsafe extern "C" fn add_trained_chara_array_hook(
    this: *mut c_void,
    trained_chara_array: *mut c_void,
    method: *const c_void,
) {
    let original = ORIG_ADD_TRAINED_CHARA_ARRAY.load(Ordering::Acquire);
    if original != 0 {
        let original: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) =
            std::mem::transmute(original);
        original(this, trained_chara_array, method);
    }

    if trained_chara_array.is_null() {
        debug_log("veteran export skipped: AddTrainedCharaArray received a null array");
        return;
    }
    let Some(reflection) = REFLECTION_API.get() else {
        debug_log("veteran export skipped: reflection API is unavailable");
        return;
    };

    let mut converter = Converter::new(reflection, false, true);
    let mut value = converter.object_to_value(trained_chara_array, 0);
    let record_owner = trained_chara_owner(&value);
    strip_viewer_ids(&mut value);
    let Some(entries) = value.as_array() else {
        debug_log("veteran export skipped: converted TrainedChara data is not an array");
        return;
    };
    if entries.is_empty() {
        debug_log("veteran export skipped: AddTrainedCharaArray returned an empty list");
        return;
    }

    let rented = entries.iter().filter(|v| !is_own_veteran(v)).count();
    let entries: Vec<Value> = entries.iter().filter(|v| is_own_veteran(v)).cloned().collect();
    if rented > 0 {
        debug_log(&format!("veterans: {rented} rental / ghost record(s) skipped"));
    }
    if entries.is_empty() {
        return;
    }
    let entries = &entries[..];

    let owner = record_owner
        .or_else(|| unsafe { crate::screen::current_viewer_id() })
        .unwrap_or(0);
    let previous = VETERAN_OWNER.swap(owner, Ordering::AcqRel);
    let same_owner = !veteran_owner_changed(previous, owner);
    set_veteran_owner_file(owner);
    let merged = match VETERAN_JSON.get_or_init(|| Mutex::new(None)).lock() {
        Ok(mut cached) => {
            let old = cached.take();
            if !same_owner && old.is_some() {
                debug_log(&format!("veterans: trainer {previous} -> {owner}, previous list dropped"));
            }
            let merged = merge_veterans(if same_owner { old } else { None }, entries);
            *cached = Some(merged.clone());
            merged
        }
        Err(_) => value.clone(),
    };
    write_json_file(&output_path("veterans.json"), merged, "veterans");
}

fn veteran_owner_changed(previous: i64, owner: i64) -> bool {
    previous > 0 && owner != previous
}

fn trained_chara_owner(records: &Value) -> Option<i64> {
    let mut owner = None;
    for record in records.as_array()? {
        let id = record.get("viewer_id").and_then(Value::as_i64).filter(|id| *id > 0)?;
        match owner {
            None => owner = Some(id),
            Some(o) if o != id => return None,
            _ => {}
        }
    }
    owner
}

pub(crate) fn guest_veteran_owner() -> Option<i64> {
    let text = std::fs::read_to_string(output_path(GUEST_VETERAN_OWNER_FILE)).ok()?;
    serde_json::from_str::<Value>(&text)
        .ok()?
        .get("viewer_id")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0)
}

fn set_veteran_owner_file(owner: i64) {
    let value = if owner > 0 { serde_json::json!({ "viewer_id": owner }) } else { serde_json::json!({ "viewer_id": null }) };
    write_json_file(&output_path(VETERAN_OWNER_FILE), value, "veteran owner");
}

pub(crate) fn adopt_veteran_owner(viewer_id: i64) {
    if viewer_id > 0 && VETERAN_OWNER.compare_exchange(0, viewer_id, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        set_veteran_owner_file(viewer_id);
    }
}

pub(crate) fn is_own_veteran(v: &Value) -> bool {
    v.get("use_type").and_then(Value::as_i64).unwrap_or(0) == 0
}

pub(crate) fn own_veterans(list: Value) -> Value {
    match list {
        Value::Array(items) => Value::Array(items.into_iter().filter(is_own_veteran).collect()),
        other => other,
    }
}

fn merge_veterans(old: Option<Value>, added: &[Value]) -> Value {
    let mut list = match old.map(own_veterans) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    let key = |v: &Value| v.get("trained_chara_id").and_then(Value::as_i64);
    for entry in added {
        match key(entry).and_then(|id| list.iter().position(|v| key(v) == Some(id))) {
            Some(i) => list[i] = entry.clone(),
            None => list.push(entry.clone()),
        }
    }
    Value::Array(list)
}

unsafe extern "C" fn pre_single_mode_index_response_hook(
    callback: *mut c_void,
    response: *mut c_void,
    method: *const c_void,
) {
    let original = ORIG_PRE_SINGLE_MODE_INDEX_RESPONSE.load(Ordering::Acquire);
    if original != 0 {
        let original: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) =
            std::mem::transmute(original);
        original(callback, response, method);
    }
    export_guest_veterans(response);
}

unsafe fn export_guest_veterans(response: *mut c_void) {
    if response.is_null() {
        debug_log("guest veteran export skipped: Career Start response is null");
        return;
    }
    let Some(reflection) = REFLECTION_API.get() else {
        debug_log("guest veteran export skipped: reflection API is unavailable");
        return;
    };

    let mut converter = Converter::new(reflection, false, true);
    let response_value = converter.object_to_value(response, 0);
    let entries = match build_guest_veteran_entries(&response_value) {
        Ok(entries) => entries,
        Err(error) => {
            debug_log(&format!("guest veteran export skipped: {error}"));
            return;
        }
    };

    debug_log(&format!(
        "exporting {} friend-shared veteran record(s) to guest_veteran.json",
        entries.len()
    ));

    let owner = crate::screen::current_viewer_id();
    write_json_file(
        &output_path(GUEST_VETERAN_OWNER_FILE),
        serde_json::json!({ "viewer_id": owner }),
        "guest veteran owner",
    );
    write_json_file(
        &output_path("guest_veteran.json"),
        Value::Array(entries),
        "guest_veterans",
    );
}

fn build_guest_veteran_entries(response: &Value) -> Result<Vec<Value>, String> {
    let data = response
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| "PreSingleModeIndexResponse.data is missing or invalid".to_string())?;
    let mut entries = Vec::new();

    for (field_name, rental_type) in [
        ("succession_trained_chara_data", "rental"),
        ("event_succession_trained_chara_data", "event_rental"),
    ] {
        let succession_data = match data.get(field_name) {
            Some(Value::Null) => continue,
            Some(value) => value
                .as_object()
                .ok_or_else(|| format!("{field_name} is not an object"))?,
            None => {
                return Err(format!(
                    "PreSingleModeIndexResponse.{field_name} is missing"
                ))
            }
        };
        let users = read_array_field(succession_data, "summary_user_info_array")?;
        let charas = read_array_field(succession_data, "succession_trained_chara_array")?;
        let mut player_names = HashMap::new();

        for user in users {
            let Some(viewer_id) = user.get("viewer_id").and_then(Value::as_i64) else {
                continue;
            };
            let Some(name) = user
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
            else {
                continue;
            };
            player_names.insert(viewer_id, name.to_owned());
        }

        for chara in charas {
            let Some(chara_object) = chara.as_object() else {
                continue;
            };
            let player = chara_object
                .get("viewer_id")
                .and_then(Value::as_i64)
                .and_then(|id| player_names.get(&id).map(|name| (id, name)))
                .or_else(|| {
                    chara_object
                        .get("owner_viewer_id")
                        .and_then(Value::as_i64)
                        .and_then(|id| player_names.get(&id).map(|name| (id, name)))
                });
            let Some((viewer_id, player_name)) = player else {
                debug_log(
                    "guest veteran record skipped: no matching player name in Career Start response",
                );
                continue;
            };

            let mut entry = chara.clone();
            strip_viewer_ids(&mut entry);
            let Some(entry_object) = entry.as_object_mut() else {
                continue;
            };
            entry_object.insert("player_name".to_owned(), Value::String(player_name.clone()));
            entry_object.insert("viewer_id".to_owned(), Value::Number(viewer_id.into()));
            entry_object.insert(
                "rental_type".to_owned(),
                Value::String(rental_type.to_owned()),
            );
            entries.push(entry);
        }
    }

    Ok(entries)
}

fn read_array_field<'a>(
    object: &'a Map<String, Value>,
    field_name: &str,
) -> Result<&'a [Value], String> {
    match object.get(field_name) {
        Some(Value::Array(values)) => Ok(values),
        Some(Value::Null) => Ok(&[]),
        Some(_) => Err(format!("{field_name} is not an array")),
        None => Err(format!("{field_name} is missing")),
    }
}

fn strip_viewer_ids(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for field in VIEWER_ID_FIELDS {
                object.remove(*field);
            }
            for nested in object.values_mut() {
                strip_viewer_ids(nested);
            }
        }
        Value::Array(values) => {
            for nested in values {
                strip_viewer_ids(nested);
            }
        }
        _ => {}
    }
}

unsafe fn export_race_info(race_info: *mut c_void, source: &str) {
    if race_info.is_null() {
        debug_log(&format!(
            "race export skipped: {source} returned null RaceInfo"
        ));
        return;
    }
    let Some(reflection) = REFLECTION_API.get() else {
        debug_log("race export skipped: reflection API is unavailable");
        return;
    };
    let klass = (reflection.object_get_class)(race_info);
    let Some(class_name) = reflection.class_name(klass) else {
        debug_log(&format!(
            "race export skipped: {source} returned an unknown class"
        ));
        return;
    };
    if !class_name.contains("RaceInfo") {
        debug_log(&format!(
            "race export skipped: {source} returned {class_name}, not RaceInfo"
        ));
        return;
    }

    let sim_data_base64 = read_object_field(
        race_info,
        klass,
        reflection,
        "<SimDataBase64>k__BackingField",
    );
    if sim_data_base64.is_null() {
        debug_log(&format!(
            "race export deferred: {source} has no SimDataBase64 yet"
        ));
        return;
    }
    let key = (race_info as usize, sim_data_base64 as usize);
    if let Ok(last) = LAST_EXPORTED_RACE.lock() {
        if *last == Some(key) {
            return;
        }
    }

    let mut converter = Converter::new(reflection, true, false);
    let value = converter.object_to_value(race_info, 0);
    if !value.is_object() {
        debug_log(&format!(
            "race export skipped: {source} did not convert to a JSON object"
        ));
        return;
    }
    if let Ok(mut last) = LAST_EXPORTED_RACE.lock() {
        *last = Some(key);
    }
    debug_log(&format!(
        "exporting RaceInfo from {source} to race.json (class={class_name})"
    ));
    #[cfg(windows)]
    crate::link::publish_race(value.clone());
    write_json_file(&output_path("race.json"), value, "race");
}

unsafe fn read_object_field(
    object: *mut c_void,
    klass: *mut c_void,
    api: &ReflectionApi,
    requested_name: &str,
) -> *mut c_void {
    let mut current_class = klass;
    while !current_class.is_null() {
        let mut iterator = ptr::null_mut();
        loop {
            let field = (api.class_get_fields)(current_class, &mut iterator);
            if field.is_null() {
                break;
            }
            let name = (api.field_get_name)(field);
            if name.is_null() || CStr::from_ptr(name).to_bytes() != requested_name.as_bytes() {
                continue;
            }
            let offset = (api.field_get_offset)(field);
            if offset < 0x10 {
                return ptr::null_mut();
            }
            return *((object as *mut u8).add(offset) as *const *mut c_void);
        }
        current_class = (api.class_get_parent)(current_class);
    }
    ptr::null_mut()
}

fn normalize_field_name(raw_name: &str) -> String {
    let mut name = raw_name.trim_start_matches('_');
    if let Some(backing_name) = name
        .strip_prefix('<')
        .and_then(|value| value.strip_suffix(">k__BackingField"))
    {
        name = backing_name.trim_start_matches('_');
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests;
