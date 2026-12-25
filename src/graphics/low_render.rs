use std::ffi::{c_void, CString};
use std::sync::Mutex;

use crate::telemetry::{debug_log, il2cpp_lookup, resolve_class, Api};

const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];
const GAME_IMAGES: [&str; 2] = ["umamusume", "umamusume.dll"];
const UI_FIELDS: [&str; 5] = [
    "_uiCamera",
    "_bgCamera",
    "_noImageEffectUICamera",
    "_loadingMiniCharaCamera",
    "_uiToFrameBufferBlitCamera",
];

pub(crate) const UI_ONLY_MASK: u32 = (1 << 5) | (1 << 17) | (1 << 20) | (1 << 21) | (1 << 22) | (1 << 24);

pub(crate) const PORTRAIT_MASK: u32 = 1 << 15;

static FNS: Mutex<Option<Option<Fns>>> = Mutex::new(None);
static STATE: Mutex<State> = Mutex::new(State { disabled: Vec::new(), fps: FpsMeter { from: None, value: None }, logged: Vec::new() });
static UI_LOOKUP: Mutex<Option<Option<UiLookup>>> = Mutex::new(None);

type StaticObjFn = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type StaticI32Fn = unsafe extern "C" fn(*const c_void) -> i32;
type I32Fn = unsafe extern "C" fn(*mut c_void, *const c_void) -> i32;
type ObjFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;
type SetBoolFn = unsafe extern "C" fn(*mut c_void, bool, *const c_void);
type AliveFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> bool;
type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FieldFromNameFn = unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void;
type FieldOffsetFn = unsafe extern "C" fn(*mut c_void) -> usize;
type GcNewFn = unsafe extern "C" fn(*mut c_void, bool) -> u32;
type GcTargetFn = unsafe extern "C" fn(u32) -> *mut c_void;
type GcFreeFn = unsafe extern "C" fn(u32);

#[derive(Clone, Copy)]
struct Fns {
    all_cameras: StaticObjFn,
    culling_mask: I32Fn,
    set_enabled: SetBoolFn,
    alive: AliveFn,
    frame_count: Option<StaticI32Fn>,
    name: Option<ObjFn>,
    gc_new: GcNewFn,
    gc_target: GcTargetFn,
    gc_free: GcFreeFn,
}

struct State {
    disabled: Vec<u32>,
    fps: FpsMeter,
    logged: Vec<String>,
}

struct FpsMeter {
    from: Option<(std::time::Instant, i32)>,
    value: Option<f32>,
}

impl FpsMeter {
    fn measure(&mut self, now: std::time::Instant, frame: i32) -> Option<f32> {
        match self.from {
            Some((t, n)) if frame >= n => {
                let secs = now.duration_since(t).as_secs_f32();
                if secs > 0.05 {
                    self.value = Some((frame - n) as f32 / secs);
                    self.from = Some((now, frame));
                }
            }
            _ => self.from = Some((now, frame)),
        }
        self.value
    }
}

#[derive(Clone, Copy)]
struct UiLookup {
    class: usize,
    singleton: SingletonFn,
    offsets: [Option<usize>; 5],
}

pub(crate) fn should_hide(mask: u32, keep_portraits: bool) -> bool {
    let keep = if keep_portraits { UI_ONLY_MASK | PORTRAIT_MASK } else { UI_ONLY_MASK };
    mask & !keep != 0
}

fn decide(on: bool, keep_portraits: bool, is_ui_camera: bool, mask: u32) -> bool {
    on && !is_ui_camera && should_hide(mask, keep_portraits)
}

unsafe fn il2cpp_string(s: *mut c_void) -> String {
    if s.is_null() {
        return String::new();
    }
    let len = *((s as *const u8).add(0x10) as *const i32);
    if len <= 0 || len > 512 {
        return String::new();
    }
    String::from_utf16_lossy(std::slice::from_raw_parts((s as *const u8).add(0x14) as *const u16, len as usize))
}

unsafe fn method(api: &Api, class: *mut c_void, name: &str, args: i32) -> usize {
    let Ok(name_c) = CString::new(name) else { return 0 };
    (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args) as usize
}

unsafe fn resolve(api: &Api) -> Option<Fns> {
    let unity = |name| UNITY_IMAGES.iter().find_map(|img| resolve_class(api, img, "UnityEngine", name));
    let nz = |v: usize, what: &str| {
        if v == 0 {
            debug_log(&format!("[render] low render: {what} not found"));
            None
        } else {
            Some(v)
        }
    };
    let camera = unity("Camera")?;
    let behaviour = unity("Behaviour")?;
    let object = unity("Object")?;
    let time = unity("Time");
    let all = nz(method(api, camera, "get_allCameras", 0), "Camera.get_allCameras")?;
    let mask = nz(method(api, camera, "get_cullingMask", 0), "Camera.get_cullingMask")?;
    let set_enabled = nz(method(api, behaviour, "set_enabled", 1), "Behaviour.set_enabled")?;
    let alive = nz(method(api, object, "op_Implicit", 1), "Object.op_Implicit")?;
    let frame = time.map(|t| method(api, t, "get_frameCount", 0)).unwrap_or(0);
    let name = method(api, object, "get_name", 0);
    let gc_new = il2cpp_lookup(api, "il2cpp_gchandle_new");
    let gc_target = il2cpp_lookup(api, "il2cpp_gchandle_get_target");
    let gc_free = il2cpp_lookup(api, "il2cpp_gchandle_free");
    if gc_new.is_null() || gc_target.is_null() || gc_free.is_null() {
        debug_log("[render] low render: il2cpp_gchandle_* not found");
        return None;
    }
    Some(Fns {
        all_cameras: std::mem::transmute(all),
        culling_mask: std::mem::transmute(mask),
        set_enabled: std::mem::transmute(set_enabled),
        alive: std::mem::transmute(alive),
        frame_count: (frame != 0).then(|| std::mem::transmute::<usize, StaticI32Fn>(frame)),
        name: (name != 0).then(|| std::mem::transmute::<usize, ObjFn>(name)),
        gc_new: std::mem::transmute(gc_new),
        gc_target: std::mem::transmute(gc_target),
        gc_free: std::mem::transmute(gc_free),
    })
}

unsafe fn ui_lookup(api: &Api) -> Option<UiLookup> {
    let class = GAME_IMAGES.iter().find_map(|img| resolve_class(api, img, "Gallop", "UIManager"))?;
    let singleton = il2cpp_lookup(api, "il2cpp_get_singleton_like_instance");
    let from_name = il2cpp_lookup(api, "il2cpp_class_get_field_from_name");
    let offset = il2cpp_lookup(api, "il2cpp_field_get_offset");
    if singleton.is_null() || from_name.is_null() || offset.is_null() {
        return None;
    }
    let from_name: FieldFromNameFn = std::mem::transmute(from_name);
    let offset: FieldOffsetFn = std::mem::transmute(offset);
    let mut offsets = [None; 5];
    for (slot, field) in offsets.iter_mut().zip(UI_FIELDS) {
        let Ok(name) = CString::new(field) else { continue };
        let info = from_name(class, name.as_ptr());
        if !info.is_null() {
            *slot = Some(offset(info));
        }
    }
    Some(UiLookup { class: class as usize, singleton: std::mem::transmute(singleton), offsets })
}

pub(crate) unsafe fn ui_cameras(api: &Api) -> [usize; 5] {
    let mut out = [0usize; 5];
    let mut guard = UI_LOOKUP.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(ui_lookup(api));
    }
    let Some(Some(ui)) = *guard else { return out };
    let manager = (ui.singleton)(ui.class as *mut c_void);
    if manager.is_null() {
        return out;
    }
    for (slot, off) in out.iter_mut().zip(ui.offsets) {
        if let Some(off) = off {
            *slot = *((manager as *const u8).add(off) as *const usize);
        }
    }
    out
}

unsafe fn target(f: &Fns, handle: u32) -> Option<*mut c_void> {
    let cam = (f.gc_target)(handle);
    (!cam.is_null() && (f.alive)(cam, std::ptr::null())).then_some(cam)
}

/// Turns off new 3D cameras and turns back on those that no longer need it. Returns the number of
/// cameras off and the measured FPS.
pub(crate) unsafe fn tick_on_main(on: bool, keep_portraits: bool) -> (u64, Option<f32>) {
    let api = crate::telemetry::API;
    let Some(api) = api.as_ref() else { return (0, None) };
    let fns = {
        let mut g = FNS.lock().unwrap_or_else(|e| e.into_inner());
        *g.get_or_insert_with(|| resolve(api))
    };
    let Some(f) = fns else { return (0, None) };
    let ui = if on { ui_cameras(api) } else { [0; 5] };
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());

    let was = !st.disabled.is_empty();
    let mut kept = Vec::new();
    for h in std::mem::take(&mut st.disabled) {
        match target(&f, h) {
            Some(cam) => {
                let mask = (f.culling_mask)(cam, std::ptr::null()) as u32;
                if decide(on, keep_portraits, ui.contains(&(cam as usize)), mask) {
                    kept.push(h);
                    continue;
                }
                (f.set_enabled)(cam, true, std::ptr::null());
                (f.gc_free)(h);
            }
            None => (f.gc_free)(h),
        }
    }
    st.disabled = kept;

    if on {
        let arr = (f.all_cameras)(std::ptr::null());
        if !arr.is_null() {
            let len = *((arr as *const u8).add(0x18) as *const usize);
            let items = (arr as *const u8).add(0x20) as *const *mut c_void;
            for i in 0..len.min(256) {
                let cam = *items.add(i);
                if cam.is_null() || ui.contains(&(cam as usize)) {
                    continue;
                }
                let mask = (f.culling_mask)(cam, std::ptr::null()) as u32;
                if !decide(true, keep_portraits, false, mask) {
                    continue;
                }
                (f.set_enabled)(cam, false, std::ptr::null());
                st.disabled.push((f.gc_new)(cam, false));
                if cfg!(feature = "debug-api") {
                    if let Some(name_fn) = f.name {
                        let name = il2cpp_string(name_fn(cam, std::ptr::null()));
                        if st.logged.len() < 200 && !st.logged.contains(&name) {
                            debug_log(&format!("[render] disabled camera '{name}' mask=0x{mask:08x}"));
                            st.logged.push(name);
                        }
                    }
                }
            }
        }
    }
    if was != !st.disabled.is_empty() {
        debug_log(if was { "[render] low render: all cameras restored" } else { "[render] low render: cameras disabled" });
    }

    let fps = f.frame_count.and_then(|fc| st.fps.measure(std::time::Instant::now(), fc(std::ptr::null())));
    (st.disabled.len() as u64, fps)
}

#[cfg(feature = "debug-api")]
pub(crate) fn hook_calls() -> serde_json::Value {
    serde_json::json!({ "disabled_cameras": STATE.lock().map(|s| s.disabled.len()).unwrap_or(0) })
}

pub(crate) fn active() -> bool {
    STATE.lock().map(|s| !s.disabled.is_empty()).unwrap_or(true)
}

#[cfg(test)]
mod tests;
