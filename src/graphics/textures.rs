//! Skip character textures (Hollow stage 2).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::telemetry::{debug_log, find_method_addr, il2cpp_lookup, resolve_class, Api};

const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];
const GAME_IMAGES: [&str; 2] = ["umamusume", "umamusume.dll"];

static EFFECTIVE: AtomicBool = AtomicBool::new(false);
static ORIG_LOAD: AtomicUsize = AtomicUsize::new(0);

static WHITE: AtomicUsize = AtomicUsize::new(0);
static ALIVE: AtomicUsize = AtomicUsize::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static HOOK_TRIED: AtomicBool = AtomicBool::new(false);
static WHITE_LOST_LOGGED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State { fns: None, was_changing: false });

type LoadFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const c_void) -> *mut c_void;
type StaticObjFn = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type AliveFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> bool;
type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FieldFromNameFn = unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void;
type FieldOffsetFn = unsafe extern "C" fn(*mut c_void) -> usize;
type GcNewFn = unsafe extern "C" fn(*mut c_void, bool) -> u32;

#[derive(Clone, Copy)]
struct Fns {
    scene_class: usize,
    singleton: SingletonFn,

    run_change_scene: usize,
}

struct State {
    fns: Option<Option<Fns>>,

    was_changing: bool,
}

unsafe extern "C" fn load_texture(path: *mut c_void, info: *mut c_void, handle: *mut c_void, method: *const c_void) -> *mut c_void {
    if EFFECTIVE.load(Ordering::Relaxed) {
        let white = WHITE.load(Ordering::Relaxed);
        let alive = ALIVE.load(Ordering::Relaxed);
        if white != 0 && alive != 0 {
            if std::mem::transmute::<usize, AliveFn>(alive)(white as *mut c_void, std::ptr::null()) {
                SKIPPED.fetch_add(1, Ordering::Relaxed);
                return white as *mut c_void;
            }
            if !WHITE_LOST_LOGGED.swap(true, Ordering::Relaxed) {
                debug_log("[textures] white texture was destroyed, loading real textures again");
            }
        }
    }
    let orig = ORIG_LOAD.load(Ordering::Acquire);
    if orig == 0 {
        return std::ptr::null_mut();
    }
    std::mem::transmute::<usize, LoadFn>(orig)(path, info, handle, method)
}

unsafe fn method(api: &Api, class: *mut c_void, name: &str, args: i32) -> usize {
    let Ok(name_c) = std::ffi::CString::new(name) else { return 0 };
    (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args) as usize
}

unsafe fn install(api: &Api) {
    let unity = |name| UNITY_IMAGES.iter().find_map(|img| resolve_class(api, img, "UnityEngine", name));
    let (Some(texture2d), Some(object)) = (unity("Texture2D"), unity("Object")) else {
        debug_log("[textures] Texture2D / Object not found, textures left on");
        return;
    };
    let get_white = method(api, texture2d, "get_whiteTexture", 0);
    let alive = method(api, object, "op_Implicit", 1);
    let gc_new = il2cpp_lookup(api, "il2cpp_gchandle_new");
    if get_white == 0 || alive == 0 || gc_new.is_null() {
        debug_log("[textures] whiteTexture / op_Implicit / gchandle not found, textures left on");
        return;
    }
    let white = std::mem::transmute::<usize, StaticObjFn>(get_white)(std::ptr::null());
    if white.is_null() {
        debug_log("[textures] Texture2D.whiteTexture is null, textures left on");
        return;
    }

    std::mem::transmute::<*mut c_void, GcNewFn>(gc_new)(white, false);
    ALIVE.store(alive, Ordering::Relaxed);
    WHITE.store(white as usize, Ordering::Relaxed);
    let Some(addr) = GAME_IMAGES
        .iter()
        .find_map(|img| find_method_addr(api, img, "Gallop", "ModelLoader", "LoadTextureWithException", 3))
    else {
        debug_log("[textures] ModelLoader.LoadTextureWithException not found, textures left on");
        return;
    };
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, load_texture as *mut c_void);
    if ret.is_null() {
        debug_log("[textures] LoadTextureWithException hook FAILED");
        return;
    }
    ORIG_LOAD.store(ret as usize, Ordering::Release);
    debug_log(&format!("[textures] ModelLoader.LoadTextureWithException hooked at 0x{addr:x}"));
}

unsafe fn resolve(api: &Api) -> Option<Fns> {
    let class = GAME_IMAGES.iter().find_map(|img| resolve_class(api, img, "Gallop", "SceneManager"))?;
    let singleton = il2cpp_lookup(api, "il2cpp_get_singleton_like_instance");
    let from_name = il2cpp_lookup(api, "il2cpp_class_get_field_from_name");
    let offset = il2cpp_lookup(api, "il2cpp_field_get_offset");
    if singleton.is_null() || from_name.is_null() || offset.is_null() {
        return None;
    }
    let field = std::mem::transmute::<*mut c_void, FieldFromNameFn>(from_name)(class, c"<IsRunChangeScene>k__BackingField".as_ptr());
    if field.is_null() {
        debug_log("[textures] SceneManager.IsRunChangeScene not found");
        return None;
    }
    Some(Fns {
        scene_class: class as usize,
        singleton: std::mem::transmute(singleton),
        run_change_scene: std::mem::transmute::<*mut c_void, FieldOffsetFn>(offset)(field),
    })
}

pub(crate) fn latch(effective: bool, wanted: bool, changing: bool, was_changing: bool) -> bool {
    if changing && !was_changing {
        wanted
    } else {
        effective
    }
}

pub(crate) unsafe fn tick_on_main(wanted: bool) -> (bool, u64) {
    let skipped = SKIPPED.load(Ordering::Relaxed);
    if !wanted && !EFFECTIVE.load(Ordering::Relaxed) {
        return (false, skipped);
    }
    let api = crate::telemetry::API;
    let Some(api) = api.as_ref() else { return (false, skipped) };
    if wanted && !HOOK_TRIED.swap(true, Ordering::AcqRel) {
        install(api);
    }
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if st.fns.is_none() {
        st.fns = Some(resolve(api));
    }
    let Some(Some(f)) = st.fns else { return (EFFECTIVE.load(Ordering::Relaxed), skipped) };
    let manager = (f.singleton)(f.scene_class as *mut c_void);
    let changing = !manager.is_null() && *((manager as *const u8).add(f.run_change_scene)) != 0;
    let before = EFFECTIVE.load(Ordering::Relaxed);
    let hooked = ORIG_LOAD.load(Ordering::Relaxed) != 0;
    let now = latch(before, wanted && hooked, changing, st.was_changing);
    st.was_changing = changing;
    if now != before {
        EFFECTIVE.store(now, Ordering::Relaxed);
        debug_log(if now {
            "[textures] scene change: character textures skipped from now on"
        } else {
            "[textures] scene change: character textures load again"
        });
    }
    (now, skipped)
}

pub(crate) fn active() -> bool {
    EFFECTIVE.load(Ordering::Relaxed)
}

#[cfg(feature = "debug-api")]
pub(crate) fn stats() -> serde_json::Value {
    serde_json::json!({
        "effective": EFFECTIVE.load(Ordering::Relaxed),
        "hooked": ORIG_LOAD.load(Ordering::Relaxed) != 0,
        "skipped_textures": SKIPPED.load(Ordering::Relaxed),
    })
}

#[cfg(test)]
mod tests;
