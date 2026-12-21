//! Hollow 3D models (Low render mode): strips character models down to nothing.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::telemetry::{debug_log, find_method_addr, il2cpp_lookup, resolve_class, Api};

const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];
const ANIMATION_IMAGES: [&str; 2] = ["UnityEngine.AnimationModule", "UnityEngine.AnimationModule.dll"];
const GAME_IMAGES: [&str; 2] = ["umamusume", "umamusume.dll"];

const CULL_UPDATE_TRANSFORMS: i32 = 1;

const MAX_ITEMS: usize = 512;

pub(crate) const VISUAL_COMPONENTS: [&str; 27] = [
    "EyeHighlightController",
    "EyeReflection",
    "EyeReflectionController",
    "EyeBlinkController",
    "EyeTraceController",
    "FaceShadowController",
    "FacePartsScaleController",
    "CheekController",
    "TearController",
    "GallopSweatController",
    "FootSmokeController",
    "RaceFootSmokeController",
    "TrainingFootSmokeController",
    "BreathSmokeController",
    "EmissiveScroll",
    "EmissiveScrollBg",
    "EmissiveScrollProp",
    "DirtController",
    "MangameController",
    "ShadowController",
    "RaceShadowController",
    "RaceRealtimeShadowController",
    "TrainingShadowController",
    "AfterGrowController",
    "LipSync",
    "MiniLipSync",
    "LipSyncMouthSet",
];

static CYSPRING_OFF: AtomicBool = AtomicBool::new(false);
static ORIG_BEGIN: AtomicUsize = AtomicUsize::new(0);
static ORIG_END: AtomicUsize = AtomicUsize::new(0);

static SKIPPED: Mutex<Option<HashSet<usize>>> = Mutex::new(None);
static SKIPS: AtomicU64 = AtomicU64::new(0);
static HOOK_TRIED: AtomicBool = AtomicBool::new(false);
static FNS: Mutex<Option<Option<Fns>>> = Mutex::new(None);
static STATE: Mutex<Option<State>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);

type BeginFn = unsafe extern "C" fn(*mut c_void, f32, bool, *const c_void);
type EndFn = unsafe extern "C" fn(*mut c_void, *const c_void);
type BoolFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> bool;
type SetBoolFn = unsafe extern "C" fn(*mut c_void, bool, *const c_void);
type I32Fn = unsafe extern "C" fn(*mut c_void, *const c_void) -> i32;
type SetI32Fn = unsafe extern "C" fn(*mut c_void, i32, *const c_void);
type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetClassFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ClassNameFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type ParentFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FieldFromNameFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type FieldOffsetFn = unsafe extern "C" fn(*mut c_void) -> usize;
type MethodFromNameFn = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *mut c_void;
type InvokeFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut *mut c_void, *mut *mut c_void) -> *mut c_void;
type GcNewFn = unsafe extern "C" fn(*mut c_void, bool) -> u32;
type GcTargetFn = unsafe extern "C" fn(u32) -> *mut c_void;
type GcFreeFn = unsafe extern "C" fn(u32);

#[derive(Clone, Copy)]
struct Fns {
    updater_class: usize,
    singleton: SingletonFn,
    alive: BoolFn,
    renderer_enabled: BoolFn,
    set_renderer_enabled: SetBoolFn,
    culling_mode: Option<I32Fn>,
    set_culling_mode: Option<SetI32Fn>,
    get_class: GetClassFn,
    class_name: ClassNameFn,
    parent: ParentFn,
    field_from_name: FieldFromNameFn,
    field_offset: FieldOffsetFn,
    method_from_name: MethodFromNameFn,
    invoke: InvokeFn,

    gc_weak: GcNewFn,
    gc_target: GcTargetFn,
    gc_free: GcFreeFn,
}

struct Changed {
    renderers: Vec<(u32, u32)>,

    animators: Vec<(u32, i32)>,

    components: Vec<u32>,
}

struct State {
    changed: Changed,

    fields: HashMap<(usize, &'static str), Option<usize>>,

    methods: HashMap<(usize, &'static str, i32), usize>,

    visual: HashMap<usize, bool>,
    models: usize,
    last_log: (usize, usize, usize, usize),
}

impl State {
    fn new() -> Self {
        Self {
            changed: Changed { renderers: Vec::new(), animators: Vec::new(), components: Vec::new() },
            fields: HashMap::new(),
            methods: HashMap::new(),
            visual: HashMap::new(),
            models: 0,
            last_log: (0, 0, 0, 0),
        }
    }

    fn is_empty(&self) -> bool {
        self.changed.renderers.is_empty() && self.changed.animators.is_empty() && self.changed.components.is_empty()
    }

    unsafe fn field_offset(&mut self, f: &Fns, obj: *mut c_void, name: &'static str) -> Option<usize> {
        let class = (f.get_class)(obj) as usize;
        *self.fields.entry((class, name)).or_insert_with(|| {
            let Ok(name_c) = CString::new(name) else { return None };
            let mut k = class as *mut c_void;
            while !k.is_null() {
                let info = (f.field_from_name)(k, name_c.as_ptr());
                if !info.is_null() {
                    return Some((f.field_offset)(info));
                }
                k = (f.parent)(k);
            }
            None
        })
    }

    unsafe fn field_ptr(&mut self, f: &Fns, obj: *mut c_void, name: &'static str) -> *mut c_void {
        if obj.is_null() {
            return std::ptr::null_mut();
        }
        match self.field_offset(f, obj, name) {
            Some(off) => *((obj as *const u8).add(off) as *const *mut c_void),
            None => std::ptr::null_mut(),
        }
    }

    unsafe fn field_bool(&mut self, f: &Fns, obj: *mut c_void, name: &'static str) -> Option<bool> {
        if obj.is_null() {
            return None;
        }
        let off = self.field_offset(f, obj, name)?;
        Some(*((obj as *const u8).add(off)) != 0)
    }

    unsafe fn method_info(&mut self, f: &Fns, obj: *mut c_void, name: &'static str, args: i32) -> usize {
        let class = (f.get_class)(obj) as usize;
        *self.methods.entry((class, name, args)).or_insert_with(|| {
            let Ok(name_c) = CString::new(name) else { return 0 };
            let mut k = class as *mut c_void;
            while !k.is_null() {
                let m = (f.method_from_name)(k, name_c.as_ptr(), args);
                if !m.is_null() {
                    return m as usize;
                }
                k = (f.parent)(k);
            }
            0
        })
    }

    unsafe fn set_bool(&mut self, f: &Fns, obj: *mut c_void, name: &'static str, value: bool) -> bool {
        let m = self.method_info(f, obj, name, 1);
        if m == 0 {
            return false;
        }
        let mut v = value;
        let mut args = [&mut v as *mut bool as *mut c_void];
        let mut exc: *mut c_void = std::ptr::null_mut();
        (f.invoke)(m as *mut c_void, obj, args.as_mut_ptr(), &mut exc);
        exc.is_null()
    }

    unsafe fn is_visual(&mut self, f: &Fns, obj: *mut c_void) -> bool {
        let class = (f.get_class)(obj);
        *self.visual.entry(class as usize).or_insert_with(|| {
            let name = (f.class_name)(class);
            !name.is_null() && is_visual_component(&CStr::from_ptr(name).to_string_lossy())
        })
    }
}

pub(crate) fn is_visual_component(class_name: &str) -> bool {
    VISUAL_COMPONENTS.contains(&class_name)
}

unsafe extern "C" fn begin_simulation(this: *mut c_void, elapsed: f32, use_thread: bool, method: *const c_void) {
    let off = CYSPRING_OFF.load(Ordering::Relaxed);
    {
        let mut g = SKIPPED.lock().unwrap_or_else(|e| e.into_inner());
        let set = g.get_or_insert_with(HashSet::new);
        if off {
            set.insert(this as usize);
        } else {
            set.remove(&(this as usize));
        }
    }
    if off {
        SKIPS.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let orig = ORIG_BEGIN.load(Ordering::Acquire);
    if orig != 0 {
        std::mem::transmute::<usize, BeginFn>(orig)(this, elapsed, use_thread, method);
    }
}

unsafe extern "C" fn end_simulation(this: *mut c_void, method: *const c_void) {
    let skipped = SKIPPED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|s| s.contains(&(this as usize)));
    if skipped {
        return;
    }
    let orig = ORIG_END.load(Ordering::Acquire);
    if orig != 0 {
        std::mem::transmute::<usize, EndFn>(orig)(this, method);
    }
}

unsafe fn install_cyspring(api: &Api) {
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let hooks: [(&str, i32, *mut c_void, &AtomicUsize); 2] = [
        ("BeginSimulation", 2, begin_simulation as *mut c_void, &ORIG_BEGIN),
        ("EndSimulation", 0, end_simulation as *mut c_void, &ORIG_END),
    ];

    let mut addrs = Vec::new();
    for (name, args, _, _) in &hooks {
        match GAME_IMAGES.iter().find_map(|img| find_method_addr(api, img, "Gallop", "CySpringController", name, *args)) {
            Some(addr) => addrs.push(addr),
            None => {
                debug_log(&format!("[hollow] CySpringController.{name} not found, CySpring left on"));
                return;
            }
        }
    }
    let ret_end = (api.interceptor_hook)(interceptor, addrs[1] as *mut c_void, hooks[1].2);
    if ret_end.is_null() {
        debug_log("[hollow] CySpringController.EndSimulation hook FAILED");
        return;
    }
    ORIG_END.store(ret_end as usize, Ordering::Release);
    let ret_begin = (api.interceptor_hook)(interceptor, addrs[0] as *mut c_void, hooks[0].2);
    if ret_begin.is_null() {
        debug_log("[hollow] CySpringController.BeginSimulation hook FAILED (End hook only forwards)");
        return;
    }
    ORIG_BEGIN.store(ret_begin as usize, Ordering::Release);
    debug_log(&format!("[hollow] CySpring hooked: Begin 0x{:x}, End 0x{:x}", addrs[0], addrs[1]));
}

unsafe fn method(api: &Api, class: *mut c_void, name: &str, args: i32) -> usize {
    let Ok(name_c) = CString::new(name) else { return 0 };
    (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args) as usize
}

unsafe fn resolve(api: &Api) -> Option<Fns> {
    let unity = |name| UNITY_IMAGES.iter().find_map(|img| resolve_class(api, img, "UnityEngine", name));
    let Some(updater) = GAME_IMAGES.iter().find_map(|img| resolve_class(api, img, "Gallop", "ModelControllerUpdater")) else {
        debug_log("[hollow] Gallop.ModelControllerUpdater not found");
        return None;
    };
    let object = unity("Object")?;
    let renderer = unity("Renderer")?;
    let animator = ANIMATION_IMAGES.iter().find_map(|img| resolve_class(api, img, "UnityEngine", "Animator"));
    let alive = method(api, object, "op_Implicit", 1);
    let r_get = method(api, renderer, "get_enabled", 0);
    let r_set = method(api, renderer, "set_enabled", 1);
    let (a_get, a_set) = match animator {
        Some(a) => (method(api, a, "get_cullingMode", 0), method(api, a, "set_cullingMode", 1)),
        None => (0, 0),
    };
    if alive == 0 || r_get == 0 || r_set == 0 {
        debug_log("[hollow] Object.op_Implicit / Renderer.enabled not found");
        return None;
    }
    if a_get == 0 || a_set == 0 {
        debug_log("[hollow] Animator.cullingMode not found, animators left as is");
    }
    let sym = |name: &str| {
        let p = il2cpp_lookup(api, name);
        if p.is_null() {
            debug_log(&format!("[hollow] {name} not found"));
            None
        } else {
            Some(p as usize)
        }
    };
    let singleton = sym("il2cpp_get_singleton_like_instance")?;
    let get_class = sym("il2cpp_object_get_class")?;
    let class_name = sym("il2cpp_class_get_name")?;
    let parent = sym("il2cpp_class_get_parent")?;
    let field_from_name = sym("il2cpp_class_get_field_from_name")?;
    let field_offset = sym("il2cpp_field_get_offset")?;
    let method_from_name = sym("il2cpp_class_get_method_from_name")?;
    let invoke = sym("il2cpp_runtime_invoke")?;
    let gc_weak = sym("il2cpp_gchandle_new_weakref")?;
    let gc_target = sym("il2cpp_gchandle_get_target")?;
    let gc_free = sym("il2cpp_gchandle_free")?;
    Some(Fns {
        updater_class: updater as usize,
        singleton: std::mem::transmute(singleton),
        alive: std::mem::transmute(alive),
        renderer_enabled: std::mem::transmute(r_get),
        set_renderer_enabled: std::mem::transmute(r_set),
        culling_mode: (a_get != 0).then(|| std::mem::transmute::<usize, I32Fn>(a_get)),
        set_culling_mode: (a_set != 0).then(|| std::mem::transmute::<usize, SetI32Fn>(a_set)),
        get_class: std::mem::transmute(get_class),
        class_name: std::mem::transmute(class_name),
        parent: std::mem::transmute(parent),
        field_from_name: std::mem::transmute(field_from_name),
        field_offset: std::mem::transmute(field_offset),
        method_from_name: std::mem::transmute(method_from_name),
        invoke: std::mem::transmute(invoke),
        gc_weak: std::mem::transmute(gc_weak),
        gc_target: std::mem::transmute(gc_target),
        gc_free: std::mem::transmute(gc_free),
    })
}

unsafe fn target(f: &Fns, handle: u32) -> Option<*mut c_void> {
    let obj = (f.gc_target)(handle);
    (!obj.is_null() && (f.alive)(obj, std::ptr::null())).then_some(obj)
}

unsafe fn target_plain(f: &Fns, handle: u32) -> Option<*mut c_void> {
    let obj = (f.gc_target)(handle);
    (!obj.is_null()).then_some(obj)
}

unsafe fn array_items(arr: *mut c_void, limit: usize) -> Vec<*mut c_void> {
    if arr.is_null() {
        return Vec::new();
    }
    let len = (*((arr as *const u8).add(0x18) as *const usize)).min(limit).min(MAX_ITEMS);
    let items = (arr as *const u8).add(0x20) as *const *mut c_void;
    (0..len).map(|i| *items.add(i)).filter(|p| !p.is_null()).collect()
}

unsafe fn list_items(list: *mut c_void) -> Vec<*mut c_void> {
    if list.is_null() {
        return Vec::new();
    }
    let items = *((list as *const u8).add(0x10) as *const *mut c_void);
    let size = *((list as *const u8).add(0x18) as *const i32);
    array_items(items, size.max(0) as usize)
}

unsafe fn models(f: &Fns, st: &mut State) -> Vec<*mut c_void> {
    let updater = (f.singleton)(f.updater_class as *mut c_void);
    if updater.is_null() {
        return Vec::new();
    }
    let arr = st.field_ptr(f, updater, "_executeArray");
    array_items(arr, MAX_ITEMS)
}

/// Strips one character model: hides renderers and disables the components that keep updating it.
unsafe fn hollow(f: &Fns, st: &mut State) {
    let tracked_r: HashSet<usize> = st.changed.renderers.iter().filter_map(|(h, _)| target(f, *h)).map(|p| p as usize).collect();
    let tracked_a: HashSet<usize> = st.changed.animators.iter().filter_map(|(h, _)| target(f, *h)).map(|p| p as usize).collect();
    let tracked_c: HashSet<usize> = st.changed.components.iter().filter_map(|h| target_plain(f, *h)).map(|p| p as usize).collect();
    let list = models(f, st);
    st.models = list.len();
    for model in list {
        let holder = st.field_ptr(f, model, "_rendererHolder");
        let renderers = array_items(st.field_ptr(f, holder, "_rendererArray"), MAX_ITEMS);
        for r in renderers {
            if (f.alive)(r, std::ptr::null()) && (f.renderer_enabled)(r, std::ptr::null()) {
                (f.set_renderer_enabled)(r, false, std::ptr::null());
                if !tracked_r.contains(&(r as usize)) {
                    st.changed.renderers.push(((f.gc_weak)(r, false), (f.gc_weak)(holder, false)));
                }
            }
        }

        if let (Some(get), Some(set)) = (f.culling_mode, f.set_culling_mode) {
            let animator = st.field_ptr(f, model, "_animator");
            if !animator.is_null() && (f.alive)(animator, std::ptr::null()) {
                let mode = get(animator, std::ptr::null());
                if mode != CULL_UPDATE_TRANSFORMS {
                    set(animator, CULL_UPDATE_TRANSFORMS, std::ptr::null());
                    if !tracked_a.contains(&(animator as usize)) {
                        st.changed.animators.push(((f.gc_weak)(animator, false), mode));
                    }
                }
            }
        }

        let comps = list_items(st.field_ptr(f, model, "_modelComponentList"));
        for c in comps {
            if !st.is_visual(f, c) {
                continue;
            }
            if st.field_bool(f, c, "_isEnable") == Some(true) && st.set_bool(f, c, "set_IsEnable", false) && !tracked_c.contains(&(c as usize)) {
                st.changed.components.push((f.gc_weak)(c, false));
            }
        }
    }

    let gc_free = f.gc_free;
    st.changed.renderers.retain(|(h, holder)| {
        let keep = target(f, *h).is_some();
        if !keep {
            gc_free(*h);
            gc_free(*holder);
        }
        keep
    });
    st.changed.animators.retain(|(h, _)| {
        let keep = target(f, *h).is_some();
        if !keep {
            gc_free(*h);
        }
        keep
    });
    st.changed.components.retain(|h| {
        let keep = target_plain(f, *h).is_some();
        if !keep {
            gc_free(*h);
        }
        keep
    });
}

unsafe fn restore(f: &Fns, st: &mut State) {
    for (h, holder) in std::mem::take(&mut st.changed.renderers) {
        if let (Some(r), Some(holder_obj)) = (target(f, h), target_plain(f, holder)) {
            if st.field_bool(f, holder_obj, "_isEnable").unwrap_or(true) {
                (f.set_renderer_enabled)(r, true, std::ptr::null());
            }
        }
        (f.gc_free)(h);
        (f.gc_free)(holder);
    }
    if let Some(set) = f.set_culling_mode {
        for (h, mode) in std::mem::take(&mut st.changed.animators) {
            if let Some(a) = target(f, h) {
                set(a, mode, std::ptr::null());
            }
            (f.gc_free)(h);
        }
    }
    for h in std::mem::take(&mut st.changed.components) {
        if let Some(c) = target_plain(f, h) {
            st.set_bool(f, c, "set_IsEnable", true);
        }
        (f.gc_free)(h);
    }
    st.models = 0;
}

pub(crate) unsafe fn tick_on_main(on: bool) -> usize {
    if !on && !ACTIVE.load(Ordering::Relaxed) && !CYSPRING_OFF.load(Ordering::Relaxed) {
        return 0;
    }
    let api = crate::telemetry::API;
    let Some(api) = api.as_ref() else { return 0 };
    if on && !HOOK_TRIED.swap(true, Ordering::AcqRel) {
        install_cyspring(api);
    }
    if CYSPRING_OFF.swap(on, Ordering::Relaxed) != on {
        debug_log(if on { "[hollow] on: CySpring off" } else { "[hollow] off: CySpring on" });
    }
    let fns = {
        let mut g = FNS.lock().unwrap_or_else(|e| e.into_inner());
        *g.get_or_insert_with(|| resolve(api))
    };
    let Some(f) = fns else { return 0 };
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = guard.get_or_insert_with(State::new);
    if on {
        hollow(&f, st);
    } else {
        restore(&f, st);
    }
    ACTIVE.store(!st.is_empty(), Ordering::Relaxed);
    let now = (st.models, st.changed.renderers.len(), st.changed.animators.len(), st.changed.components.len());
    if now != st.last_log {
        debug_log(&format!(
            "[hollow] models={} renderers_off={} animators_culled={} components_off={}",
            now.0, now.1, now.2, now.3
        ));
        st.last_log = now;
    }
    st.models
}

pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed) || CYSPRING_OFF.load(Ordering::Relaxed)
}

#[cfg(feature = "debug-api")]

pub(crate) fn stats() -> serde_json::Value {
    let (models, renderers, animators, components) = STATE
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref().map(|s| (s.models, s.changed.renderers.len(), s.changed.animators.len(), s.changed.components.len()))
        })
        .unwrap_or_default();
    serde_json::json!({
        "models": models,
        "renderers_off": renderers,
        "animators_culled": animators,
        "components_off": components,
        "cyspring_off": CYSPRING_OFF.load(Ordering::Relaxed),
        "cyspring_hooked": ORIG_BEGIN.load(Ordering::Relaxed) != 0 && ORIG_END.load(Ordering::Relaxed) != 0,
        "cyspring_skips": SKIPS.load(Ordering::Relaxed),
    })
}

#[cfg(test)]
mod tests;
