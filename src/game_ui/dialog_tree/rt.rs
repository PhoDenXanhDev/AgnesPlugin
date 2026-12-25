use super::*;

pub(super) const OFF_CACHED_PTR: usize = 0x10;

pub(super) const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];

pub(super) const READABLE_TTL: std::time::Duration = std::time::Duration::from_millis(200);

pub(super) static RT: Mutex<Option<Rt>> = Mutex::new(None);

pub(super) static READABLE_CACHE: Mutex<Vec<(usize, usize, std::time::Instant)>> = Mutex::new(Vec::new());

pub(super) type FnObjectNew = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type ObjFn0 = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) type IntFn0 = unsafe extern "C" fn(*mut c_void) -> i32;

pub(super) type BoolFn0 = unsafe extern "C" fn(*mut c_void) -> u8;

pub(super) type FloatFn0 = unsafe extern "C" fn(*mut c_void) -> f32;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn VirtualQuery(
        address: *const c_void,
        buffer: *mut MemoryBasicInformation,
        length: usize,
    ) -> usize;
}

pub(in crate::game_ui) struct Rt {
    pub(in crate::game_ui) object_get_class: ObjFn0,
    pub(in crate::game_ui) class_get_name: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    pub(in crate::game_ui) class_get_namespace: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    pub(in crate::game_ui) class_get_parent: ObjFn0,
    pub(in crate::game_ui) class_get_fields: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void,
    pub(in crate::game_ui) class_get_method_from_name:
        unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *mut c_void,
    pub(in crate::game_ui) class_is_enum: unsafe extern "C" fn(*const c_void) -> bool,
    pub(in crate::game_ui) class_is_valuetype: unsafe extern "C" fn(*const c_void) -> bool,
    pub(in crate::game_ui) class_from_type: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(in crate::game_ui) field_get_flags: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(in crate::game_ui) field_get_name: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    pub(in crate::game_ui) field_get_offset: unsafe extern "C" fn(*mut c_void) -> usize,
    pub(in crate::game_ui) field_get_type: unsafe extern "C" fn(*mut c_void) -> *const c_void,
    pub(in crate::game_ui) type_get_type: unsafe extern "C" fn(*const c_void) -> i32,

    pub(in crate::game_ui) component_game_object: ObjFn0,
    pub(in crate::game_ui) component_transform: ObjFn0,
    pub(in crate::game_ui) transform_child_count: IntFn0,
    pub(in crate::game_ui) transform_get_child: unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void,
    pub(in crate::game_ui) go_active_self: BoolFn0,
    pub(in crate::game_ui) go_get_components: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        bool,
        bool,
        bool,
        bool,
        *mut c_void,
    ) -> *mut c_void,
    pub(in crate::game_ui) object_name: ObjFn0,

    pub(in crate::game_ui) rect_world_corners: unsafe extern "C" fn(*mut c_void, *mut c_void),
    pub(in crate::game_ui) array_new: unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void,

    pub(in crate::game_ui) runtime_invoke: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> *mut c_void,
    pub(in crate::game_ui) string_new: unsafe extern "C" fn(*const c_char) -> *mut c_void,

    pub(in crate::game_ui) vector3_class: usize,

    pub(in crate::game_ui) component_type_object: usize,

    pub(in crate::game_ui) corners: usize,
    pub(super) gchandle_new: Option<unsafe extern "C" fn(*mut c_void, bool) -> u32>,

    pub(in crate::game_ui) methods: HashMap<(usize, &'static str), usize>,

    pub(in crate::game_ui) ancestry: HashMap<usize, Vec<String>>,

    pub(in crate::game_ui) field_offsets: HashMap<(usize, &'static str), usize>,
}

impl Rt {
    pub(super) unsafe fn load(api: &Api) -> Result<Rt, String> {
        let object = unity_class(api, "Object")?;
        let component = unity_class(api, "Component")?;
        let transform = unity_class(api, "Transform")?;
        let game_object = unity_class(api, "GameObject")?;
        let class_get_type: ObjFn0 = sym(api, "il2cpp_class_get_type")?;
        let type_get_object: ObjFn0 = sym(api, "il2cpp_type_get_object")?;
        let component_type_object = type_get_object(class_get_type(component));
        if component_type_object.is_null() {
            return Err("could not get typeof(Component)".into());
        }
        Ok(Rt {
            object_get_class: sym(api, "il2cpp_object_get_class")?,
            class_get_name: sym(api, "il2cpp_class_get_name")?,
            class_get_namespace: sym(api, "il2cpp_class_get_namespace")?,
            class_get_parent: sym(api, "il2cpp_class_get_parent")?,
            class_get_fields: sym(api, "il2cpp_class_get_fields")?,
            class_get_method_from_name: sym(api, "il2cpp_class_get_method_from_name")?,
            class_is_enum: sym(api, "il2cpp_class_is_enum")?,
            class_is_valuetype: sym(api, "il2cpp_class_is_valuetype")?,
            class_from_type: sym(api, "il2cpp_class_from_type")?,
            field_get_flags: sym(api, "il2cpp_field_get_flags")?,
            field_get_name: sym(api, "il2cpp_field_get_name")?,
            field_get_offset: sym(api, "il2cpp_field_get_offset")?,
            field_get_type: sym(api, "il2cpp_field_get_type")?,
            type_get_type: sym(api, "il2cpp_type_get_type")?,
            component_game_object: method_addr(api, component, "get_gameObject", 0)?,
            component_transform: method_addr(api, component, "get_transform", 0)?,
            transform_child_count: method_addr(api, transform, "get_childCount", 0)?,
            transform_get_child: method_addr(api, transform, "GetChild", 1)?,
            go_active_self: method_addr(api, game_object, "get_activeSelf", 0)?,
            go_get_components: method_addr(api, game_object, "GetComponentsInternal", 6)?,
            object_name: method_addr(api, object, "get_name", 0)?,
            rect_world_corners: method_addr(
                api,
                unity_class(api, "RectTransform")?,
                "GetWorldCorners",
                1,
            )?,
            array_new: sym(api, "il2cpp_array_new")?,
            runtime_invoke: sym(api, "il2cpp_runtime_invoke")?,
            string_new: sym(api, "il2cpp_string_new")?,
            vector3_class: unity_class(api, "Vector3")? as usize,
            component_type_object: component_type_object as usize,
            corners: 0,
            gchandle_new: sym(api, "il2cpp_gchandle_new").ok(),
            methods: HashMap::new(),
            ancestry: HashMap::new(),
            field_offsets: HashMap::new(),
        })
    }

    pub(in crate::game_ui) unsafe fn invoke(
        &mut self,
        obj: *mut c_void,
        name: &str,
        params: &mut [*mut c_void],
    ) -> Result<(), String> {
        let name_c = CString::new(name).map_err(|e| e.to_string())?;
        let mut k = (self.object_get_class)(obj);
        let mut method = std::ptr::null_mut();
        while !k.is_null() {
            method = (self.class_get_method_from_name)(k, name_c.as_ptr(), params.len() as i32);
            if !method.is_null() {
                break;
            }
            k = (self.class_get_parent)(k);
        }
        if method.is_null() {
            return Err(format!("method {name} not found"));
        }
        let mut exc: *mut c_void = std::ptr::null_mut();
        let args = if params.is_empty() {
            std::ptr::null_mut()
        } else {
            params.as_mut_ptr()
        };
        (self.runtime_invoke)(method, obj, args, &mut exc);
        if !exc.is_null() {
            let class = (self.object_get_class)(exc);
            return Err(format!(
                "the game threw an exception: {}",
                self.class_full_name(class)
            ));
        }
        Ok(())
    }

    pub(in crate::game_ui) unsafe fn call0(
        &mut self,
        class: *mut c_void,
        obj: *mut c_void,
        name: &str,
    ) -> Result<*mut c_void, String> {
        let name_c = CString::new(name).map_err(|e| e.to_string())?;
        let mut k = if obj.is_null() {
            class
        } else {
            (self.object_get_class)(obj)
        };
        let mut method = std::ptr::null_mut();
        while !k.is_null() {
            method = (self.class_get_method_from_name)(k, name_c.as_ptr(), 0);
            if !method.is_null() {
                break;
            }
            k = (self.class_get_parent)(k);
        }
        if method.is_null() {
            return Err(format!("method {name} not found"));
        }
        let mut exc: *mut c_void = std::ptr::null_mut();
        let result = (self.runtime_invoke)(method, obj, std::ptr::null_mut(), &mut exc);
        if !exc.is_null() {
            let class = (self.object_get_class)(exc);
            return Err(format!("{name}: the game threw {}", self.class_full_name(class)));
        }
        Ok(result)
    }

    pub(in crate::game_ui) unsafe fn call0_bool(
        &mut self,
        class: *mut c_void,
        obj: *mut c_void,
        name: &str,
    ) -> Option<bool> {
        let boxed = self.call0(class, obj, name).ok()?;
        if boxed.is_null() {
            return None;
        }
        Some(std::ptr::read_unaligned((boxed as *const u8).add(0x10)) != 0)
    }

    pub(in crate::game_ui) unsafe fn object_field_ptr(
        &mut self,
        obj: *mut c_void,
        name: &'static str,
    ) -> *mut c_void {
        if obj.is_null() {
            return std::ptr::null_mut();
        }
        let offset = self.field_offset((self.object_get_class)(obj), name);
        if offset == 0 {
            return std::ptr::null_mut();
        }
        std::ptr::read_unaligned((obj as *const u8).add(offset) as *const *mut c_void)
    }

    pub(in crate::game_ui) unsafe fn object_field_f32(
        &mut self,
        obj: *mut c_void,
        name: &'static str,
    ) -> Option<f32> {
        if obj.is_null() {
            return None;
        }
        let offset = self.field_offset((self.object_get_class)(obj), name);
        (offset != 0)
            .then(|| std::ptr::read_unaligned((obj as *const u8).add(offset) as *const f32))
    }

    pub(in crate::game_ui) unsafe fn field_offset_named(
        &mut self,
        class: *mut c_void,
        name: &str,
    ) -> Option<usize> {
        let mut k = class;
        while !k.is_null() {
            let mut iter: *mut c_void = std::ptr::null_mut();
            loop {
                let field = (self.class_get_fields)(k, &mut iter);
                if field.is_null() {
                    break;
                }
                if (self.field_get_flags)(field) & FIELD_ATTRIBUTE_STATIC == 0
                    && Self::cstr((self.field_get_name)(field)) == name
                {
                    let off = (self.field_get_offset)(field);
                    return (off != 0).then_some(off);
                }
            }
            k = (self.class_get_parent)(k);
        }
        None
    }

    pub(super) unsafe fn field_offset(&mut self, class: *mut c_void, name: &'static str) -> usize {
        let key = (class as usize, name);
        if let Some(&o) = self.field_offsets.get(&key) {
            return o;
        }
        let mut k = class;
        let mut found = 0usize;
        'outer: while !k.is_null() {
            let mut iter: *mut c_void = std::ptr::null_mut();
            loop {
                let field = (self.class_get_fields)(k, &mut iter);
                if field.is_null() {
                    break;
                }
                if (self.field_get_flags)(field) & FIELD_ATTRIBUTE_STATIC == 0
                    && Self::cstr((self.field_get_name)(field)) == name
                {
                    found = (self.field_get_offset)(field);
                    break 'outer;
                }
            }
            k = (self.class_get_parent)(k);
        }
        self.field_offsets.insert(key, found);
        found
    }

    pub(super) unsafe fn cstr(p: *const c_char) -> String {
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }

    pub(in crate::game_ui) unsafe fn class_full_name(&self, class: *mut c_void) -> String {
        let ns = Self::cstr((self.class_get_namespace)(class));
        let name = Self::cstr((self.class_get_name)(class));
        if ns.is_empty() {
            name
        } else {
            format!("{ns}.{name}")
        }
    }

    pub(in crate::game_ui) unsafe fn ancestry(&mut self, class: *mut c_void) -> Vec<String> {
        if let Some(v) = self.ancestry.get(&(class as usize)) {
            return v.clone();
        }
        let mut out = Vec::new();
        let mut k = class;
        while !k.is_null() && out.len() < 32 {
            out.push(self.class_full_name(k));
            k = (self.class_get_parent)(k);
        }
        self.ancestry.insert(class as usize, out.clone());
        out
    }

    pub(in crate::game_ui) unsafe fn find_method(
        &mut self,
        class: *mut c_void,
        name: &'static str,
        args: i32,
    ) -> usize {
        let key = (class as usize, name);
        if let Some(&a) = self.methods.get(&key) {
            return a;
        }
        let name_c = CString::new(name).unwrap_or_default();
        let mut k = class;
        let mut found = 0usize;
        while !k.is_null() {
            let m = (self.class_get_method_from_name)(k, name_c.as_ptr(), args);
            if !m.is_null() {
                found = std::ptr::read_unaligned(m as *const usize);
                break;
            }
            k = (self.class_get_parent)(k);
        }
        self.methods.insert(key, found);
        found
    }

    pub(in crate::game_ui) unsafe fn name_of(&self, obj: *mut c_void) -> String {
        if !alive(obj) {
            return String::new();
        }
        read_dialog_string((self.object_name)(obj) as *const u8)
    }
}

#[cfg(windows)]
#[repr(C)]
#[allow(non_snake_case)]
pub(super) struct MemoryBasicInformation {
    BaseAddress: *mut c_void,
    AllocationBase: *mut c_void,
    AllocationProtect: u32,
    PartitionId: u16,
    RegionSize: usize,
    State: u32,
    Protect: u32,
    Type: u32,
}

pub(in crate::game_ui) unsafe fn with_rt<R>(f: impl FnOnce(&mut Rt) -> Result<R, String>) -> Result<R, String> {
    let api = API.ok_or("API not ready")?;
    let mut guard = RT.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(Rt::load(&api)?);
    }
    f(guard.as_mut().unwrap())
}

#[cfg(feature = "debug-api")]
pub(in crate::game_ui) unsafe fn try_with_rt<R>(
    f: impl FnOnce(&mut Rt) -> Result<R, String>,
) -> Option<Result<R, String>> {
    let api = API?;
    let mut guard = match RT.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    if guard.is_none() {
        match Rt::load(&api) {
            Ok(rt) => *guard = Some(rt),
            Err(e) => return Some(Err(e)),
        }
    }
    Some(f(guard.as_mut().unwrap()))
}

pub(super) unsafe fn sym<T: Copy>(api: &Api, name: &str) -> Result<T, String> {
    let p = crate::telemetry::il2cpp_lookup(api, name);
    if p.is_null() {
        return Err(format!("missing {name}"));
    }
    Ok(std::mem::transmute_copy(&p))
}

pub(super) unsafe fn unity_class(api: &Api, name: &str) -> Result<*mut c_void, String> {
    for image in UNITY_IMAGES {
        if let Some(class) = resolve_class(api, image, "UnityEngine", name) {
            return Ok(class);
        }
    }
    Err(format!("UnityEngine.{name} not found"))
}

pub(super) unsafe fn method_addr<T: Copy>(
    api: &Api,
    class: *mut c_void,
    name: &str,
    args: i32,
) -> Result<T, String> {
    let name_c = CString::new(name).map_err(|e| e.to_string())?;
    let a = (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args);
    if a.is_null() {
        return Err(format!("method {name} not found"));
    }
    Ok(std::mem::transmute_copy(&a))
}

pub(in crate::game_ui) unsafe fn alive(obj: *mut c_void) -> bool {
    if !object_readable(obj) {
        return false;
    }
    std::ptr::read_unaligned((obj as *const u8).add(OFF_CACHED_PTR) as *const usize) != 0
}

pub(in crate::game_ui) unsafe fn readable(p: *const c_void, len: usize) -> bool {
    if p.is_null() || (p as usize) < 0x10000 || (p as usize) % 8 != 0 {
        return false;
    }
    let (start, end) = (p as usize, (p as usize).saturating_add(len));
    if let Ok(cache) = READABLE_CACHE.lock() {
        let now = std::time::Instant::now();
        if cache
            .iter()
            .any(|(b, e, t)| *b <= start && end <= *e && now.duration_since(*t) < READABLE_TTL)
        {
            return true;
        }
    }
    let ok = readable_query(p, len);
    if let Some((base, region_end)) = ok {
        if let Ok(mut cache) = READABLE_CACHE.lock() {
            let now = std::time::Instant::now();
            cache.retain(|(_, _, t)| now.duration_since(*t) < READABLE_TTL);
            if cache.len() >= 256 {
                cache.remove(0);
            }
            cache.push((base, region_end, now));
        }
        return true;
    }
    false
}

pub(super) unsafe fn readable_query(p: *const c_void, len: usize) -> Option<(usize, usize)> {
    #[cfg(windows)]
    {
        let mut info = std::mem::zeroed::<MemoryBasicInformation>();
        if VirtualQuery(p, &mut info, std::mem::size_of::<MemoryBasicInformation>()) == 0 {
            return None;
        }
        const MEM_COMMIT: u32 = 0x1000;
        const PAGE_NOACCESS: u32 = 0x01;
        const PAGE_GUARD: u32 = 0x100;
        if info.State != MEM_COMMIT
            || info.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0
            || info.Protect == 0
        {
            return None;
        }
        let base = info.BaseAddress as usize;
        let end = base + info.RegionSize;
        ((p as usize).saturating_add(len) <= end).then_some((base, end))
    }
    #[cfg(target_os = "android")]
    {
        crate::host::proc_maps::query(p as usize, len)
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = (p, len);
        None
    }
}

pub(in crate::game_ui) unsafe fn object_readable(obj: *mut c_void) -> bool {
    if !readable(obj, 0x18) {
        return false;
    }
    let klass = std::ptr::read_unaligned(obj as *const *const c_void);
    readable(klass, 0x40)
}

pub(in crate::game_ui) unsafe fn array_len(array: *const u8) -> usize {
    if array.is_null() || (array as usize) < 0x10000 {
        return 0;
    }
    std::ptr::read_unaligned(array.add(0x18) as *const usize)
}

pub(in crate::game_ui) unsafe fn array_item(array: *const u8, index: usize) -> *mut c_void {
    std::ptr::read_unaligned(array.add(0x20 + index * 8) as *const *mut c_void)
}
