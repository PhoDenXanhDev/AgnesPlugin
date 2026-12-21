//! Debug: captures the materials and shaders the game renders with.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::Serialize;

use super::*;
use crate::game_ui::read_dialog_string;

const MAX_MATERIALS: usize = 800;
const MAX_KEYWORDS: usize = 64;
const PROPERTY_ID_COUNT: i32 = 371;

const GLOBAL_WINDOW_MS: u64 = 1500;
const I4_TYPE: i32 = 0x08;

const OFF_LIGHT_VECTOR_NAME: usize = 0x20;
const OFF_LIGHT_COLOR_NAME: usize = 0x28;
const OFF_LIGHT_DIRECTION: usize = 0x30;
const OFF_LIGHT_COLOR: usize = 0x50;
const OFF_LIGHT_EXISTS: usize = 0x78;
const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];

static STATE: Mutex<Option<ShaderCapture>> = Mutex::new(None);
static GLOBALS: Mutex<Option<HashMap<i32, RawGlobal>>> = Mutex::new(None);
static ARMED_UNTIL: AtomicU64 = AtomicU64::new(0);
static ORIG_SET_VECTOR: AtomicUsize = AtomicUsize::new(0);
static ORIG_SET_FLOAT: AtomicUsize = AtomicUsize::new(0);

type SetVectorFn = unsafe extern "C" fn(i32, *const [f32; 4]);
type SetFloatFn = unsafe extern "C" fn(i32, f32);
type FnClassGetType = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnTypeGetObject = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnOverloadAddr =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const i32, usize) -> *mut c_void;
type FnGetMainThread = unsafe extern "C" fn() -> *mut c_void;
type FnSchedule = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());
type ObjFn0 = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type IntFn0 = unsafe extern "C" fn(*mut c_void) -> i32;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct PropertyValue {
    pub(crate) name: String,

    pub(crate) float: f32,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) vector: Option<[f32; 4]>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct TextureBinding {
    pub(crate) property: String,
    pub(crate) texture: String,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct MaterialDump {
    pub(crate) material: String,
    pub(crate) shader: String,
    pub(crate) render_queue: i32,
    pub(crate) keywords: Vec<String>,

    pub(crate) renderers: Vec<String>,
    pub(crate) properties: Vec<PropertyValue>,
    pub(crate) textures: Vec<TextureBinding>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct GlobalValue {
    pub(crate) name: Option<String>,
    pub(crate) id: i32,
    pub(crate) kind: &'static str,
    pub(crate) value: [f32; 4],
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct LightParameter {
    pub(crate) vector_name: String,
    pub(crate) color_name: String,
    pub(crate) direction: [f32; 4],
    pub(crate) color: [f32; 4],
    pub(crate) light_exists: bool,
}

#[derive(Serialize, Clone, Debug, Default)]
pub(crate) struct ShaderCapture {
    pub(crate) state: &'static str,
    pub(crate) error: Option<String>,
    pub(crate) requested_ms: u64,
    pub(crate) captured_ms: u64,
    pub(crate) renderer_count: usize,
    pub(crate) truncated: bool,
    pub(crate) materials: Vec<MaterialDump>,
    pub(crate) globals: Vec<GlobalValue>,
    pub(crate) lights: Vec<LightParameter>,
}

impl ShaderCapture {
    fn idle() -> Self {
        ShaderCapture {
            state: "idle",
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy)]
struct RawGlobal {
    kind: &'static str,
    value: [f32; 4],
}

struct Calls {
    find_objects: unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void,
    shared_materials: ObjFn0,
    object_name: ObjFn0,
    material_shader: ObjFn0,
    render_queue: IntFn0,
    keywords: ObjFn0,
    has_property: unsafe extern "C" fn(*mut c_void, i32) -> u8,
    get_float: unsafe extern "C" fn(*mut c_void, i32) -> f32,
    get_color: unsafe extern "C" fn(*mut c_void, i32, *mut [f32; 4]),
    get_texture: unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void,
    texture_width: IntFn0,
    texture_height: IntFn0,
    property_name: unsafe extern "C" fn(i32) -> *mut c_void,
    property_to_id: unsafe extern "C" fn(*mut c_void) -> i32,
    class_get_type: FnClassGetType,
    type_get_object: FnTypeGetObject,
}

struct Prop {
    name: String,
    id: i32,
    texture: bool,
}

pub(crate) fn is_texture_property(name: &str) -> bool {
    if name == "_UseOptionMaskMap" {
        return false;
    }
    const EXTRA: [&str; 6] = [
        "_ReflectionMask",
        "_Lut2D",
        "_texMovie",
        "_texMovieMask",
        "_Blurred",
        "_ColorBuffer",
    ];
    name.ends_with("Tex")
        || name.ends_with("Map")
        || name.ends_with("Texture")
        || EXTRA.contains(&name)
}

pub(crate) fn matches_query(query: &str, material: &MaterialDump) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    material.shader.to_lowercase().contains(&q)
        || material.material.to_lowercase().contains(&q)
        || material
            .renderers
            .iter()
            .any(|r| r.to_lowercase().contains(&q))
}

pub(crate) fn shader_histogram(materials: &[MaterialDump]) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for m in materials {
        *counts.entry(m.shader.as_str()).or_default() += 1;
    }
    let mut list: Vec<(String, usize)> =
        counts.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

fn vector_if_nonzero(v: [f32; 4]) -> Option<[f32; 4]> {
    if v.iter().any(|x| *x != 0.0 && x.is_finite()) {
        Some(v)
    } else {
        None
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

unsafe fn array_len(array: *const u8) -> usize {
    if array.is_null() || (array as usize) < 0x10000 {
        return 0;
    }
    std::ptr::read_unaligned(array.add(0x18) as *const usize)
}

unsafe fn array_item(array: *const u8, index: usize) -> *mut c_void {
    std::ptr::read_unaligned(array.add(0x20 + index * 8) as *const *mut c_void)
}

unsafe fn read_f32x4(base: *const u8, offset: usize) -> [f32; 4] {
    let mut out = [0f32; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = finite(std::ptr::read_unaligned(
            base.add(offset + i * 4) as *const f32
        ));
    }
    out
}

fn with_state<R>(f: impl FnOnce(&mut ShaderCapture) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(ShaderCapture::idle))
}

pub(crate) fn shaders_snapshot() -> ShaderCapture {
    with_state(|s| s.clone())
}

fn record_global(id: i32, kind: &'static str, value: [f32; 4]) {
    if let Ok(mut guard) = GLOBALS.try_lock() {
        guard
            .get_or_insert_with(HashMap::new)
            .insert(id, RawGlobal { kind, value });
    }
}

fn armed() -> bool {
    let until = ARMED_UNTIL.load(Ordering::Relaxed);
    until != 0 && now_millis() < until
}

unsafe extern "C" fn set_global_vector_hook(id: i32, value: *const [f32; 4]) {
    if armed() && !value.is_null() {
        let copy = unsafe { std::ptr::read_unaligned(value) };
        let _ = std::panic::catch_unwind(move || record_global(id, "vector", copy.map(finite)));
    }
    let orig = ORIG_SET_VECTOR.load(Ordering::Relaxed);
    if orig != 0 {
        let orig: SetVectorFn = unsafe { std::mem::transmute(orig) };
        unsafe { orig(id, value) };
    }
}

unsafe extern "C" fn set_global_float_hook(id: i32, value: f32) {
    if armed() {
        let _ = std::panic::catch_unwind(move || {
            record_global(id, "float", [finite(value), 0.0, 0.0, 0.0])
        });
    }
    let orig = ORIG_SET_FLOAT.load(Ordering::Relaxed);
    if orig != 0 {
        let orig: SetFloatFn = unsafe { std::mem::transmute(orig) };
        unsafe { orig(id, value) };
    }
}

unsafe fn unity_method_addr(api: &Api, class: &str, method: &str, args: i32) -> Option<usize> {
    for image in UNITY_IMAGES {
        if let Some(addr) = find_method_addr(api, image, "UnityEngine", class, method, args) {
            return Some(addr);
        }
    }
    None
}

unsafe fn hook_unity(api: &Api, method: &str, hook: *mut c_void, slot: &AtomicUsize) -> bool {
    if slot.load(Ordering::Relaxed) != 0 {
        return true;
    }
    let Some(addr) = unity_method_addr(api, "Shader", method, 2) else {
        return false;
    };
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, hook);
    if ret.is_null() {
        debug_log(&format!("Shader.{method} hook FAILED (null)"));
        return true;
    }
    slot.store(ret as usize, Ordering::Relaxed);
    debug_log(&format!("Shader.{method} hooked"));
    true
}

pub(crate) unsafe fn install_shader_hooks(api: &Api) {
    for attempt in 0..10 {
        let ok = [
            hook_unity(
                api,
                "SetGlobalVectorImpl_Injected",
                set_global_vector_hook as *mut c_void,
                &ORIG_SET_VECTOR,
            ),
            hook_unity(
                api,
                "SetGlobalFloatImpl",
                set_global_float_hook as *mut c_void,
                &ORIG_SET_FLOAT,
            ),
        ];
        if ok.iter().all(|v| *v) {
            log_msg(api, "shader global hooks installed");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        if attempt == 9 {
            debug_log("Shader global hooks incomplete after retries");
        }
    }
}

pub(crate) fn shaders_request_capture() -> Result<(), String> {
    let api = unsafe { API }.ok_or_else(|| "plugin not ready (no API yet)".to_owned())?;
    let now = now_millis();
    let proceed = with_state(|s| {
        if s.state == "pending" && now.saturating_sub(s.requested_ms) < 15_000 {
            return false;
        }
        *s = ShaderCapture {
            state: "pending",
            requested_ms: now,
            ..ShaderCapture::idle()
        };
        true
    });
    if !proceed {
        return Err("capture in progress, wait for it to finish".to_owned());
    }
    if let Ok(mut guard) = GLOBALS.lock() {
        *guard = Some(HashMap::new());
    }
    ARMED_UNTIL.store(now + GLOBAL_WINDOW_MS, Ordering::Relaxed);

    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(GLOBAL_WINDOW_MS + 100));
        if let Err(error) = unsafe { schedule_on_main(&api) } {
            fail(error);
        }
    });
    Ok(())
}

unsafe fn schedule_on_main(api: &Api) -> Result<(), String> {
    use super::il2cpp_lookup::lookup;
    let get_main: FnGetMainThread =
        std::mem::transmute_copy(&(lookup(api, "il2cpp_get_main_thread") as usize));
    let schedule: FnSchedule =
        std::mem::transmute_copy(&(lookup(api, "il2cpp_schedule_on_thread") as usize));
    if (get_main as usize) == 0 || (schedule as usize) == 0 {
        return Err("missing il2cpp_get_main_thread / il2cpp_schedule_on_thread".to_owned());
    }
    let thread = get_main();
    if thread.is_null() {
        return Err("could not get the IL2CPP main thread".to_owned());
    }
    schedule(thread, run_capture_on_main);
    Ok(())
}

fn fail(error: String) {
    debug_log(&format!("shader capture failed: {error}"));
    with_state(|s| {
        s.state = "error";
        s.error = Some(error);
    });
}

unsafe extern "C" fn run_capture_on_main() {
    let result = std::panic::catch_unwind(|| unsafe { capture_now() });
    match result {
        Ok(Ok(capture)) => {
            write_capture_file(&capture);
            with_state(|s| *s = capture);
            debug_log("shader capture done");
        }
        Ok(Err(error)) => fail(error),
        Err(_) => fail("panic during the shader capture".to_owned()),
    }
}

fn write_capture_file(capture: &ShaderCapture) {
    if let Ok(text) = serde_json::to_string_pretty(capture) {
        let path = output_path("shaders.json");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }
}

unsafe fn method<T: Copy>(addr: Option<usize>, what: &str) -> Result<T, String> {
    match addr {
        Some(a) if a != 0 => Ok(std::mem::transmute_copy(&a)),
        _ => Err(format!("{what} not found")),
    }
}

unsafe fn class_ptr(
    api: &Api,
    images: &[&str],
    ns: &str,
    name: &str,
) -> Result<*mut c_void, String> {
    for image in images {
        if let Some(class) = resolve_class(api, image, ns, name) {
            return Ok(class);
        }
    }
    Err(format!("class {ns}.{name} not found"))
}

unsafe fn resolve_calls(api: &Api) -> Result<Calls, String> {
    use super::il2cpp_lookup::lookup;
    let object_class = class_ptr(api, &UNITY_IMAGES, "UnityEngine", "Object")?;
    let material_class = class_ptr(api, &UNITY_IMAGES, "UnityEngine", "Material")?;
    let texture_class = class_ptr(api, &UNITY_IMAGES, "UnityEngine", "Texture")?;
    let shader_class = class_ptr(api, &UNITY_IMAGES, "UnityEngine", "Shader")?;
    let renderer_class = class_ptr(api, &UNITY_IMAGES, "UnityEngine", "Renderer")?;
    let manager_class = class_ptr(api, &["umamusume"], "Gallop", "ShaderManager")?;

    let addr = |class: *mut c_void, name: &str, args: i32| -> Option<usize> {
        let a = (api.il2cpp_get_method_addr)(class, c_str(name), args);
        (!a.is_null()).then_some(a as usize)
    };

    let overload_ptr = lookup(api, "il2cpp_get_method_overload_addr");
    if overload_ptr.is_null() {
        return Err("missing il2cpp_get_method_overload_addr".to_owned());
    }
    let overload: FnOverloadAddr = std::mem::transmute(overload_ptr);
    let params = [I4_TYPE];
    let has_prop_addr = overload(material_class, c_str("HasProperty"), params.as_ptr(), 1);
    let has_prop_addr = (!has_prop_addr.is_null()).then_some(has_prop_addr as usize);

    let class_get_type: FnClassGetType = method(
        Some(lookup(api, "il2cpp_class_get_type") as usize),
        "il2cpp_class_get_type",
    )?;
    let type_get_object: FnTypeGetObject = method(
        Some(lookup(api, "il2cpp_type_get_object") as usize),
        "il2cpp_type_get_object",
    )?;
    let _ = renderer_class;

    Ok(Calls {
        find_objects: method(
            addr(object_class, "FindObjectsOfType", 2),
            "Object.FindObjectsOfType(Type,bool)",
        )?,
        shared_materials: method(
            addr(renderer_class, "get_sharedMaterials", 0),
            "Renderer.get_sharedMaterials",
        )?,
        object_name: method(addr(object_class, "get_name", 0), "Object.get_name")?,
        material_shader: method(addr(material_class, "get_shader", 0), "Material.get_shader")?,
        render_queue: method(
            addr(material_class, "get_renderQueue", 0),
            "Material.get_renderQueue",
        )?,
        keywords: method(
            addr(material_class, "get_shaderKeywords", 0),
            "Material.get_shaderKeywords",
        )?,
        has_property: method(has_prop_addr, "Material.HasProperty(int)")?,
        get_float: method(
            addr(material_class, "GetFloatImpl", 1),
            "Material.GetFloatImpl",
        )?,
        get_color: method(
            addr(material_class, "GetColorImpl_Injected", 2),
            "Material.GetColorImpl_Injected",
        )?,
        get_texture: method(
            addr(material_class, "GetTextureImpl", 1),
            "Material.GetTextureImpl",
        )?,
        texture_width: method(addr(texture_class, "get_width", 0), "Texture.get_width")?,
        texture_height: method(addr(texture_class, "get_height", 0), "Texture.get_height")?,
        property_name: method(
            addr(manager_class, "GetPropertyName", 1),
            "ShaderManager.GetPropertyName",
        )?,
        property_to_id: method(addr(shader_class, "PropertyToID", 1), "Shader.PropertyToID")?,
        class_get_type,
        type_get_object,
    })
}

unsafe fn find_all(calls: &Calls, class: *mut c_void) -> *mut c_void {
    let ty = (calls.type_get_object)((calls.class_get_type)(class));
    if ty.is_null() {
        return std::ptr::null_mut();
    }
    (calls.find_objects)(ty, false)
}

unsafe fn name_of(calls: &Calls, object: *mut c_void) -> String {
    if object.is_null() {
        return String::new();
    }
    read_dialog_string((calls.object_name)(object) as *const u8)
}

unsafe fn property_table(calls: &Calls) -> Vec<Prop> {
    let mut table = Vec::new();
    for index in 0..PROPERTY_ID_COUNT {
        let string = (calls.property_name)(index);
        let name = read_dialog_string(string as *const u8);
        if name.is_empty() {
            continue;
        }
        let id = (calls.property_to_id)(string);
        let texture = is_texture_property(&name);
        table.push(Prop { name, id, texture });
    }
    table
}

unsafe fn dump_material(calls: &Calls, props: &[Prop], material: *mut c_void) -> MaterialDump {
    let shader = (calls.material_shader)(material);
    let keyword_array = (calls.keywords)(material) as *const u8;
    let mut keywords = Vec::new();
    for i in 0..array_len(keyword_array).min(MAX_KEYWORDS) {
        let k = read_dialog_string(array_item(keyword_array, i) as *const u8);
        if !k.is_empty() {
            keywords.push(k);
        }
    }
    let mut properties = Vec::new();
    let mut textures = Vec::new();
    for prop in props {
        if (calls.has_property)(material, prop.id) == 0 {
            continue;
        }
        if prop.texture {
            let tex = (calls.get_texture)(material, prop.id);
            textures.push(TextureBinding {
                property: prop.name.clone(),
                texture: name_of(calls, tex),
                width: if tex.is_null() {
                    0
                } else {
                    (calls.texture_width)(tex)
                },
                height: if tex.is_null() {
                    0
                } else {
                    (calls.texture_height)(tex)
                },
            });
        } else {
            let mut color = [0f32; 4];
            (calls.get_color)(material, prop.id, &mut color);
            properties.push(PropertyValue {
                name: prop.name.clone(),
                float: finite((calls.get_float)(material, prop.id)),
                vector: vector_if_nonzero(color.map(finite)),
            });
        }
    }
    MaterialDump {
        material: name_of(calls, material),
        shader: name_of(calls, shader),
        render_queue: (calls.render_queue)(material),
        keywords,
        renderers: Vec::new(),
        properties,
        textures,
    }
}

/// Captures the materials and shaders in use right now.
unsafe fn capture_now() -> Result<ShaderCapture, String> {
    let api = API.ok_or_else(|| "API not ready".to_owned())?;
    let calls = resolve_calls(&api)?;
    let renderer_class = class_ptr(&api, &UNITY_IMAGES, "UnityEngine", "Renderer")?;
    let props = property_table(&calls);

    let renderers = find_all(&calls, renderer_class) as *const u8;
    let renderer_count = array_len(renderers);
    let mut by_ptr: HashMap<usize, usize> = HashMap::new();
    let mut materials: Vec<MaterialDump> = Vec::new();
    let mut truncated = false;

    for r in 0..renderer_count {
        let renderer = array_item(renderers, r);
        if renderer.is_null() {
            continue;
        }
        let renderer_name = name_of(&calls, renderer);
        let list = (calls.shared_materials)(renderer) as *const u8;
        for m in 0..array_len(list) {
            let material = array_item(list, m);
            if material.is_null() {
                continue;
            }
            if let Some(&index) = by_ptr.get(&(material as usize)) {
                let names = &mut materials[index].renderers;
                if !names.contains(&renderer_name) && names.len() < 16 {
                    names.push(renderer_name.clone());
                }
                continue;
            }
            if materials.len() >= MAX_MATERIALS {
                truncated = true;
                continue;
            }
            let mut dump = dump_material(&calls, &props, material);
            dump.renderers.push(renderer_name.clone());
            by_ptr.insert(material as usize, materials.len());
            materials.push(dump);
        }
    }

    let mut name_by_id: HashMap<i32, String> =
        props.iter().map(|p| (p.id, p.name.clone())).collect();
    let mut lights = Vec::new();
    if let Ok(light_class) = class_ptr(&api, &["umamusume"], "Gallop", "GlobalShaderLightParameter")
    {
        let objects = find_all(&calls, light_class) as *const u8;
        for i in 0..array_len(objects).min(16) {
            let obj = array_item(objects, i) as *const u8;
            if obj.is_null() {
                continue;
            }
            let read_name = |offset: usize| -> String {
                read_dialog_string(std::ptr::read_unaligned(obj.add(offset) as *const *const u8))
            };
            let vector_name = read_name(OFF_LIGHT_VECTOR_NAME);
            let color_name = read_name(OFF_LIGHT_COLOR_NAME);
            for name in [&vector_name, &color_name] {
                if name.is_empty() {
                    continue;
                }

                let offset = if name == &vector_name {
                    OFF_LIGHT_VECTOR_NAME
                } else {
                    OFF_LIGHT_COLOR_NAME
                };
                let string = std::ptr::read_unaligned(obj.add(offset) as *const *mut c_void);
                name_by_id.insert((calls.property_to_id)(string), name.clone());
            }
            lights.push(LightParameter {
                vector_name,
                color_name,
                direction: read_f32x4(obj, OFF_LIGHT_DIRECTION),
                color: read_f32x4(obj, OFF_LIGHT_COLOR),
                light_exists: std::ptr::read_unaligned(obj.add(OFF_LIGHT_EXISTS)) != 0,
            });
        }
    }

    let mut globals: Vec<GlobalValue> = GLOBALS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|map| {
            map.iter()
                .map(|(id, raw)| GlobalValue {
                    name: name_by_id.get(id).cloned(),
                    id: *id,
                    kind: raw.kind,
                    value: raw.value,
                })
                .collect()
        })
        .unwrap_or_default();

    globals.sort_by(|a, b| {
        b.name
            .is_some()
            .cmp(&a.name.is_some())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(ShaderCapture {
        state: "done",
        error: None,
        requested_ms: with_state(|s| s.requested_ms),
        captured_ms: now_millis(),
        renderer_count,
        truncated,
        materials,
        globals,
        lights,
    })
}

#[cfg(test)]
mod tests;
