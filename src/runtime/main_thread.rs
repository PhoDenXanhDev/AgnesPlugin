//! Runs work on Unity's main thread.

use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};

use crate::telemetry::{debug_log, il2cpp_lookup, Api, API};

const STOP: usize = 0;

// SAFETY: `il2cpp_schedule_on_thread` allocates managed objects, so it must be called from a thread
// attached to IL2CPP. This thread attaches once, is marked background, and detaches on shutdown so
// the runtime does not wait for it.
static DISPATCH: OnceLock<Option<std::sync::mpsc::Sender<usize>>> = OnceLock::new();
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

type FnGetMainThread = unsafe extern "C" fn() -> *mut c_void;
type FnSchedule = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());
type FnDomainGet = unsafe extern "C" fn() -> *mut c_void;
type FnThreadAttach = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnThreadDetach = unsafe extern "C" fn(*mut c_void);
type FnObjectGetClass = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnGetMethodFromName = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *mut c_void;
type FnRuntimeInvoke = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
    *mut *mut c_void,
) -> *mut c_void;

type Job = Box<dyn FnOnce() + Send>;

unsafe fn mark_background(api: &Api, thread: *mut c_void) {
    let get_class = il2cpp_lookup(api, "il2cpp_object_get_class");
    let get_method = il2cpp_lookup(api, "il2cpp_class_get_method_from_name");
    let invoke = il2cpp_lookup(api, "il2cpp_runtime_invoke");
    if get_class.is_null() || get_method.is_null() || invoke.is_null() {
        debug_log("dispatch: missing IL2CPP functions to set IsBackground");
        return;
    }
    let class = std::mem::transmute::<*mut c_void, FnObjectGetClass>(get_class)(thread);
    let method = if class.is_null() {
        std::ptr::null_mut()
    } else {
        std::mem::transmute::<*mut c_void, FnGetMethodFromName>(get_method)(
            class,
            c"set_IsBackground".as_ptr(),
            1,
        )
    };
    if method.is_null() {
        debug_log("dispatch: Thread.set_IsBackground not found");
        return;
    }
    let mut value = true;
    let mut args = [&mut value as *mut bool as *mut c_void];
    let mut exc: *mut c_void = std::ptr::null_mut();
    let invoke = std::mem::transmute::<*mut c_void, FnRuntimeInvoke>(invoke);
    invoke(method, thread, args.as_mut_ptr(), &mut exc);
    if exc.is_null() {
        debug_log("dispatch: dispatcher thread is background (quitting does not wait for it)");
    } else {
        debug_log("dispatch: Thread.set_IsBackground threw an exception");
    }
}

pub(super) fn stop_dispatcher() {
    if let Some(Some(tx)) = DISPATCH.get() {
        let _ = tx.send(STOP);
    }
}

fn dispatcher(api: Api) -> Option<std::sync::mpsc::Sender<usize>> {
    let (tx, rx) = std::sync::mpsc::channel::<usize>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
    std::thread::Builder::new()
        .name("agnes-il2cpp-dispatch".into())
        .spawn(move || unsafe {
            let domain_get = il2cpp_lookup(&api, "il2cpp_domain_get");
            let attach = il2cpp_lookup(&api, "il2cpp_thread_attach");
            let detach = il2cpp_lookup(&api, "il2cpp_thread_detach");
            let get_main = il2cpp_lookup(&api, "il2cpp_get_main_thread");
            let schedule = il2cpp_lookup(&api, "il2cpp_schedule_on_thread");
            if domain_get.is_null() || attach.is_null() || get_main.is_null() || schedule.is_null() {
                debug_log("dispatch: missing il2cpp_domain_get / thread_attach / get_main_thread / schedule_on_thread");
                let _ = ready_tx.send(false);
                return;
            }
            let domain = std::mem::transmute::<*mut c_void, FnDomainGet>(domain_get)();
            let me = if domain.is_null() {
                std::ptr::null_mut()
            } else {
                std::mem::transmute::<*mut c_void, FnThreadAttach>(attach)(domain)
            };
            if me.is_null() {
                debug_log("dispatch: could not attach to IL2CPP");
                let _ = ready_tx.send(false);
                return;
            }
            debug_log("dispatch: dispatcher thread attached to IL2CPP");
            mark_background(&api, me);
            let _ = ready_tx.send(true);
            let get_main: FnGetMainThread = std::mem::transmute(get_main);
            let schedule: FnSchedule = std::mem::transmute(schedule);
            while let Ok(f) = rx.recv() {
                if f == STOP {
                    if !detach.is_null() {
                        std::mem::transmute::<*mut c_void, FnThreadDetach>(detach)(me);
                    }
                    debug_log("dispatch: game quitting, dispatcher thread detached from IL2CPP");
                    return;
                }
                let thread = get_main();
                if !thread.is_null() {
                    schedule(thread, std::mem::transmute::<usize, unsafe extern "C" fn()>(f));
                }
            }
        })
        .ok()?;
    ready_rx.recv().ok().filter(|ok| *ok).map(|_| tx)
}

pub(crate) unsafe fn schedule_fn(api: &Api, f: unsafe extern "C" fn()) -> bool {
    if super::is_shutting_down() {
        return false;
    }
    let api = *api;
    match DISPATCH.get_or_init(|| dispatcher(api)) {
        Some(tx) => tx.send(f as usize).is_ok(),
        None => false,
    }
}

unsafe extern "C" fn run_jobs() {
    let _timer = crate::telemetry::perf::MAIN_JOBS.time();
    let jobs: Vec<Job> = std::mem::take(&mut *JOBS.lock().unwrap_or_else(|e| e.into_inner()));
    if !jobs.is_empty() {
        crate::telemetry::perf::MAIN_JOBS.mark_work();
    }
    for job in jobs {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    }
}

pub(crate) fn post_to_main(f: impl FnOnce() + Send + 'static) -> bool {
    if super::is_shutting_down() {
        return false;
    }
    let Some(api) = (unsafe { API }) else {
        return false;
    };
    JOBS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(f));
    if !unsafe { schedule_fn(&api, run_jobs) } {
        debug_log("post_to_main: not posted to the main thread yet; the job runs on a later turn");
    }
    true
}

pub(crate) fn run_on_main<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
    timeout_ms: u64,
) -> Result<T, String> {
    if super::is_shutting_down() {
        return Err("game is quitting".into());
    }
    let api = unsafe { API }.ok_or("plugin not ready")?;
    let (tx, rx) = std::sync::mpsc::channel();
    JOBS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(move || {
            let _ = tx.send(f());
        }));
    if !unsafe { schedule_fn(&api, run_jobs) } {
        return Err("could not post the job to the main thread".into());
    }
    rx.recv_timeout(std::time::Duration::from_millis(timeout_ms))
        .map_err(|_| "main thread did not respond in time (game under heavy load?)".to_string())
}
