use std::ffi::{c_char, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::sync::Mutex;

type Ptr = *mut c_void;

static HANDLE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

pub(super) fn set_handle(handle: Ptr) {
    HANDLE.store(handle, Ordering::Release);
}

unsafe fn symbol(name: &CStr) -> Ptr {
    let handle = HANDLE.load(Ordering::Acquire);
    if handle.is_null() {
        return null_mut();
    }
    super::dlsym(handle, name.as_ptr())
}

unsafe fn cached<F: Copy>(cache: &AtomicUsize, name: &CStr) -> Option<F> {
    let mut addr = cache.load(Ordering::Relaxed);
    if addr == 0 {
        addr = symbol(name) as usize;
        if addr == 0 {
            super::warn(&format!("IL2CPP export {} not found", name.to_string_lossy()));
            return None;
        }
        cache.store(addr, Ordering::Relaxed);
    }
    Some(std::mem::transmute_copy::<usize, F>(&addr))
}

macro_rules! export {
    ($name:literal: $ty:ty) => {{
        static CACHE: AtomicUsize = AtomicUsize::new(0);
        cached::<$ty>(&CACHE, $name)
    }};
}

unsafe fn lossy(text: *const c_char) -> String {
    if text.is_null() {
        String::new()
    } else {
        CStr::from_ptr(text).to_string_lossy().into_owned()
    }
}

unsafe fn domain() -> Ptr {
    static DOMAIN: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
    let mut domain = DOMAIN.load(Ordering::Acquire);
    if domain.is_null() {
        if let Some(get) = export!(c"il2cpp_domain_get": unsafe extern "C" fn() -> Ptr) {
            domain = get();
            DOMAIN.store(domain, Ordering::Release);
        }
    }
    domain
}

unsafe fn object_class(object: Ptr) -> Ptr {
    if object.is_null() {
        return null_mut();
    }
    export!(c"il2cpp_object_get_class": unsafe extern "C" fn(Ptr) -> Ptr).map_or(null_mut(), |f| f(object))
}

unsafe fn method_from_name(class: Ptr, name: &CStr, args_count: i32) -> *const c_void {
    if class.is_null() {
        return null();
    }
    export!(c"il2cpp_class_get_method_from_name": unsafe extern "C" fn(Ptr, *const c_char, i32) -> *const c_void)
        .map_or(null(), |f| f(class, name.as_ptr(), args_count))
}

unsafe fn method_pointer(method: *const c_void) -> Ptr {
    if method.is_null() {
        null_mut()
    } else {
        *method.cast::<Ptr>()
    }
}

static LOOKUPS: Mutex<Vec<((usize, &'static CStr, i32), usize)>> = Mutex::new(Vec::new());

unsafe fn remembered(class: Ptr, name: &'static CStr, args_count: i32, find: impl FnOnce() -> usize) -> usize {
    if class.is_null() {
        return 0;
    }
    let key = (class as usize, name, args_count);
    let lookups = || LOOKUPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&(_, found)) = lookups().iter().find(|(k, _)| *k == key) {
        return found;
    }
    let found = find();
    lookups().push((key, found));
    found
}

unsafe fn cached_method(class: Ptr, name: &'static CStr, args_count: i32) -> *const c_void {
    remembered(class, name, args_count, || method_from_name(class, name, args_count) as usize) as *const c_void
}

unsafe fn cached_field(class: Ptr, name: &'static CStr) -> Ptr {
    remembered(class, name, -1, || {
        export!(c"il2cpp_class_get_field_from_name": unsafe extern "C" fn(Ptr, *const c_char) -> Ptr)
            .map_or(0, |f| f(class, name.as_ptr()) as usize)
    }) as Ptr
}

pub(super) unsafe extern "C" fn il2cpp_resolve_symbol(name: *const c_char) -> Ptr {
    if name.is_null() {
        return null_mut();
    }
    symbol(CStr::from_ptr(name))
}

pub(super) unsafe extern "C" fn il2cpp_get_assembly_image(assembly_name: *const c_char) -> *const c_void {
    if assembly_name.is_null() {
        return null();
    }
    let (Some(open), Some(get_image)) = (
        export!(c"il2cpp_domain_assembly_open": unsafe extern "C" fn(Ptr, *const c_char) -> Ptr),
        export!(c"il2cpp_assembly_get_image": unsafe extern "C" fn(Ptr) -> *const c_void),
    ) else {
        return null();
    };
    let domain = domain();
    let assembly = if domain.is_null() { null_mut() } else { open(domain, assembly_name) };
    if assembly.is_null() {
        super::warn(&format!("assembly {} not found", lossy(assembly_name)));
        return null();
    }
    get_image(assembly)
}

pub(super) unsafe extern "C" fn il2cpp_get_class(
    image: *const c_void,
    namespace: *const c_char,
    class_name: *const c_char,
) -> Ptr {
    if image.is_null() || namespace.is_null() || class_name.is_null() {
        return null_mut();
    }
    let Some(from_name) =
        export!(c"il2cpp_class_from_name": unsafe extern "C" fn(*const c_void, *const c_char, *const c_char) -> Ptr)
    else {
        return null_mut();
    };
    let class = from_name(image, namespace, class_name);
    if class.is_null() {
        super::warn(&format!("class {}.{} not found", lossy(namespace), lossy(class_name)));
    }
    class
}

pub(super) unsafe extern "C" fn il2cpp_get_method(class: Ptr, name: *const c_char, args_count: i32) -> *const c_void {
    if name.is_null() {
        return null();
    }
    let method = method_from_name(class, CStr::from_ptr(name), args_count);
    if method.is_null() {
        super::warn(&format!("method {} not found", lossy(name)));
    }
    method
}

pub(super) unsafe extern "C" fn il2cpp_get_method_addr(class: Ptr, name: *const c_char, args_count: i32) -> Ptr {
    if name.is_null() {
        return null_mut();
    }
    let method = method_from_name(class, CStr::from_ptr(name), args_count);
    if method.is_null() {
        super::warn(&format!("get_method_addr: {} = NULL", lossy(name)));
    }
    method_pointer(method)
}

pub(super) unsafe extern "C" fn il2cpp_class_get_methods(class: Ptr, iter: *mut Ptr) -> *const c_void {
    if class.is_null() || iter.is_null() {
        return null();
    }
    export!(c"il2cpp_class_get_methods": unsafe extern "C" fn(Ptr, *mut Ptr) -> *const c_void)
        .map_or(null(), |f| f(class, iter))
}

pub(super) unsafe extern "C" fn il2cpp_resolve_icall(name: *const c_char) -> Ptr {
    if name.is_null() {
        return null_mut();
    }
    export!(c"il2cpp_resolve_icall": unsafe extern "C" fn(*const c_char) -> Ptr).map_or(null_mut(), |f| f(name))
}

pub(super) unsafe extern "C" fn il2cpp_object_new(class: Ptr) -> Ptr {
    if class.is_null() {
        return null_mut();
    }
    export!(c"il2cpp_object_new": unsafe extern "C" fn(Ptr) -> Ptr).map_or(null_mut(), |f| f(class))
}

pub(super) unsafe extern "C" fn il2cpp_runtime_object_init(object: Ptr) {
    if object.is_null() {
        return;
    }
    if let Some(init) = export!(c"il2cpp_runtime_object_init": unsafe extern "C" fn(Ptr)) {
        init(object);
    }
}

pub(super) unsafe extern "C" fn il2cpp_string_new(text: *const c_char) -> Ptr {
    if text.is_null() {
        return null_mut();
    }
    export!(c"il2cpp_string_new": unsafe extern "C" fn(*const c_char) -> Ptr).map_or(null_mut(), |f| f(text))
}

pub(super) unsafe extern "C" fn il2cpp_string_chars(string: Ptr) -> *mut u16 {
    if string.is_null() {
        return null_mut();
    }
    export!(c"il2cpp_string_chars": unsafe extern "C" fn(Ptr) -> *mut u16).map_or(null_mut(), |f| f(string))
}

pub(super) unsafe extern "C" fn il2cpp_string_length(string: Ptr) -> i32 {
    if string.is_null() {
        return 0;
    }
    export!(c"il2cpp_string_length": unsafe extern "C" fn(Ptr) -> i32).map_or(0, |f| f(string))
}

pub(super) unsafe extern "C" fn il2cpp_create_array(element_class: Ptr, length: usize) -> Ptr {
    if element_class.is_null() {
        return null_mut();
    }
    export!(c"il2cpp_array_new": unsafe extern "C" fn(Ptr, usize) -> Ptr).map_or(null_mut(), |f| f(element_class, length))
}

pub(super) unsafe extern "C" fn il2cpp_get_main_thread() -> Ptr {
    let Some(attached) = export!(c"il2cpp_thread_get_all_attached_threads": unsafe extern "C" fn(*mut usize) -> *mut Ptr)
    else {
        return null_mut();
    };
    let mut size = 0usize;
    let threads = attached(&mut size);
    if threads.is_null() || size == 0 {
        return null_mut();
    }
    *threads
}

unsafe fn sync_context(thread: Ptr) -> Ptr {
    let method = cached_method(object_class(thread), c"GetMutableExecutionContext", 0);
    let code = method_pointer(method);
    if code.is_null() {
        return null_mut();
    }
    let get_exec_ctx: unsafe extern "C" fn(Ptr, *const c_void) -> Ptr = std::mem::transmute(code);
    let exec_ctx = get_exec_ctx(thread, method);
    let field = cached_field(object_class(exec_ctx), c"_syncContext");
    let Some(get_value) = export!(c"il2cpp_field_get_value": unsafe extern "C" fn(Ptr, Ptr, *mut c_void)) else {
        return null_mut();
    };
    if field.is_null() {
        return null_mut();
    }
    let mut sync_ctx: Ptr = null_mut();
    get_value(exec_ctx, field, (&mut sync_ctx as *mut Ptr).cast());
    sync_ctx
}

unsafe fn send_or_post_callback(callback: unsafe extern "C" fn()) -> Ptr {
    static CLASS: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
    let mut class = CLASS.load(Ordering::Acquire);
    if class.is_null() {
        let mscorlib = il2cpp_get_assembly_image(c"mscorlib.dll".as_ptr());
        class = il2cpp_get_class(mscorlib, c"System.Threading".as_ptr(), c"SendOrPostCallback".as_ptr());
        if class.is_null() {
            return null_mut();
        }
        CLASS.store(class, Ordering::Release);
    }
    let invoke = cached_method(class, c"Invoke", 1);
    let ctor = cached_method(class, c".ctor", 2);
    let ctor_code = method_pointer(ctor);
    if invoke.is_null() || ctor_code.is_null() {
        return null_mut();
    }
    let delegate = il2cpp_object_new(class);
    if delegate.is_null() {
        return null_mut();
    }
    let ctor_fn: unsafe extern "C" fn(Ptr, Ptr, *const c_void, *const c_void) = std::mem::transmute(ctor_code);
    ctor_fn(delegate, delegate, invoke, ctor);
    let words = delegate.cast::<usize>();
    *words.add(2) = callback as usize;
    *words.add(3) = callback as usize;
    delegate
}

pub(super) unsafe extern "C" fn il2cpp_schedule_on_thread(thread: Ptr, callback: unsafe extern "C" fn()) {
    if thread.is_null() {
        return;
    }
    let sync_ctx = sync_context(thread);
    if sync_ctx.is_null() {
        super::warn("synchronization context is null, callback not scheduled");
        return;
    }
    let post = cached_method(object_class(sync_ctx), c"Post", 2);
    let post_code = method_pointer(post);
    let delegate = send_or_post_callback(callback);
    if post_code.is_null() || delegate.is_null() {
        super::warn("SynchronizationContext.Post or SendOrPostCallback unavailable, callback not scheduled");
        return;
    }
    let post_fn: unsafe extern "C" fn(Ptr, Ptr, Ptr, *const c_void) = std::mem::transmute(post_code);
    post_fn(sync_ctx, delegate, null_mut(), post);
}

pub(super) unsafe extern "C" fn il2cpp_get_singleton_like_instance(class: Ptr) -> Ptr {
    let method = method_from_name(class, c"get_Instance", 0);
    if method.is_null() {
        super::warn("SingletonLike: get_Instance method not found");
        return null_mut();
    }
    let Some(invoke) =
        export!(c"il2cpp_runtime_invoke": unsafe extern "C" fn(*const c_void, Ptr, *mut Ptr, *mut Ptr) -> Ptr)
    else {
        return null_mut();
    };
    let mut exception: Ptr = null_mut();
    let instance = invoke(method, null_mut(), null_mut(), &mut exception);
    if !exception.is_null() {
        super::warn("SingletonLike: get_Instance threw an exception");
    }
    instance
}
