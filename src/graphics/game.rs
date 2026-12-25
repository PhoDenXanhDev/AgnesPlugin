use std::ffi::{c_void, CString};
use std::sync::Mutex;

use super::knobs::{Kind, Source, Value, KNOBS};
use crate::telemetry::{debug_log, il2cpp_lookup, resolve_class, Api};

const URP_IMAGES: [&str; 2] = [
    "Unity.RenderPipelines.Universal.Runtime",
    "Unity.RenderPipelines.Universal.Runtime.dll",
];
const GAME_IMAGES: [&str; 2] = ["umamusume", "umamusume.dll"];
const URP_NS: &str = "UnityEngine.Rendering.Universal";

static CALLS: Mutex<Option<Calls>> = Mutex::new(None);

type ResolveIcallFn = unsafe extern "C" fn(*const std::ffi::c_char) -> *mut c_void;
type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type StaticObjFn = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type FieldFromNameFn = unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void;
type FieldStaticFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type VoidThisFn = unsafe extern "C" fn(*mut c_void, *const c_void);

#[derive(Clone, Copy)]
enum Binding {
    Static { get: usize, set: usize },

    Instance {
        get: usize,
        set: usize,
        target: Target,
    },

    Field(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    UrpAsset,
    GraphicSettings,
}

struct Calls {
    bindings: Vec<Option<Binding>>,
    urp_asset: usize,
    singleton: usize,
    graphic_settings: usize,
    update_3d: usize,
    field_get: usize,
    field_set: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Read {
    Missing,

    NoInstance,
    Value(Value),
}

pub(crate) struct Session {
    urp_asset: *mut c_void,
    graphic_settings: *mut c_void,

    needs_3d_update: bool,
}

impl Session {
    pub(crate) unsafe fn begin() -> Option<Self> {
        let api = crate::telemetry::API?;
        let mut guard = CALLS.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(resolve(&api));
        }
        let calls = guard.as_ref()?;
        let urp_asset = if calls.urp_asset != 0 {
            std::mem::transmute::<usize, StaticObjFn>(calls.urp_asset)(std::ptr::null())
        } else {
            std::ptr::null_mut()
        };
        let graphic_settings = if calls.singleton != 0 && calls.graphic_settings != 0 {
            std::mem::transmute::<usize, SingletonFn>(calls.singleton)(
                calls.graphic_settings as *mut c_void,
            )
        } else {
            std::ptr::null_mut()
        };
        Some(Self {
            urp_asset,
            graphic_settings,
            needs_3d_update: false,
        })
    }

    fn with_binding<T>(&self, index: usize, f: impl FnOnce(&Calls, Binding) -> T) -> Option<T> {
        let guard = CALLS.lock().unwrap_or_else(|e| e.into_inner());
        let calls = guard.as_ref()?;
        let binding = (*calls.bindings.get(index)?)?;
        Some(f(calls, binding))
    }

    fn target(&self, target: Target) -> *mut c_void {
        match target {
            Target::UrpAsset => self.urp_asset,
            Target::GraphicSettings => self.graphic_settings,
        }
    }

    pub(crate) unsafe fn read(&self, index: usize) -> Read {
        let kind = KNOBS[index].kind();
        let result = self.with_binding(index, |calls, binding| match binding {
            Binding::Static { get, .. } => Read::Value(get_static(get, kind)),
            Binding::Instance { get, target, .. } => {
                let this = self.target(target);
                if this.is_null() {
                    Read::NoInstance
                } else {
                    Read::Value(get_instance(get, this, kind))
                }
            }
            Binding::Field(field) => {
                let mut byte = 0u8;
                std::mem::transmute::<usize, FieldStaticFn>(calls.field_get)(
                    field as *mut c_void,
                    &mut byte as *mut u8 as *mut c_void,
                );
                Read::Value(Value::Bool(byte != 0))
            }
        });
        result.unwrap_or(Read::Missing)
    }

    pub(crate) unsafe fn write(&mut self, index: usize, value: Value) -> Option<Value> {
        let source = KNOBS[index].source;
        let wrote = self.with_binding(index, |calls, binding| match binding {
            Binding::Static { set, .. } => {
                set_static(set, value);
                true
            }
            Binding::Instance { set, target, .. } => {
                let this = self.target(target);
                if this.is_null() {
                    return false;
                }
                set_instance(set, this, value);
                true
            }
            Binding::Field(field) => {
                let Value::Bool(b) = value else { return false };
                let mut byte = b as u8;
                std::mem::transmute::<usize, FieldStaticFn>(calls.field_set)(
                    field as *mut c_void,
                    &mut byte as *mut u8 as *mut c_void,
                );
                true
            }
        });
        if wrote != Some(true) {
            return None;
        }
        if matches!(source, Source::GameResolution | Source::GameMsaa) {
            self.needs_3d_update = true;
        }
        match self.read(index) {
            Read::Value(v) => Some(v),
            _ => None,
        }
    }

    pub(crate) unsafe fn finish(self) {
        if !self.needs_3d_update || self.graphic_settings.is_null() {
            return;
        }
        let update = {
            let guard = CALLS.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map_or(0, |c| c.update_3d)
        };
        if update != 0 {
            std::mem::transmute::<usize, VoidThisFn>(update)(
                self.graphic_settings,
                std::ptr::null(),
            );
        }
    }
}

unsafe fn get_static(get: usize, kind: Kind) -> Value {
    match kind {
        Kind::Bool => {
            Value::Bool(std::mem::transmute::<usize, unsafe extern "C" fn() -> u8>(get)() != 0)
        }
        Kind::Int => Value::Int(std::mem::transmute::<usize, unsafe extern "C" fn() -> i32>(
            get,
        )()),
        Kind::Float => Value::Float(std::mem::transmute::<usize, unsafe extern "C" fn() -> f32>(
            get,
        )()),
    }
}

unsafe fn set_static(set: usize, value: Value) {
    match value {
        Value::Bool(b) => std::mem::transmute::<usize, unsafe extern "C" fn(bool)>(set)(b),
        Value::Int(i) => std::mem::transmute::<usize, unsafe extern "C" fn(i32)>(set)(i),
        Value::Float(f) => std::mem::transmute::<usize, unsafe extern "C" fn(f32)>(set)(f),
    }
}

unsafe fn get_instance(get: usize, this: *mut c_void, kind: Kind) -> Value {
    let null = std::ptr::null::<c_void>();
    match kind {
        Kind::Bool => Value::Bool(
            std::mem::transmute::<usize, unsafe extern "C" fn(*mut c_void, *const c_void) -> u8>(
                get,
            )(this, null)
                != 0,
        ),
        Kind::Int => Value::Int(std::mem::transmute::<
            usize,
            unsafe extern "C" fn(*mut c_void, *const c_void) -> i32,
        >(get)(this, null)),
        Kind::Float => Value::Float(std::mem::transmute::<
            usize,
            unsafe extern "C" fn(*mut c_void, *const c_void) -> f32,
        >(get)(this, null)),
    }
}

unsafe fn set_instance(set: usize, this: *mut c_void, value: Value) {
    let null = std::ptr::null::<c_void>();
    match value {
        Value::Bool(b) => std::mem::transmute::<
            usize,
            unsafe extern "C" fn(*mut c_void, bool, *const c_void),
        >(set)(this, b, null),
        Value::Int(i) => std::mem::transmute::<
            usize,
            unsafe extern "C" fn(*mut c_void, i32, *const c_void),
        >(set)(this, i, null),
        Value::Float(f) => std::mem::transmute::<
            usize,
            unsafe extern "C" fn(*mut c_void, f32, *const c_void),
        >(set)(this, f, null),
    }
}

unsafe fn class_in(api: &Api, images: &[&str], ns: &str, name: &str) -> *mut c_void {
    images
        .iter()
        .find_map(|image| resolve_class(api, image, ns, name))
        .unwrap_or(std::ptr::null_mut())
}

unsafe fn method(api: &Api, class: *mut c_void, name: &str, args: i32) -> usize {
    if class.is_null() {
        return 0;
    }
    let Ok(name) = CString::new(name) else {
        return 0;
    };
    (api.il2cpp_get_method_addr)(class, name.as_ptr(), args) as usize
}

unsafe fn icall(resolve: Option<ResolveIcallFn>, name: &str) -> usize {
    let (Some(resolve), Ok(name)) = (resolve, CString::new(name)) else {
        return 0;
    };
    resolve(name.as_ptr()) as usize
}

/// Binds every knob to a getter and setter: a Unity icall, a render pipeline property or a game field.
/// What this game version does not have is logged and left unbound.
unsafe fn resolve(api: &Api) -> Calls {
    let resolve_icall = {
        let p = il2cpp_lookup(api, "il2cpp_resolve_icall");
        (!p.is_null()).then(|| std::mem::transmute::<*mut c_void, ResolveIcallFn>(p))
    };
    let field_from_name = il2cpp_lookup(api, "il2cpp_class_get_field_from_name");
    let field_get = il2cpp_lookup(api, "il2cpp_field_static_get_value") as usize;
    let field_set = il2cpp_lookup(api, "il2cpp_field_static_set_value") as usize;
    let singleton = il2cpp_lookup(api, "il2cpp_get_singleton_like_instance") as usize;

    let urp_asset_class = class_in(api, &URP_IMAGES, URP_NS, "UniversalRenderPipelineAsset");
    let urp_pipeline_class = class_in(api, &URP_IMAGES, URP_NS, "UniversalRenderPipeline");
    let gs_class = class_in(api, &GAME_IMAGES, "Gallop", "GraphicSettings");

    let pair = |get: usize, set: usize| (get != 0 && set != 0).then_some((get, set));
    let mut missing = Vec::new();
    let bindings = KNOBS
        .iter()
        .map(|knob| {
            let binding = match knob.source {
                Source::Quality(name) => pair(
                    icall(
                        resolve_icall,
                        &format!("UnityEngine.QualitySettings::get_{name}"),
                    ),
                    icall(
                        resolve_icall,
                        &format!("UnityEngine.QualitySettings::set_{name}"),
                    ),
                )
                .map(|(get, set)| Binding::Static { get, set }),
                Source::Urp(name) => pair(
                    method(api, urp_asset_class, &format!("get_{name}"), 0),
                    method(api, urp_asset_class, &format!("set_{name}"), 1),
                )
                .map(|(get, set)| Binding::Instance {
                    get,
                    set,
                    target: Target::UrpAsset,
                }),
                Source::GameResolution => pair(
                    method(api, gs_class, "get_ResolutionScale", 0),
                    method(api, gs_class, "set_ResolutionScale", 1),
                )
                .map(|(get, set)| Binding::Instance {
                    get,
                    set,
                    target: Target::GraphicSettings,
                }),
                Source::GameMsaa => pair(
                    method(api, gs_class, "get_IsMSAA", 0),
                    method(api, gs_class, "set_IsMSAA", 1),
                )
                .map(|(get, set)| Binding::Instance {
                    get,
                    set,
                    target: Target::GraphicSettings,
                }),
                Source::GameFlag(name) => {
                    if gs_class.is_null()
                        || field_from_name.is_null()
                        || field_get == 0
                        || field_set == 0
                    {
                        None
                    } else {
                        let name_c = CString::new(name).unwrap_or_default();
                        let field = std::mem::transmute::<*mut c_void, FieldFromNameFn>(
                            field_from_name,
                        )(gs_class, name_c.as_ptr());
                        (!field.is_null()).then_some(Binding::Field(field as usize))
                    }
                }
            };
            if binding.is_none() && knob.exists() {
                missing.push(knob.id);
            }
            binding
        })
        .collect();

    let update_3d = method(api, gs_class, "Update3DRenderTexture", 0);
    if update_3d == 0 {
        missing.push("Update3DRenderTexture");
    }
    let urp_asset = method(api, urp_pipeline_class, "get_asset", 0);
    if urp_asset == 0 {
        missing.push("UniversalRenderPipeline.get_asset");
    }
    if missing.is_empty() {
        debug_log("[graphics] found every setting's methods and fields");
    } else {
        debug_log(&format!(
            "[graphics] not found: {}",
            missing.join(", ")
        ));
    }
    Calls {
        bindings,
        urp_asset,
        singleton,
        graphic_settings: gs_class as usize,
        update_3d,
        field_get,
        field_set,
    }
}
