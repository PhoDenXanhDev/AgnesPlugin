//! Unity and IL2CPP functions the free camera calls, resolved by name.

use super::*;

pub(super) type CamFn = unsafe extern "C" fn(*mut c_void, *const c_void);

pub(super) type ObjFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;

pub(super) type ObjI32Fn = unsafe extern "C" fn(*mut c_void, i32, *const c_void) -> *mut c_void;

pub(super) type F32Fn = unsafe extern "C" fn(*mut c_void, *const c_void) -> f32;

pub(super) type SetF32Fn = unsafe extern "C" fn(*mut c_void, f32, *const c_void);

pub(super) type I32Fn = unsafe extern "C" fn(*mut c_void, *const c_void) -> i32;

pub(super) type StaticI32Fn = unsafe extern "C" fn(*const c_void) -> i32;

pub(super) type BoolFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> bool;

pub(super) type SetBoolFn = unsafe extern "C" fn(*mut c_void, bool, *const c_void);

pub(super) type RefFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void);

pub(super) type SetPoseFn = unsafe extern "C" fn(*mut c_void, *const Vec3, *const Quat, *const c_void);

pub(super) type GcNewFn = unsafe extern "C" fn(*mut c_void, bool) -> u32;

pub(super) type GcTargetFn = unsafe extern "C" fn(u32) -> *mut c_void;

pub(super) type GcFreeFn = unsafe extern "C" fn(u32);

pub(super) type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type GetClassFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type UnboxFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type ParentFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type FieldFromNameFn = unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void;

pub(super) type FieldOffsetFn = unsafe extern "C" fn(*mut c_void) -> usize;

pub(super) type MethodFromNameFn = unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char, i32) -> *mut c_void;

pub(super) type InvokeFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut *mut c_void, *mut *mut c_void) -> *mut c_void;

pub(super) type ClassNameFn = unsafe extern "C" fn(*mut c_void) -> *const std::ffi::c_char;

pub(super) type MultiFn = unsafe extern "C" fn(*mut c_void, bool, *const c_void) -> bool;

pub(super) type StringNewFn = unsafe extern "C" fn(*const std::ffi::c_char) -> *mut c_void;

#[derive(Clone, Copy)]
pub(super) struct Fns {
    pub(super) get_transform: ObjFn,

    // SAFETY: Use `GameObject.get_transform` for GameObjects: calling the Component version on a
    // GameObject crashes UnityPlayer.
    pub(super) go_transform: ObjFn,
    pub(super) get_game_object: ObjFn,
    pub(super) culling_mask: I32Fn,
    pub(super) depth: F32Fn,
    pub(super) get_fov: F32Fn,
    pub(super) set_fov: SetF32Fn,
    pub(super) get_near: F32Fn,
    pub(super) set_near: SetF32Fn,
    pub(super) get_far: F32Fn,
    pub(super) set_far: SetF32Fn,
    pub(super) class_name: ClassNameFn,
    pub(super) get_rect: RefFn,
    pub(super) frame_count: StaticI32Fn,
    pub(super) get_position: RefFn,
    pub(super) get_rotation: RefFn,
    pub(super) set_pose: SetPoseFn,
    pub(super) child_count: I32Fn,
    pub(super) get_child: ObjI32Fn,
    pub(super) active_self: BoolFn,
    pub(super) set_active: SetBoolFn,
    pub(super) alive: BoolFn,
    pub(super) name: Option<ObjFn>,
    pub(super) gc_weak: GcNewFn,
    pub(super) gc_target: GcTargetFn,
    pub(super) gc_free: GcFreeFn,
    pub(super) singleton: SingletonFn,
    pub(super) get_class: GetClassFn,
    pub(super) parent: ParentFn,
    pub(super) field_from_name: FieldFromNameFn,
    pub(super) field_offset: FieldOffsetFn,
    pub(super) method_from_name: MethodFromNameFn,
    pub(super) invoke: InvokeFn,

    pub(super) unbox: Option<UnboxFn>,
    pub(super) string_new: StringNewFn,

    pub(super) updater_class: usize,
    pub(super) scene_class: usize,

    pub(super) race_manager_class: usize,
    pub(super) run_change_view: Option<BoolFn>,
    pub(super) run_change_scene: Option<BoolFn>,
}

pub(super) unsafe fn method(api: &Api, class: *mut c_void, name: &str, args: i32) -> usize {
    let Ok(name_c) = CString::new(name) else { return 0 };
    (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args) as usize
}

pub(super) unsafe fn resolve(api: &Api) -> Option<Fns> {
    let unity = |name| UNITY_IMAGES.iter().find_map(|img| resolve_class(api, img, "UnityEngine", name));
    let game = |name| GAME_IMAGES.iter().find_map(|img| resolve_class(api, img, "Gallop", name));
    let camera = unity("Camera")?;
    let component = unity("Component")?;
    let transform = unity("Transform")?;
    let game_object = unity("GameObject")?;
    let time = unity("Time")?;
    let object = unity("Object")?;
    let need = |v: usize, what: &str| {
        if v == 0 {
            debug_log(&format!("[freecam] {what} not found"));
            None
        } else {
            Some(v)
        }
    };
    let sym = |n: &str| {
        let p = il2cpp_lookup(api, n);
        if p.is_null() {
            debug_log(&format!("[freecam] {n} not found"));
            None
        } else {
            Some(p as usize)
        }
    };
    let scene = game("SceneManager");
    let scene_getter = |name: &str| {
        scene.map(|c| method(api, c, name, 0)).filter(|a| *a != 0).map(|a| std::mem::transmute::<usize, BoolFn>(a))
    };
    Some(Fns {
        get_transform: std::mem::transmute(need(method(api, component, "get_transform", 0), "Component.get_transform")?),
        go_transform: std::mem::transmute(need(method(api, game_object, "get_transform", 0), "GameObject.get_transform")?),
        get_game_object: std::mem::transmute(need(method(api, component, "get_gameObject", 0), "Component.get_gameObject")?),
        culling_mask: std::mem::transmute(need(method(api, camera, "get_cullingMask", 0), "Camera.get_cullingMask")?),
        depth: std::mem::transmute(need(method(api, camera, "get_depth", 0), "Camera.get_depth")?),
        get_fov: std::mem::transmute(need(method(api, camera, "get_fieldOfView", 0), "Camera.get_fieldOfView")?),
        set_fov: std::mem::transmute(need(method(api, camera, "set_fieldOfView", 1), "Camera.set_fieldOfView")?),
        get_near: std::mem::transmute(need(method(api, camera, "get_nearClipPlane", 0), "Camera.get_nearClipPlane")?),
        set_near: std::mem::transmute(need(method(api, camera, "set_nearClipPlane", 1), "Camera.set_nearClipPlane")?),
        get_far: std::mem::transmute(need(method(api, camera, "get_farClipPlane", 0), "Camera.get_farClipPlane")?),
        set_far: std::mem::transmute(need(method(api, camera, "set_farClipPlane", 1), "Camera.set_farClipPlane")?),
        class_name: std::mem::transmute(sym("il2cpp_class_get_name")?),
        get_rect: std::mem::transmute(need(method(api, camera, "get_rect_Injected", 1), "Camera.get_rect_Injected")?),
        frame_count: std::mem::transmute(need(method(api, time, "get_frameCount", 0), "Time.get_frameCount")?),
        get_position: std::mem::transmute(need(
            method(api, transform, "get_position_Injected", 1),
            "Transform.get_position_Injected",
        )?),
        get_rotation: std::mem::transmute(need(
            method(api, transform, "get_rotation_Injected", 1),
            "Transform.get_rotation_Injected",
        )?),
        set_pose: std::mem::transmute(need(
            method(api, transform, "SetPositionAndRotation_Injected", 2),
            "Transform.SetPositionAndRotation_Injected",
        )?),
        child_count: std::mem::transmute(need(method(api, transform, "get_childCount", 0), "Transform.get_childCount")?),
        get_child: std::mem::transmute(need(method(api, transform, "GetChild", 1), "Transform.GetChild")?),
        active_self: std::mem::transmute(need(method(api, game_object, "get_activeSelf", 0), "GameObject.get_activeSelf")?),
        set_active: std::mem::transmute(need(method(api, game_object, "SetActive", 1), "GameObject.SetActive")?),
        alive: std::mem::transmute(need(method(api, object, "op_Implicit", 1), "Object.op_Implicit")?),
        name: Some(method(api, object, "get_name", 0)).filter(|a| *a != 0).map(|a| std::mem::transmute::<usize, ObjFn>(a)),
        gc_weak: std::mem::transmute(sym("il2cpp_gchandle_new_weakref")?),
        gc_target: std::mem::transmute(sym("il2cpp_gchandle_get_target")?),
        gc_free: std::mem::transmute(sym("il2cpp_gchandle_free")?),
        singleton: std::mem::transmute(sym("il2cpp_get_singleton_like_instance")?),
        get_class: std::mem::transmute(sym("il2cpp_object_get_class")?),
        parent: std::mem::transmute(sym("il2cpp_class_get_parent")?),
        field_from_name: std::mem::transmute(sym("il2cpp_class_get_field_from_name")?),
        field_offset: std::mem::transmute(sym("il2cpp_field_get_offset")?),
        method_from_name: std::mem::transmute(sym("il2cpp_class_get_method_from_name")?),
        invoke: std::mem::transmute(sym("il2cpp_runtime_invoke")?),
        unbox: Some(il2cpp_lookup(api, "il2cpp_object_unbox")).filter(|p| !p.is_null()).map(|p| std::mem::transmute::<_, UnboxFn>(p)),
        string_new: std::mem::transmute(api.il2cpp_string_new as usize),
        updater_class: game("ModelControllerUpdater").map_or(0, |c| c as usize),
        scene_class: scene.map_or(0, |c| c as usize),
        race_manager_class: game("RaceManager").map_or(0, |c| c as usize),
        run_change_view: scene_getter("get_IsRunChangeView"),
        run_change_scene: scene_getter("get_IsRunChangeScene"),
    })
}
