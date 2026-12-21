//! Debug: read-only list of the game's active cameras.

use std::ffi::{c_void, CString};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::telemetry::{debug_log, il2cpp_lookup, now_millis, output_path, resolve_class, Api};

const FILE_NAME: &str = "render_cameras.json";
const POLL: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(1500);
const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];
const GAME_IMAGES: [&str; 2] = ["umamusume", "umamusume.dll"];

const UI_FIELDS: [(&str, &str); 5] = [
    ("_uiCamera", "ui"),
    ("_bgCamera", "bg"),
    ("_noImageEffectUICamera", "ui_no_image_effect"),
    ("_loadingMiniCharaCamera", "loading_mini_chara"),
    ("_uiToFrameBufferBlitCamera", "ui_blit"),
];

const PATH_DEPTH: usize = 4;

static CALLS: Mutex<Option<Option<Calls>>> = Mutex::new(None);
static RECORD: Mutex<Option<Map<String, Value>>> = Mutex::new(None);

type StaticObjFn = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type ObjFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;
type F32Fn = unsafe extern "C" fn(*mut c_void, *const c_void) -> f32;
type I32Fn = unsafe extern "C" fn(*mut c_void, *const c_void) -> i32;
type BoolFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> bool;
type LayerNameFn = unsafe extern "C" fn(i32, *const c_void) -> *mut c_void;
type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FieldFromNameFn = unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void;
type FieldOffsetFn = unsafe extern "C" fn(*mut c_void) -> usize;

#[derive(Clone, Copy)]
struct Calls {
    all_cameras: StaticObjFn,
    depth: F32Fn,
    culling_mask: I32Fn,
    clear_flags: Option<I32Fn>,
    target_texture: Option<ObjFn>,
    enabled: Option<BoolFn>,
    name: ObjFn,
    transform: Option<ObjFn>,
    parent: Option<ObjFn>,
    layer_to_name: Option<LayerNameFn>,
    ui_manager: Option<(usize, SingletonFn)>,

    ui_offsets: [Option<usize>; 5],
}

unsafe fn method<T: Copy>(api: &Api, class: *mut c_void, name: &str, args: i32) -> Option<T> {
    let name_c = CString::new(name).ok()?;
    let p = (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args);
    (!p.is_null()).then(|| std::mem::transmute_copy(&p))
}

unsafe fn unity_class(api: &Api, name: &str) -> Option<*mut c_void> {
    UNITY_IMAGES.iter().find_map(|img| resolve_class(api, img, "UnityEngine", name))
}

unsafe fn resolve(api: &Api) -> Option<Calls> {
    let camera = unity_class(api, "Camera")?;
    let behaviour = unity_class(api, "Behaviour");
    let object = unity_class(api, "Object")?;
    let component = unity_class(api, "Component");
    let transform = unity_class(api, "Transform");
    let layer_mask = unity_class(api, "LayerMask");
    let ui_class = GAME_IMAGES.iter().find_map(|img| resolve_class(api, img, "Gallop", "UIManager"));
    let singleton = il2cpp_lookup(api, "il2cpp_get_singleton_like_instance");
    let field_from_name = il2cpp_lookup(api, "il2cpp_class_get_field_from_name");
    let field_offset = il2cpp_lookup(api, "il2cpp_field_get_offset");
    let mut ui_offsets = [None; 5];
    if let Some(class) = ui_class {
        if !field_from_name.is_null() && !field_offset.is_null() {
            let from_name: FieldFromNameFn = std::mem::transmute(field_from_name);
            let offset: FieldOffsetFn = std::mem::transmute(field_offset);
            for (slot, (field, _)) in ui_offsets.iter_mut().zip(UI_FIELDS) {
                let Ok(name) = CString::new(field) else { continue };
                let info = from_name(class, name.as_ptr());
                if !info.is_null() {
                    *slot = Some(offset(info));
                }
            }
        }
    }
    Some(Calls {
        all_cameras: method(api, camera, "get_allCameras", 0)?,
        depth: method(api, camera, "get_depth", 0)?,
        culling_mask: method(api, camera, "get_cullingMask", 0)?,
        clear_flags: method(api, camera, "get_clearFlags", 0),
        target_texture: method(api, camera, "get_targetTexture", 0),
        enabled: behaviour.and_then(|b| method(api, b, "get_isActiveAndEnabled", 0)),
        name: method(api, object, "get_name", 0)?,
        transform: component.and_then(|c| method(api, c, "get_transform", 0)),
        parent: transform.and_then(|t| method(api, t, "get_parent", 0)),
        layer_to_name: layer_mask.and_then(|l| method(api, l, "LayerToName", 1)),
        ui_manager: match (ui_class, singleton.is_null()) {
            (Some(class), false) => Some((class as usize, std::mem::transmute::<*mut c_void, SingletonFn>(singleton))),
            _ => None,
        },
        ui_offsets,
    })
}

fn calls() -> Option<Calls> {
    let mut guard = CALLS.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let api = unsafe { crate::telemetry::API }?;
        *guard = Some(unsafe { resolve(&api) });
        if guard.as_ref().is_some_and(Option::is_none) {
            debug_log("[render] Camera API not found");
        }
    }
    (*guard)?
}

unsafe fn il2cpp_string(s: *mut c_void) -> String {
    if s.is_null() {
        return String::new();
    }
    let len = *((s as *const u8).add(0x10) as *const i32);
    if len <= 0 || len > 4096 {
        return String::new();
    }
    let chars = std::slice::from_raw_parts((s as *const u8).add(0x14) as *const u16, len as usize);
    String::from_utf16_lossy(chars)
}

unsafe fn object_name(c: &Calls, obj: *mut c_void) -> String {
    if obj.is_null() {
        String::new()
    } else {
        il2cpp_string((c.name)(obj, std::ptr::null()))
    }
}

unsafe fn layer_names(c: &Calls, mask: i32) -> Vec<String> {
    (0..32)
        .filter(|bit| mask as u32 & (1u32 << bit) != 0)
        .map(|bit| {
            let name = c.layer_to_name.map(|f| il2cpp_string(f(bit, std::ptr::null()))).unwrap_or_default();
            if name.is_empty() { format!("#{bit}") } else { name }
        })
        .collect()
}

/// Lists the active cameras. Main thread only.
unsafe fn snapshot_on_main() -> Result<Value, String> {
    let c = calls().ok_or("Camera API not found")?;
    let mut roles: Vec<(usize, &str)> = Vec::new();
    if let Some((class, singleton)) = c.ui_manager {
        let ui = singleton(class as *mut c_void);
        if !ui.is_null() {
            for (offset, (_, role)) in c.ui_offsets.iter().zip(UI_FIELDS) {
                if let Some(offset) = offset {
                    let cam = *((ui as *const u8).add(*offset) as *const *mut c_void);
                    if !cam.is_null() {
                        roles.push((cam as usize, role));
                    }
                }
            }
        }
    }
    let array = (c.all_cameras)(std::ptr::null());
    if array.is_null() {
        return Ok(json!([]));
    }
    let count = *((array as *const u8).add(0x18) as *const usize);
    let items = (array as *const u8).add(0x20) as *const *mut c_void;
    let mut out = Vec::new();
    for i in 0..count.min(256) {
        let cam = *items.add(i);
        if cam.is_null() {
            continue;
        }
        let mask = (c.culling_mask)(cam, std::ptr::null());
        let mut path = Vec::new();
        if let (Some(get_transform), Some(get_parent)) = (c.transform, c.parent) {
            let mut t = get_transform(cam, std::ptr::null());
            for _ in 0..PATH_DEPTH {
                if t.is_null() {
                    break;
                }
                t = get_parent(t, std::ptr::null());
                if !t.is_null() {
                    path.push(object_name(&c, t));
                }
            }
        }
        path.reverse();
        let texture = c.target_texture.map_or(std::ptr::null_mut(), |f| f(cam, std::ptr::null()));
        out.push(json!({
            "name": object_name(&c, cam),
            "path": path.join("/"),
            "role": roles.iter().find(|(p, _)| *p == cam as usize).map(|(_, r)| *r),
            "depth": (c.depth)(cam, std::ptr::null()),
            "enabled": c.enabled.map(|f| f(cam, std::ptr::null())),
            "clear_flags": c.clear_flags.map(|f| f(cam, std::ptr::null())),
            "culling_mask": format!("0x{:08x}", mask as u32),
            "layers": layer_names(&c, mask),
            "target_texture": (!texture.is_null()).then(|| object_name(&c, texture)),
        }));
    }
    out.sort_by(|a, b| {
        let d = |v: &Value| v["depth"].as_f64().unwrap_or(0.0);
        d(a).partial_cmp(&d(b)).unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(Value::Array(out))
}

fn view_key(scene: i32, view: i32) -> String {
    format!("{scene}:{view}")
}

fn camera_sig(cam: &Value) -> String {
    format!("{}|{}|{}|{}|{}", cam["name"], cam["path"], cam["role"], cam["culling_mask"], cam["target_texture"])
}

pub(crate) fn merge_record(record: &mut Map<String, Value>, scene: i32, view: i32, cameras: &[Value], at: u64) {
    let entry = record
        .entry(view_key(scene, view))
        .or_insert_with(|| json!({ "scene_id": scene, "view_id": view, "first_seen": at, "seen": 0, "cameras": [] }));
    entry["seen"] = json!(entry["seen"].as_u64().unwrap_or(0) + 1);
    entry["last_seen"] = json!(at);
    let list = entry["cameras"].as_array_mut().expect("cameras array");
    for cam in cameras {
        if !list.iter().any(|old| camera_sig(old) == camera_sig(cam)) {
            list.push(cam.clone());
        }
    }
}

fn load_record() -> Map<String, Value> {
    std::fs::read_to_string(output_path(FILE_NAME))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("views").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn with_record<T>(f: impl FnOnce(&mut Map<String, Value>) -> T) -> T {
    let mut guard = RECORD.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(load_record))
}

fn save(record: &Map<String, Value>) {
    let path = output_path(FILE_NAME);
    let body = json!({ "version": 1, "views": record });
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, serde_json::to_vec_pretty(&body).unwrap_or_default()) {
        debug_log(&format!("[render] write {} failed: {e}", path.display()));
    }
}

fn view_now() -> Option<(i32, i32)> {
    crate::runtime::run_on_main(|| unsafe { crate::screen::scene_view_ids() }, 2000).ok().flatten()
}

fn snapshot() -> Result<Value, String> {
    crate::runtime::run_on_main(|| unsafe { snapshot_on_main() }, 3000)?
}

pub(crate) fn cameras_json() -> Value {
    let view = view_now();
    let now = match snapshot() {
        Ok(list) => {
            if let (Some((scene, view)), Some(cams)) = (view, list.as_array()) {
                with_record(|r| {
                    merge_record(r, scene, view, cams, now_millis());
                    save(r);
                });
            }
            json!({ "scene_id": view.map(|v| v.0), "view_id": view.map(|v| v.1), "cameras": list })
        }
        Err(e) => json!({ "error": e }),
    };
    json!({ "now": now, "file": output_path(FILE_NAME), "views": with_record(|r| Value::Object(r.clone())) })
}

pub(crate) fn start_recorder() {
    let spawned = std::thread::Builder::new().name("agnes-render-cameras".into()).spawn(|| {
        let mut last: Option<(i32, i32)> = None;
        loop {
            if crate::runtime::is_shutting_down() {
                return;
            }
            std::thread::sleep(POLL);
            let Some(view) = view_now() else { continue };
            if Some(view) == last {
                continue;
            }
            std::thread::sleep(SETTLE);
            if view_now() != Some(view) {
                continue;
            }
            last = Some(view);
            match snapshot() {
                Ok(list) => {
                    let cams = list.as_array().cloned().unwrap_or_default();
                    debug_log(&format!("[render] view {}:{}: {} camera(s)", view.0, view.1, cams.len()));
                    with_record(|r| {
                        merge_record(r, view.0, view.1, &cams, now_millis());
                        save(r);
                    });
                }
                Err(e) => debug_log(&format!("[render] camera snapshot failed: {e}")),
            }
        }
    });
    if let Err(e) = spawned {
        debug_log(&format!("[render] recorder thread failed: {e}"));
    }
}

#[cfg(test)]
mod tests;
