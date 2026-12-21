//! Debug: calls the game's request compress / response decompress helpers.

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::il2cpp_lookup::{find_class, lookup, require};
use super::replay::{hex_encode, hex_to_bytes};
use crate::telemetry::{debug_log, Api, API};

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 64 * 1024 * 1024;

const MAX_PENDING: usize = 4;

const ARRAY_LENGTH_OFFSET: usize = 0x18;
const ARRAY_DATA_OFFSET: usize = 0x20;

static SLOT: Mutex<Slot> = Mutex::new(Slot {
    next_id: 1,
    job: None,
    result: None,
});
static DONE: Condvar = Condvar::new();

static SERIAL: Mutex<()> = Mutex::new(());
static RESOLVED: Mutex<Option<Resolved>> = Mutex::new(None);
static PENDING: AtomicUsize = AtomicUsize::new(0);

type FnGetMainThread = unsafe extern "C" fn() -> *mut c_void;
type FnScheduleOnThread = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());
type FnGetMethod = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *const c_void;
type FnCreateArray = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;
type FnRuntimeInvoke = unsafe extern "C" fn(
    *const c_void,
    *mut c_void,
    *mut *mut c_void,
    *mut *mut c_void,
) -> *mut c_void;
type FnObjectGetClass = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnClassGetName = unsafe extern "C" fn(*mut c_void) -> *const c_char;

#[derive(Debug, Deserialize)]
pub(crate) struct DecompressRequest {
    #[serde(default)]
    pub input_text: Option<String>,

    #[serde(default)]
    pub input_hex: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DecompressResult {
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub output_hex: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CompressRequest {
    pub input_hex: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct CompressResult {
    pub input_bytes: usize,
    pub output_bytes: usize,

    pub output_hex: String,

    pub output_text: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Compress,
    Decompress,
}

impl Operation {
    fn method_name(self) -> &'static str {
        match self {
            Operation::Compress => "CompressRequest",
            Operation::Decompress => "DecompressResponse",
        }
    }
}

#[derive(Clone, Copy)]
struct Resolved {
    create_array: usize,
    runtime_invoke: usize,
    object_get_class: usize,
    class_get_name: usize,
    class_get_namespace: usize,
    byte_class: usize,
    compress: usize,
    decompress: usize,
}

impl Resolved {
    fn method(&self, operation: Operation) -> Result<usize, String> {
        let method = match operation {
            Operation::Compress => self.compress,
            Operation::Decompress => self.decompress,
        };
        if method == 0 {
            Err(format!(
                "HttpHelper.{}(byte[]) not found",
                operation.method_name()
            ))
        } else {
            Ok(method)
        }
    }
}

struct Slot {
    next_id: u64,
    job: Option<(u64, Operation, Vec<u8>)>,
    result: Option<(u64, Result<Vec<u8>, String>)>,
}

struct PendingGuard;

impl PendingGuard {
    fn acquire() -> Result<Self, String> {
        if PENDING.fetch_add(1, Ordering::SeqCst) >= MAX_PENDING {
            PENDING.fetch_sub(1, Ordering::SeqCst);
            return Err("too many codec calls pending, try again later".to_string());
        }
        Ok(PendingGuard)
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::SeqCst);
    }
}

unsafe fn resolve(api: &Api) -> Result<Resolved, String> {
    if let Ok(guard) = RESOLVED.lock() {
        if let Some(resolved) = *guard {
            return Ok(resolved);
        }
    }
    let get_method: FnGetMethod = std::mem::transmute(require(api, "il2cpp_get_method")?);
    let helper_class = find_class(api, &["umamusume.dll", "umamusume"], "Gallop", "HttpHelper")?;
    let find = |name: &str| -> usize {
        let Ok(name_c) = CString::new(name) else {
            return 0;
        };
        get_method(helper_class as *mut c_void, name_c.as_ptr(), 1) as usize
    };
    let resolved = Resolved {
        create_array: require(api, "il2cpp_create_array")?,
        runtime_invoke: require(api, "il2cpp_runtime_invoke")?,
        object_get_class: lookup(api, "il2cpp_object_get_class") as usize,
        class_get_name: lookup(api, "il2cpp_class_get_name") as usize,
        class_get_namespace: lookup(api, "il2cpp_class_get_namespace") as usize,
        byte_class: find_class(api, &["mscorlib.dll", "mscorlib"], "System", "Byte")?,
        compress: find(Operation::Compress.method_name()),
        decompress: find(Operation::Decompress.method_name()),
    };
    if let Ok(mut guard) = RESOLVED.lock() {
        *guard = Some(resolved);
    }
    debug_log("[codec] HttpHelper.CompressRequest/DecompressResponse resolved");
    Ok(resolved)
}

unsafe fn exception_name(resolved: &Resolved, exception: *mut c_void) -> String {
    if resolved.object_get_class == 0 || resolved.class_get_name == 0 {
        return "unknown kind".to_string();
    }
    let get_class: FnObjectGetClass = std::mem::transmute(resolved.object_get_class);
    let get_name: FnClassGetName = std::mem::transmute(resolved.class_get_name);
    let class = get_class(exception);
    if class.is_null() {
        return "unknown kind".to_string();
    }
    let read = |pointer: *const c_char| {
        if pointer.is_null() {
            String::new()
        } else {
            CStr::from_ptr(pointer).to_string_lossy().into_owned()
        }
    };
    let name = read(get_name(class));
    if resolved.class_get_namespace == 0 {
        return name;
    }
    let get_namespace: FnClassGetName = std::mem::transmute(resolved.class_get_namespace);
    let namespace = read(get_namespace(class));
    if namespace.is_empty() {
        name
    } else {
        format!("{namespace}.{name}")
    }
}

unsafe fn invoke_codec(operation: Operation, input: &[u8]) -> Result<Vec<u8>, String> {
    let api = API.ok_or_else(|| "Hachimi API not initialized".to_string())?;
    let resolved = resolve(&api)?;
    let method = resolved.method(operation)?;
    let name = operation.method_name();
    let create_array: FnCreateArray = std::mem::transmute(resolved.create_array);
    let runtime_invoke: FnRuntimeInvoke = std::mem::transmute(resolved.runtime_invoke);

    let array = create_array(resolved.byte_class as *mut c_void, input.len());
    if array.is_null() {
        return Err("could not create the input byte[]".to_string());
    }
    std::ptr::copy_nonoverlapping(
        input.as_ptr(),
        (array as *mut u8).add(ARRAY_DATA_OFFSET),
        input.len(),
    );

    let mut params: [*mut c_void; 1] = [array];
    let mut exception: *mut c_void = std::ptr::null_mut();
    let output = runtime_invoke(
        method as *const c_void,
        std::ptr::null_mut(),
        params.as_mut_ptr(),
        &mut exception,
    );
    if !exception.is_null() {
        return Err(format!(
            "{name} threw exception {}",
            exception_name(&resolved, exception)
        ));
    }
    if output.is_null() {
        return Err(format!("{name} returned null"));
    }
    let length = *((output as *const u8).add(ARRAY_LENGTH_OFFSET) as *const usize);
    if length > MAX_OUTPUT_BYTES {
        return Err(format!("unexpected output length: {length} bytes"));
    }
    Ok(std::slice::from_raw_parts((output as *const u8).add(ARRAY_DATA_OFFSET), length).to_vec())
}

unsafe extern "C" fn run_on_main_thread() {
    let job = SLOT.lock().ok().and_then(|mut slot| slot.job.take());
    let Some((id, operation, input)) = job else {
        return;
    };

    let result = catch_unwind(AssertUnwindSafe(|| {
        super::agnes_request::as_plugin_call(|| invoke_codec(operation, &input))
    }))
    .unwrap_or_else(|_| Err(format!("panic calling {}", operation.method_name())));
    if let Ok(mut slot) = SLOT.lock() {
        slot.result = Some((id, result));
    }
    DONE.notify_all();
}

fn validate_base64(input: &[u8]) -> Result<(), String> {
    if input.is_empty() {
        return Err("empty input".to_string());
    }
    if input.len() > MAX_INPUT_BYTES {
        return Err(format!("input too large (max {MAX_INPUT_BYTES} bytes)"));
    }
    if let Some(position) = input
        .iter()
        .position(|byte| !(byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=')))
    {
        return Err(format!(
            "byte {position} (0x{:02x}) is not a base64 character; DecompressResponse takes a base64 string like the original response body",
            input[position]
        ));
    }
    if input.len() % 4 != 0 {
        return Err(format!(
            "length {} is not a multiple of 4, not valid base64",
            input.len()
        ));
    }
    Ok(())
}

fn parse_input(request: &DecompressRequest) -> Result<Vec<u8>, String> {
    let bytes = match (&request.input_text, &request.input_hex) {
        (Some(text), _) if !text.trim().is_empty() => text
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect(),
        (_, Some(hex)) if !hex.trim().is_empty() => {
            hex_to_bytes(hex).map_err(|error| format!("input_hex: {error}"))?
        }
        _ => return Err("expected input_text or input_hex".to_string()),
    };
    validate_base64(&bytes)?;
    Ok(bytes)
}

fn run_codec(operation: Operation, input: Vec<u8>) -> Result<Vec<u8>, String> {
    let _pending = PendingGuard::acquire()?;
    let api = unsafe { API }.ok_or_else(|| "Hachimi API not initialized".to_string())?;
    let (get_main_thread, schedule) = unsafe {
        let get_main_thread: FnGetMainThread =
            std::mem::transmute(require(&api, "il2cpp_get_main_thread")?);
        let schedule: FnScheduleOnThread =
            std::mem::transmute(require(&api, "il2cpp_schedule_on_thread")?);
        (get_main_thread, schedule)
    };
    let main_thread = unsafe { get_main_thread() };
    if main_thread.is_null() {
        return Err("the game's main thread is not ready".to_string());
    }

    let _serial = SERIAL
        .lock()
        .map_err(|_| "codec lock poisoned".to_string())?;
    let started = Instant::now();
    let id = {
        let mut slot = SLOT
            .lock()
            .map_err(|_| "codec slot poisoned".to_string())?;
        let id = slot.next_id;
        slot.next_id += 1;
        slot.job = Some((id, operation, input));
        slot.result = None;
        id
    };
    unsafe { schedule(main_thread, run_on_main_thread) };

    let mut slot = SLOT
        .lock()
        .map_err(|_| "codec slot poisoned".to_string())?;
    loop {
        if let Some((result_id, _)) = &slot.result {
            if *result_id == id {
                let (_, result) = slot.result.take().expect("checked above");
                return result;
            }
        }
        let remaining = TIMEOUT.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            if matches!(&slot.job, Some((job_id, _, _)) if *job_id == id) {
                slot.job = None;
            }
            return Err(format!(
                "the main thread did not run the job within {} seconds (is the game open and responsive?)",
                TIMEOUT.as_secs()
            ));
        }
        slot = DONE
            .wait_timeout(slot, remaining)
            .map_err(|_| "codec slot poisoned".to_string())?
            .0;
    }
}

pub(crate) fn decompress_response(request: &DecompressRequest) -> Result<DecompressResult, String> {
    let input = parse_input(request)?;
    let input_bytes = input.len();
    let started = Instant::now();
    let output = run_codec(Operation::Decompress, input)?;
    Ok(DecompressResult {
        input_bytes,
        output_bytes: output.len(),
        output_hex: hex_encode(&output),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn parse_compress_input(request: &CompressRequest) -> Result<Vec<u8>, String> {
    if request.input_hex.trim().is_empty() {
        return Err("empty input".to_string());
    }
    let bytes = hex_to_bytes(&request.input_hex).map_err(|error| format!("input_hex: {error}"))?;
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(format!("input too large (max {MAX_INPUT_BYTES} bytes)"));
    }
    if !super::native_replay::is_single_msgpack_value(&bytes) {
        return Err(
            "the input is not exactly one complete MessagePack value (missing or extra bytes)"
                .to_string(),
        );
    }
    Ok(bytes)
}

pub(crate) fn compress_request(request: &CompressRequest) -> Result<CompressResult, String> {
    let input = parse_compress_input(request)?;
    let input_bytes = input.len();
    let started = Instant::now();
    let output = run_codec(Operation::Compress, input)?;
    let output_text = std::str::from_utf8(&output)
        .ok()
        .filter(|text| text.is_ascii())
        .map(str::to_owned);
    Ok(CompressResult {
        input_bytes,
        output_bytes: output.len(),
        output_hex: hex_encode(&output),
        output_text,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests;
