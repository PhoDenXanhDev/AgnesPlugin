//! Process memory, IL2CPP GC heap, threads and loaded modules.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::telemetry::*;

mod cleanup;
mod gpu;
mod random;
pub(crate) use cleanup::cleanup;
pub(crate) use random::os_random;

const SAMPLE_MS: u64 = 500;

const GPU_EVERY: u64 = 2;
const HISTORY: usize = 600;

const IDLE_AFTER_MS: u64 = 5_000;

const GC_DROP_BYTES: i64 = 512 * 1024;
const INVALID_HANDLE: Handle = -1isize as Handle;
const TH32CS_SNAPTHREAD: u32 = 0x4;
const TH32CS_SNAPMODULE: u32 = 0x8;
const TH32CS_SNAPMODULE32: u32 = 0x10;
const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x0800;

static STATE: Mutex<Option<State>> = Mutex::new(None);
static SAMPLER: AtomicBool = AtomicBool::new(false);
static LAST_ASK: AtomicU64 = AtomicU64::new(0);
static MAIN_TID: AtomicU32 = AtomicU32::new(0);

type Handle = *mut c_void;

extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Thread32First(snap: Handle, entry: *mut ThreadEntry32) -> i32;
    fn Thread32Next(snap: Handle, entry: *mut ThreadEntry32) -> i32;
    fn Module32FirstW(snap: Handle, entry: *mut ModuleEntry32W) -> i32;
    fn Module32NextW(snap: Handle, entry: *mut ModuleEntry32W) -> i32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> Handle;
    fn GetThreadTimes(
        t: Handle,
        c: *mut FileTime,
        e: *mut FileTime,
        k: *mut FileTime,
        u: *mut FileTime,
    ) -> i32;
    fn GetProcessTimes(
        p: Handle,
        c: *mut FileTime,
        e: *mut FileTime,
        k: *mut FileTime,
        u: *mut FileTime,
    ) -> i32;
    fn CloseHandle(h: Handle) -> i32;
    fn K32GetProcessMemoryInfo(p: Handle, out: *mut ProcessMemoryCountersEx, cb: u32) -> i32;
    fn GetModuleHandleA(name: *const u8) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    fn LocalFree(p: *mut c_void) -> *mut c_void;
}

type GetThreadDescriptionFn = unsafe extern "system" fn(Handle, *mut *mut u16) -> i32;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    lo: u32,
    hi: u32,
}
impl FileTime {
    fn ticks(self) -> u64 {
        ((self.hi as u64) << 32) | self.lo as u64
    }
}

#[repr(C)]
struct ThreadEntry32 {
    size: u32,
    usage: u32,
    thread_id: u32,
    owner_pid: u32,
    base_pri: i32,
    delta_pri: i32,
    flags: u32,
}

#[repr(C)]
struct ModuleEntry32W {
    size: u32,
    module_id: u32,
    pid: u32,
    glbl_usage: u32,
    proc_usage: u32,
    base: *mut u8,
    base_size: u32,
    module: Handle,
    name: [u16; 256],
    path: [u16; 260],
}

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCountersEx {
    cb: u32,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_nonpaged: usize,
    quota_nonpaged: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
}

struct ThreadInfo {
    id: u32,
    name: String,
    priority: i32,
    cpu_ticks: u64,
    created: u64,
}

struct Sample {
    ms: u64,
    working_set: usize,
    private: usize,
    gc_heap: i64,
    gc_used: i64,
    cpu: f64,

    gpu: f64,
    vram: u64,
    gpu_shared: u64,
}

#[derive(Default)]
struct State {
    samples: VecDeque<Sample>,
    gcs: VecDeque<(u64, i64)>,
    gc_count: u64,
    last_cpu: Option<(u64, u64)>,

    last_threads: HashMap<u32, (u64, u64)>,

    last_gpu: Option<gpu::GpuReading>,
}

fn get_thread_description() -> Option<GetThreadDescriptionFn> {
    unsafe {
        let k = GetModuleHandleA(b"kernel32.dll\0".as_ptr());
        if k.is_null() {
            return None;
        }
        let p = GetProcAddress(k, b"GetThreadDescription\0".as_ptr());
        (!p.is_null()).then(|| std::mem::transmute::<*mut c_void, GetThreadDescriptionFn>(p))
    }
}

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

fn now_ticks() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64 / 100)
        .unwrap_or(0)
}

fn process_memory() -> Option<ProcessMemoryCountersEx> {
    let mut m = ProcessMemoryCountersEx {
        cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
        ..Default::default()
    };
    (unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.cb) } != 0).then_some(m)
}

fn gc_heap() -> Option<(i64, i64)> {
    let api = unsafe { API }?;
    type SizeFn = unsafe extern "C" fn() -> i64;
    unsafe {
        let heap = crate::telemetry::il2cpp_lookup(&api, "il2cpp_gc_get_heap_size");
        let used = crate::telemetry::il2cpp_lookup(&api, "il2cpp_gc_get_used_size");
        if heap.is_null() || used.is_null() {
            return None;
        }
        let heap = std::mem::transmute::<*mut c_void, SizeFn>(heap)();
        let used = std::mem::transmute::<*mut c_void, SizeFn>(used)();
        Some((heap, used))
    }
}

fn process_cpu_ticks() -> Option<u64> {
    let (mut c, mut e, mut k, mut u) = Default::default();
    (unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } != 0)
        .then(|| k.ticks() + u.ticks())
}

/// Lists the process threads with their start module and CPU times.
fn list_threads() -> Vec<ThreadInfo> {
    let mut out = Vec::new();
    let describe = get_thread_description();
    unsafe {
        let pid = GetCurrentProcessId();
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE || snap.is_null() {
            return out;
        }
        let mut e: ThreadEntry32 = std::mem::zeroed();
        e.size = std::mem::size_of::<ThreadEntry32>() as u32;
        let mut ok = Thread32First(snap, &mut e) != 0;
        while ok {
            if e.owner_pid == pid {
                let mut info = ThreadInfo {
                    id: e.thread_id,
                    name: String::new(),
                    priority: e.base_pri + e.delta_pri,
                    cpu_ticks: 0,
                    created: 0,
                };
                let h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, e.thread_id);
                if !h.is_null() {
                    let (mut c, mut x, mut k, mut u) = Default::default();
                    if GetThreadTimes(h, &mut c, &mut x, &mut k, &mut u) != 0 {
                        info.cpu_ticks = k.ticks() + u.ticks();
                        info.created = c.ticks();
                    }
                    if let Some(describe) = describe {
                        let mut p: *mut u16 = std::ptr::null_mut();
                        if describe(h, &mut p) >= 0 && !p.is_null() {
                            let mut len = 0;
                            while len < 256 && *p.add(len) != 0 {
                                len += 1;
                            }
                            info.name =
                                String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                            LocalFree(p as *mut c_void);
                        }
                    }
                    CloseHandle(h);
                }
                out.push(info);
            }
            ok = Thread32Next(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

fn list_modules() -> Vec<Value> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(
            TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32,
            GetCurrentProcessId(),
        );
        if snap == INVALID_HANDLE || snap.is_null() {
            return out;
        }
        let mut e: ModuleEntry32W = std::mem::zeroed();
        e.size = std::mem::size_of::<ModuleEntry32W>() as u32;
        let mut ok = Module32FirstW(snap, &mut e) != 0;
        while ok {
            out.push(json!({
                "name": wide_to_string(&e.name),
                "path": wide_to_string(&e.path),
                "base": format!("{:#x}", e.base as usize),
                "size": e.base_size,
            }));
            ok = Module32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

fn cpu_count() -> f64 {
    std::thread::available_parallelism()
        .map(|n| n.get() as f64)
        .unwrap_or(1.0)
}

fn take_sample(st: &mut State) {
    let mem = process_memory();
    let gc = gc_heap();
    let now_real = now_ticks();
    let cpu = match (process_cpu_ticks(), st.last_cpu) {
        (Some(t), Some((pt, pr))) if now_real > pr => {
            (t.saturating_sub(pt)) as f64 / (now_real - pr) as f64 / cpu_count() * 100.0
        }
        _ => 0.0,
    };
    if let Some(t) = process_cpu_ticks() {
        st.last_cpu = Some((t, now_real));
    }
    let (gc_heap, gc_used) = gc.unwrap_or((0, 0));
    let ms = now_millis();
    if let Some(prev) = st.samples.back() {
        let drop = prev.gc_used - gc_used;
        if gc.is_some() && drop >= GC_DROP_BYTES {
            st.gc_count += 1;
            st.gcs.push_back((ms, drop));
            while st.gcs.len() > 200 {
                st.gcs.pop_front();
            }
        }
    }
    st.samples.push_back(Sample {
        ms,
        working_set: mem.as_ref().map_or(0, |m| m.working_set),
        private: mem.as_ref().map_or(0, |m| m.private),
        gc_heap,
        gc_used,
        cpu,
        gpu: st.last_gpu.as_ref().and_then(|g| g.util).unwrap_or(-1.0),
        vram: st.last_gpu.as_ref().map_or(0, |g| g.dedicated),
        gpu_shared: st.last_gpu.as_ref().map_or(0, |g| g.shared),
    });
    while st.samples.len() > HISTORY {
        st.samples.pop_front();
    }
}

fn ensure_sampler() {
    LAST_ASK.store(now_millis(), Ordering::Relaxed);
    if SAMPLER.swap(true, Ordering::AcqRel) {
        return;
    }

    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(State::default());
    std::thread::Builder::new()
        .name("AgnesPlugin system sampler".into())
        .spawn(|| {
            let mut gpu = gpu::GpuCounters::open(unsafe { GetCurrentProcessId() });
            let mut tick = 0u64;
            loop {
                if now_millis().saturating_sub(LAST_ASK.load(Ordering::Relaxed)) > IDLE_AFTER_MS {
                    break;
                }

                let reading = (tick % GPU_EVERY == 0)
                    .then(|| gpu.as_mut().and_then(|g| g.read()))
                    .flatten();
                tick += 1;
                {
                    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
                    let st = g.get_or_insert_with(State::default);
                    if reading.is_some() {
                        st.last_gpu = reading;
                    }
                    take_sample(st);
                }
                std::thread::sleep(std::time::Duration::from_millis(SAMPLE_MS));
            }
            SAMPLER.store(false, Ordering::Release);
        })
        .map_err(|_| SAMPLER.store(false, Ordering::Release))
        .ok();
}

fn main_thread_id() -> Option<u32> {
    let cached = MAIN_TID.load(Ordering::Relaxed);
    if cached != 0 {
        return Some(cached);
    }
    let id = crate::runtime::run_on_main(|| unsafe { GetCurrentThreadId() }, 1000).ok()?;
    MAIN_TID.store(id, Ordering::Relaxed);
    Some(id)
}

pub(crate) fn system_snapshot(since_ms: u64, modules: bool) -> Value {
    ensure_sampler();
    let main_tid = main_thread_id();
    let own_tid = unsafe { GetCurrentThreadId() };
    let mem = process_memory();
    let gc = gc_heap();
    let now_real = now_ticks();
    let threads = list_threads();

    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = g.get_or_insert_with(State::default);
    let cpus = cpu_count();
    let mut thread_rows: Vec<Value> = threads
        .iter()
        .map(|t| {
            let cpu = st
                .last_threads
                .get(&t.id)
                .filter(|(_, real)| now_real > *real)
                .map(|(ticks, real)| {
                    t.cpu_ticks.saturating_sub(*ticks) as f64 / (now_real - real) as f64 * 100.0
                });
            let mut name = t.name.clone();
            if Some(t.id) == main_tid {
                name = if name.is_empty() {
                    "Unity main thread".into()
                } else {
                    format!("{name} (Unity main)")
                };
            }
            json!({
                "id": t.id,
                "name": name,
                "main": Some(t.id) == main_tid,
                "plugin": name.starts_with("AgnesPlugin") || t.id == own_tid,
                "priority": t.priority,
                "cpu_total_ms": t.cpu_ticks / 10_000,

                "cpu": cpu.map(|c| (c * 10.0).round() / 10.0),
            })
        })
        .collect();
    st.last_threads = threads
        .iter()
        .map(|t| (t.id, (t.cpu_ticks, now_real)))
        .collect();
    thread_rows.sort_by(|a, b| {
        let k = |v: &Value| {
            (
                v["cpu"].as_f64().unwrap_or(-1.0),
                v["cpu_total_ms"].as_u64().unwrap_or(0) as f64,
            )
        };
        k(b).partial_cmp(&k(a)).unwrap_or(std::cmp::Ordering::Equal)
    });

    let history: Vec<Value> = st
        .samples
        .iter()
        .filter(|s| s.ms > since_ms)
        .map(|s| {
            json!({
                "ms": s.ms, "ws": s.working_set, "private": s.private,
                "gc_heap": s.gc_heap, "gc_used": s.gc_used, "cpu": (s.cpu * 10.0).round() / 10.0,
                "gpu": (s.gpu >= 0.0).then(|| (s.gpu * 10.0).round() / 10.0),
                "vram": s.vram, "gpu_shared": s.gpu_shared,
            })
        })
        .collect();
    let gcs: Vec<Value> = st
        .gcs
        .iter()
        .filter(|(ms, _)| *ms > since_ms)
        .map(|(ms, b)| json!({ "ms": ms, "freed": b }))
        .collect();

    let mut out = json!({
        "ms": now_millis(),
        "cpus": cpus,
        "memory": mem.map(|m| json!({
            "working_set": m.working_set, "peak_working_set": m.peak_working_set,
            "private": m.private, "page_faults": m.page_faults,
        })),
        "gc": gc.map(|(heap, used)| json!({ "heap": heap, "used": used, "free": heap - used })),
        "gc_count": st.gc_count,

        "gpu": st.last_gpu.as_ref().map(|g| json!({
            "util": g.util.map(|u| (u * 10.0).round() / 10.0),
            "engines": g.engines.iter().map(|(k, v)| (k.clone(), json!((v * 10.0).round() / 10.0))).collect::<serde_json::Map<_, _>>(),
            "dedicated": g.dedicated,
            "shared": g.shared,
        })),
        "gcs": gcs,
        "history": history,
        "sample_ms": SAMPLE_MS,
        "threads": thread_rows,
        "perf": crate::telemetry::perf::perf_json(),
    });
    drop(g);
    if modules {
        out["modules"] = json!(list_modules());
    }
    out
}
