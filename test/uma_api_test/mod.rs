//! Network request trace (hooked in every build).

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::Serialize;

use crate::config::TraceMode;
use crate::telemetry::{debug_log, find_method_addr, now_millis, read_il2cpp_string, Api};

macro_rules! crypto_hook1 {
    ($hook:ident, $orig:ident, $name:literal, $kind:literal, $in_kind:expr, $out_kind:expr) => {
        static $orig: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn $hook(arg: *mut c_void, method: *const c_void) -> *mut c_void {
            let original = $orig.load(Ordering::Acquire);
            if original == 0 {
                debug_log(concat!("[trace] original ", $name, " pointer unavailable"));
                return std::ptr::null_mut();
            }
            let original: UnaryFn = std::mem::transmute(original);
            if !recording() {
                return original(arg, method);
            }
            let call = CryptoCall::enter();
            let input = describe($in_kind, arg);
            let result = original(arg, method);
            let output = describe($out_kind, result);
            call.finish($name, $kind, input, output);
            result
        }
    };
}

macro_rules! crypto_hook2 {
    ($hook:ident, $orig:ident, $name:literal, $kind:literal, $in_kind:expr, $out_kind:expr) => {
        static $orig: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn $hook(
            arg0: *mut c_void,
            arg1: *mut c_void,
            method: *const c_void,
        ) -> *mut c_void {
            let original = $orig.load(Ordering::Acquire);
            if original == 0 {
                debug_log(concat!("[trace] original ", $name, " pointer unavailable"));
                return std::ptr::null_mut();
            }
            let original: BinaryFn = std::mem::transmute(original);
            if !recording() {
                return original(arg0, arg1, method);
            }
            let call = CryptoCall::enter();
            let input = describe($in_kind, arg0);
            let result = original(arg0, arg1, method);
            let output = describe($out_kind, result);
            call.finish($name, $kind, input, output);
            result
        }
    };
}

macro_rules! install_hook {
    ($api:expr, $interceptor:expr, $asm:literal, $ns:literal, $class:literal, $method:literal, $argc:expr, $hook:ident, $slot:ident) => {
        if $slot.load(Ordering::Acquire) == 0 {
            match find_method_addr($api, $asm, $ns, $class, $method, $argc) {
                Some(address) => {
                    let original = ($api.interceptor_hook)(
                        $interceptor,
                        address as *mut c_void,
                        $hook as *mut c_void,
                    );
                    if original.is_null() {
                        debug_log(concat!("[trace] ", $class, ".", $method, " hook failed"));
                    } else {
                        $slot.store(original as usize, Ordering::Release);
                        debug_log(concat!("[trace] ", $class, ".", $method, " hook installed"));
                    }
                }
                None => debug_log(concat!("[trace] ", $class, ".", $method, " not found")),
            }
        }
    };
}

const MAX_EVENTS: usize = 500;
const MAX_PENDING: usize = 256;
const START_SESSION_ENDPOINT: &str = "/umamusume/tool/start_session";
const START_SESSION_BODY_SCHEMA: &[&str] = &[
    "attestation_type",
    "device_token",
    "viewer_id",
    "device",
    "device_id",
    "device_name",
    "graphics_device_name",
    "ip_address",
    "platform_os_version",
    "carrier",
    "keychain",
    "locale",
    "button_info",
    "dmm_viewer_id",
    "dmm_onetime_token",
    "steam_id",
    "steam_session_ticket",
];

const MODE_DISABLE: u8 = 0;
const MODE_PAUSE: u8 = 1;
const MODE_ENABLE: u8 = 2;

static TRACE_STATE: Mutex<TraceState> = Mutex::new(TraceState {
    events: VecDeque::new(),
    pending: Vec::new(),
});
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

static TRACE_MODE: AtomicU8 = AtomicU8::new(MODE_ENABLE);
static ORIG_POST: AtomicUsize = AtomicUsize::new(0);

static DICT_CLASS: AtomicUsize = AtomicUsize::new(0);

static REPLAY_ACTIVE: AtomicBool = AtomicBool::new(false);
static SUSPENDED: AtomicBool = AtomicBool::new(false);
static ORIG_IS_DONE: AtomicUsize = AtomicUsize::new(0);

static ADDR_GET_BYTES: AtomicUsize = AtomicUsize::new(0);
static ADDR_GET_RESPONSE_HEADERS: AtomicUsize = AtomicUsize::new(0);
static ADDR_GET_ERROR: AtomicUsize = AtomicUsize::new(0);
static ORIG_COMPRESS_REQUEST: AtomicUsize = AtomicUsize::new(0);

type PostFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);
type IsDoneFn = unsafe extern "C" fn(*mut c_void) -> bool;

type GetterFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;
type UnaryFn = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;

type BinaryFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) -> *mut c_void;

#[cfg(all(test, feature = "debug-api"))]
mod trace_control_tests {
    use super::*;

    fn push(id: u64, direction: &'static str) {
        let mut state = TRACE_STATE.lock().unwrap();
        push_event(
            &mut state,
            TraceRecord {
                id,
                direction,
                endpoint: "test".to_string(),
                crypto_input: Some("ab".repeat(8)),
                ..Default::default()
            },
        );
    }

    #[test]
    fn clears_by_scope_and_deletes_by_id() {
        trace_clear("all").unwrap();
        push(1, "request");
        push(1, "response");
        push(2, "crypto");
        push(3, "crypto");
        assert_eq!(trace_stats().events, 4);
        assert!(trace_stats().approx_bytes > 0);

        assert_eq!(trace_delete(&[1]).unwrap(), 2);
        assert_eq!(trace_clear("crypto").unwrap(), 2);
        assert_eq!(trace_stats().events, 0);
        assert!(trace_clear("bogus").is_err());
    }
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct TraceRecord {
    id: u64,
    direction: &'static str,
    timestamp: u64,
    method: &'static str,
    endpoint: String,
    status: &'static str,
    elapsed_ms: Option<u64>,
    body_bytes: Option<usize>,
    body_preview_hex: Option<String>,
    headers_present: Option<bool>,
    body_schema: Option<&'static [&'static str]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_headers: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_headers: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_body_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_body_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_error: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    crypto_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    crypto_input: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    crypto_output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    depth: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread: Option<String>,
}

struct PendingRequest {
    object: usize,
    id: u64,
    endpoint: String,
    started_at: u64,
}

struct ResponseData {
    headers: Option<String>,
    body_bytes: Option<usize>,
    body_hex: Option<String>,
    error: Option<String>,
}

struct TraceState {
    events: VecDeque<TraceRecord>,
    pending: Vec<PendingRequest>,
}

#[derive(Clone, Copy, Default, Serialize)]
#[cfg(feature = "debug-api")]
pub(crate) struct TraceStats {
    events: usize,
    approx_bytes: usize,
    pending: usize,
    max_events: usize,

    mode: &'static str,
}

#[derive(Clone, Copy)]
enum Kind {
    Bytes,
    Text,
}

struct CryptoCall {
    seq: u64,
    started: u64,
    depth: u32,
}

impl CryptoCall {
    fn enter() -> Self {
        let depth = CALL_DEPTH.with(|cell| {
            let value = cell.get();
            cell.set(value + 1);
            value
        });
        Self {
            seq: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            started: now_millis(),
            depth,
        }
    }

    fn finish(
        self,
        function: &'static str,
        kind: &'static str,
        input: Option<String>,
        output: Option<String>,
    ) {
        CALL_DEPTH.with(|cell| cell.set(cell.get().saturating_sub(1)));
        let ended = now_millis();
        match TRACE_STATE.lock() {
            Ok(mut state) => push_event(
                &mut state,
                TraceRecord {
                    id: self.seq,
                    direction: "crypto",
                    timestamp: self.started,
                    method: "CALL",
                    endpoint: function.to_string(),
                    status: "ok",
                    elapsed_ms: Some(ended.saturating_sub(self.started)),
                    crypto_kind: Some(kind),
                    crypto_input: input,
                    crypto_output: output,
                    depth: Some(self.depth),
                    thread: Some(format!("{:?}", std::thread::current().id())),
                    ..Default::default()
                },
            ),
            Err(_) => debug_log("[trace] state lock poisoned; crypto event skipped"),
        }
    }
}

fn mode_to_u8(mode: TraceMode) -> u8 {
    match mode {
        TraceMode::Disable => MODE_DISABLE,
        TraceMode::Pause => MODE_PAUSE,
        TraceMode::Enable => MODE_ENABLE,
    }
}

pub(crate) fn trace_mode() -> TraceMode {
    match TRACE_MODE.load(Ordering::Acquire) {
        MODE_DISABLE => TraceMode::Disable,
        MODE_PAUSE => TraceMode::Pause,
        _ => TraceMode::Enable,
    }
}

pub(crate) fn trace_init_mode(mode: TraceMode) {
    TRACE_MODE.store(mode_to_u8(mode), Ordering::Release);
}

#[cfg(feature = "debug-api")]
pub(crate) fn trace_set_mode(requested: TraceMode) -> Result<TraceMode, String> {
    if requested == TraceMode::Disable {
        return Err("only \"disable\" can be set in config.json (transport_trace)".to_string());
    }
    let wanted = mode_to_u8(requested);
    TRACE_MODE
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            (current != MODE_DISABLE).then_some(wanted)
        })
        .map_err(|_| {
            "trace is disabled in config.json; change transport_trace and restart the game"
                .to_string()
        })?;
    Ok(requested)
}

pub(crate) fn trace_suspend(on: bool) {
    SUSPENDED.store(on, Ordering::Release);
}

pub(crate) fn trace_suspended() -> bool {
    SUSPENDED.load(Ordering::Acquire)
}

fn recording() -> bool {
    TRACE_MODE.load(Ordering::Acquire) == MODE_ENABLE && !trace_suspended()
}

pub(crate) fn dictionary_class() -> usize {
    DICT_CLASS.load(Ordering::Acquire)
}

pub(crate) fn set_replay_active(active: bool) {
    REPLAY_ACTIVE.store(active, Ordering::Release);
}

fn push_event(state: &mut TraceState, event: TraceRecord) {
    if state.events.len() == MAX_EVENTS {
        state.events.pop_front();
    }
    state.events.push_back(event);
}

#[cfg(feature = "debug-api")]
pub(crate) fn trace_snapshot() -> Vec<TraceRecord> {
    match TRACE_STATE.lock() {
        Ok(state) => state.events.iter().cloned().collect(),
        Err(_) => {
            debug_log("[trace] state lock poisoned; returning no events");
            Vec::new()
        }
    }
}

#[cfg(feature = "debug-api")]
pub(crate) fn trace_requests_between(from_ms: u64, to_ms: u64) -> Option<Vec<String>> {
    if !matches!(trace_mode(), TraceMode::Enable) {
        return None;
    }
    let state = TRACE_STATE.lock().ok()?;
    Some(
        state
            .events
            .iter()
            .filter(|e| e.direction == "request" && e.timestamp >= from_ms && e.timestamp < to_ms)
            .map(|e| e.endpoint.clone())
            .collect(),
    )
}

#[cfg(feature = "debug-api")]
fn record_bytes(record: &TraceRecord) -> usize {
    let text = |value: &Option<String>| value.as_ref().map_or(0, String::capacity);
    std::mem::size_of::<TraceRecord>()
        + record.endpoint.capacity()
        + text(&record.body_preview_hex)
        + text(&record.request_headers)
        + text(&record.response_headers)
        + text(&record.response_body_hex)
        + text(&record.response_error)
        + text(&record.crypto_input)
        + text(&record.crypto_output)
        + text(&record.thread)
}

#[cfg(feature = "debug-api")]
fn stats_of(state: &TraceState) -> TraceStats {
    TraceStats {
        events: state.events.len(),
        approx_bytes: state.events.iter().map(record_bytes).sum(),
        pending: state.pending.len(),
        max_events: MAX_EVENTS,
        mode: trace_mode().as_str(),
    }
}

#[cfg(feature = "debug-api")]
pub(crate) fn trace_stats() -> TraceStats {
    TRACE_STATE
        .lock()
        .map(|state| stats_of(&state))
        .unwrap_or(TraceStats {
            mode: trace_mode().as_str(),
            ..TraceStats::default()
        })
}

#[cfg(feature = "debug-api")]
pub(crate) fn trace_clear(scope: &str) -> Result<usize, String> {
    let direction = match scope {
        "all" => None,
        "request" | "response" | "crypto" => Some(scope),
        _ => return Err(format!("invalid scope: {scope}")),
    };
    let mut state = TRACE_STATE
        .lock()
        .map_err(|_| "trace lock poisoned".to_string())?;
    let before = state.events.len();
    match direction {
        None => state.events.clear(),
        Some(direction) => state.events.retain(|event| event.direction != direction),
    }
    state.events.shrink_to_fit();
    Ok(before - state.events.len())
}

#[cfg(feature = "debug-api")]
pub(crate) fn trace_delete(ids: &[u64]) -> Result<usize, String> {
    let mut state = TRACE_STATE
        .lock()
        .map_err(|_| "trace lock poisoned".to_string())?;
    let before = state.events.len();
    state.events.retain(|event| !ids.contains(&event.id));
    state.events.shrink_to_fit();
    Ok(before - state.events.len())
}

fn is_pending(object: usize) -> bool {
    TRACE_STATE
        .lock()
        .map(|state| state.pending.iter().any(|pending| pending.object == object))
        .unwrap_or(false)
}

fn record_request(
    object: usize,
    endpoint: String,
    schema_key: &str,
    body_bytes: Option<usize>,
    body_preview_hex: Option<String>,
    headers_present: bool,
    request_headers: Option<String>,
) {
    if !recording() {
        return;
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let started_at = now_millis();
    let body_schema = request_body_schema(schema_key);
    match TRACE_STATE.lock() {
        Ok(mut state) => {
            state.pending.retain(|pending| pending.object != object);
            if state.pending.len() == MAX_PENDING {
                state.pending.remove(0);
            }
            state.pending.push(PendingRequest {
                object,
                id,
                endpoint: endpoint.clone(),
                started_at,
            });
            push_event(
                &mut state,
                TraceRecord {
                    id,
                    direction: "request",
                    timestamp: started_at,
                    method: "POST",
                    endpoint,
                    status: if REPLAY_ACTIVE.load(Ordering::Acquire) {
                        "sent (replay)"
                    } else {
                        "sent"
                    },
                    elapsed_ms: None,
                    body_bytes,
                    body_preview_hex,
                    headers_present: Some(headers_present),
                    body_schema,
                    request_headers,
                    response_headers: None,
                    response_body_bytes: None,
                    response_body_hex: None,
                    response_error: None,
                    ..Default::default()
                },
            );
        }
        Err(_) => debug_log("[trace] state lock poisoned; request event skipped"),
    }
}

fn record_response(object: usize, data: ResponseData) {
    let completed_at = now_millis();
    match TRACE_STATE.lock() {
        Ok(mut state) => {
            let Some(index) = state
                .pending
                .iter()
                .position(|pending| pending.object == object)
            else {
                return;
            };
            let pending = state.pending.remove(index);
            push_event(
                &mut state,
                TraceRecord {
                    id: pending.id,
                    direction: "response",
                    timestamp: completed_at,
                    method: "POST",
                    endpoint: pending.endpoint,
                    status: "transport completed",
                    elapsed_ms: Some(completed_at.saturating_sub(pending.started_at)),
                    body_bytes: None,
                    body_preview_hex: None,
                    headers_present: None,
                    body_schema: None,
                    request_headers: None,
                    response_headers: data.headers,
                    response_body_bytes: data.body_bytes,
                    response_body_hex: data.body_hex,
                    response_error: data.error,
                    ..Default::default()
                },
            );
        }
        Err(_) => debug_log("[trace] state lock poisoned; response event skipped"),
    }
}

fn request_body_schema(endpoint: &str) -> Option<&'static [&'static str]> {
    (endpoint == START_SESSION_ENDPOINT).then_some(START_SESSION_BODY_SCHEMA)
}

fn sanitize_endpoint(url: &str) -> String {
    let path_start = url.find("://").map(|index| {
        let authority_start = index + 3;
        url[authority_start..]
            .find('/')
            .map(|path| authority_start + path)
            .unwrap_or(url.len())
    });
    let path = match path_start {
        Some(index) => &url[index..],
        None => url,
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let normalized = path
        .split('/')
        .map(|segment| {
            if !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit()) {
                ":id"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    if normalized.is_empty() {
        "/".to_string()
    } else {
        normalized
    }
}

pub(crate) unsafe fn read_managed_string(string: *mut c_void) -> Option<String> {
    if string.is_null() {
        None
    } else {
        Some(read_il2cpp_string(string))
    }
}

pub(crate) unsafe fn read_string_dictionary(dict: *mut c_void) -> Option<String> {
    if dict.is_null() {
        return None;
    }
    let base = dict as *const u8;
    let entries = *(base.add(0x18) as *const *const u8);
    let count = *(base.add(0x20) as *const i32);
    if entries.is_null() || count < 0 {
        return None;
    }
    let capacity = *(entries.add(0x18) as *const usize);
    if capacity > (1 << 20) || count as usize > capacity {
        debug_log("[trace] Dictionary layout check failed; headers skipped");
        return None;
    }

    let mut out = String::new();
    for index in 0..count as usize {
        let entry = entries.add(0x20 + index * 0x18);
        let hash = *(entry as *const i32);
        let next = *(entry.add(4) as *const i32);
        if hash < 0 || next < -1 {
            continue;
        }
        let key = *(entry.add(8) as *const *mut c_void);
        let value = *(entry.add(0x10) as *const *mut c_void);
        let Some(key) = read_managed_string(key) else {
            continue;
        };
        let value = read_managed_string(value).unwrap_or_default();
        out.push_str(&key);
        out.push_str(": ");
        out.push_str(&value);
        out.push('\n');
    }
    Some(out)
}

unsafe extern "C" fn post_hook(
    this: *mut c_void,
    url: *mut c_void,
    post_data: *mut c_void,
    headers: *mut c_void,
) {
    let headers_present = !headers.is_null();

    if headers_present && DICT_CLASS.load(Ordering::Relaxed) == 0 {
        let class = *(headers as *const usize);
        if class > 0x10000 {
            DICT_CLASS.store(class, Ordering::Release);
        }
    }
    let original = ORIG_POST.load(Ordering::Acquire);
    if original == 0 {
        debug_log("[trace] original WWWRequest.Post pointer unavailable");
        return;
    }
    let original: PostFn = std::mem::transmute(original);

    let remembered_headers = read_string_dictionary(headers);
    crate::telemetry::agnes_request_note_post(
        &read_il2cpp_string(url),
        remembered_headers.as_deref(),
        REPLAY_ACTIVE.load(Ordering::Acquire),
    );
    if !recording() {
        original(this, url, post_data, headers);
        return;
    }

    let endpoint = read_il2cpp_string(url);

    let schema_key = sanitize_endpoint(&endpoint);
    let body_bytes = if post_data.is_null() {
        None
    } else {
        Some(*((post_data as *const u8).add(0x18) as *const usize))
    };
    let body_hex = byte_array_hex(post_data);
    let request_headers = remembered_headers;
    original(this, url, post_data, headers);

    if !this.is_null() {
        record_request(
            this as usize,
            endpoint,
            &schema_key,
            body_bytes,
            body_hex,
            headers_present,
            request_headers,
        );
    }
}

unsafe fn byte_array_hex(array: *mut c_void) -> Option<String> {
    if array.is_null() {
        return None;
    }

    let length = *((array as *const u8).add(0x18) as *const usize);
    let bytes = std::slice::from_raw_parts((array as *const u8).add(0x20), length);
    Some(hex_encode(bytes))
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        hex.push(DIGITS[(byte >> 4) as usize] as char);
        hex.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    hex
}

unsafe fn call_getter(slot: &AtomicUsize, this: *mut c_void) -> *mut c_void {
    let address = slot.load(Ordering::Acquire);
    if address == 0 {
        return std::ptr::null_mut();
    }
    let function: GetterFn = std::mem::transmute(address);
    function(this, std::ptr::null())
}

unsafe fn read_response(this: *mut c_void) -> ResponseData {
    let bytes = call_getter(&ADDR_GET_BYTES, this);
    let body_bytes = if bytes.is_null() {
        None
    } else {
        Some(*((bytes as *const u8).add(0x18) as *const usize))
    };
    let headers = read_string_dictionary(call_getter(&ADDR_GET_RESPONSE_HEADERS, this));
    let error = read_managed_string(call_getter(&ADDR_GET_ERROR, this))
        .filter(|message| !message.is_empty());
    ResponseData {
        headers,
        body_bytes,
        body_hex: byte_array_hex(bytes),
        error,
    }
}

unsafe extern "C" fn is_done_hook(this: *mut c_void) -> bool {
    let original = ORIG_IS_DONE.load(Ordering::Acquire);
    if original == 0 {
        debug_log("[trace] original WWWRequest.get_isDone pointer unavailable");
        return false;
    }
    let original: IsDoneFn = std::mem::transmute(original);
    let is_done = original(this);

    if is_done && !this.is_null() && is_pending(this as usize) {
        let data = read_response(this);
        record_response(this as usize, data);
    }
    is_done
}

thread_local! {
    static CALL_DEPTH: Cell<u32> = const { Cell::new(0) };
}

unsafe fn describe(kind: Kind, object: *mut c_void) -> Option<String> {
    if object.is_null() {
        return None;
    }
    match kind {
        Kind::Bytes => byte_array_hex(object),
        Kind::Text => read_managed_string(object),
    }
}

unsafe extern "C" fn compress_request_hook(arg: *mut c_void, method: *const c_void) -> *mut c_void {
    let original = ORIG_COMPRESS_REQUEST.load(Ordering::Acquire);
    if original == 0 {
        debug_log("[trace] original HttpHelper.CompressRequest pointer unavailable");
        return std::ptr::null_mut();
    }
    let original: UnaryFn = std::mem::transmute(original);
    if !arg.is_null() {
        let length = *((arg as *const u8).add(0x18) as *const usize);
        if length <= 1 << 20 {
            let plain = std::slice::from_raw_parts((arg as *const u8).add(0x20), length);
            crate::telemetry::agnes_request_note_plaintext(plain);
        }
    }
    if !recording() {
        return original(arg, method);
    }
    let call = CryptoCall::enter();
    let input = describe(Kind::Bytes, arg);
    let result = original(arg, method);
    let output = describe(Kind::Bytes, result);
    call.finish("HttpHelper.CompressRequest", "bytes->bytes", input, output);
    result
}
crypto_hook1!(
    decompress_response_hook,
    ORIG_DECOMPRESS_RESPONSE,
    "HttpHelper.DecompressResponse",
    "bytes->bytes",
    Kind::Bytes,
    Kind::Bytes
);

crypto_hook1!(
    gallop_encode_hook,
    ORIG_GALLOP_ENCODE,
    "Cryptographer.Encode",
    "text->text",
    Kind::Text,
    Kind::Text
);
crypto_hook1!(
    gallop_decode_hook,
    ORIG_GALLOP_DECODE,
    "Cryptographer.Decode",
    "text->text",
    Kind::Text,
    Kind::Text
);

crypto_hook1!(
    crypt_aes_encrypt_hook,
    ORIG_CRYPT_AES_ENCRYPT,
    "CryptAES.Encrypt",
    "text->text",
    Kind::Text,
    Kind::Text
);

crypto_hook2!(
    aes256_encrypt_hook,
    ORIG_AES256_ENCRYPT,
    "AES256Crypt.Encrypt",
    "text->text",
    Kind::Text,
    Kind::Text
);
crypto_hook2!(
    aes256_decrypt_hook,
    ORIG_AES256_DECRYPT,
    "AES256Crypt.Decrypt",
    "text->text",
    Kind::Text,
    Kind::Text
);

unsafe fn resolve_getter(api: &Api, name: &str, slot: &AtomicUsize) {
    if slot.load(Ordering::Acquire) != 0 {
        return;
    }
    match find_method_addr(
        api,
        "Cute.Http.Assembly.dll",
        "Cute.Http",
        "WWWRequest",
        name,
        0,
    ) {
        Some(address) => slot.store(address as usize, Ordering::Release),
        None => debug_log(&format!("[trace] WWWRequest.{name} not found")),
    }
}

pub(crate) unsafe fn install(api: &Api) {
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    if interceptor.is_null() {
        debug_log("[trace] Hachimi interceptor unavailable");
        return;
    }

    resolve_getter(api, "get_bytes", &ADDR_GET_BYTES);
    resolve_getter(api, "get_responseHeaders", &ADDR_GET_RESPONSE_HEADERS);
    resolve_getter(api, "get_error", &ADDR_GET_ERROR);

    if ORIG_POST.load(Ordering::Acquire) == 0 {
        if let Some(address) = find_method_addr(
            api,
            "Cute.Http.Assembly.dll",
            "Cute.Http",
            "WWWRequest",
            "Post",
            3,
        ) {
            let original = (api.interceptor_hook)(
                interceptor,
                address as *mut c_void,
                post_hook as *mut c_void,
            );
            if original.is_null() {
                debug_log("[trace] WWWRequest.Post hook failed");
            } else {
                ORIG_POST.store(original as usize, Ordering::Release);
                debug_log("[trace] WWWRequest.Post metadata hook installed");
            }
        }
    }

    if ORIG_IS_DONE.load(Ordering::Acquire) == 0 {
        if let Some(address) = find_method_addr(
            api,
            "Cute.Http.Assembly.dll",
            "Cute.Http",
            "WWWRequest",
            "get_isDone",
            0,
        ) {
            let original = (api.interceptor_hook)(
                interceptor,
                address as *mut c_void,
                is_done_hook as *mut c_void,
            );
            if original.is_null() {
                debug_log("[trace] WWWRequest.get_isDone hook failed");
            } else {
                ORIG_IS_DONE.store(original as usize, Ordering::Release);
                debug_log("[trace] WWWRequest.get_isDone metadata hook installed");
            }
        }
    }

    install_hook!(
        api,
        interceptor,
        "umamusume.dll",
        "Gallop",
        "HttpHelper",
        "CompressRequest",
        1,
        compress_request_hook,
        ORIG_COMPRESS_REQUEST
    );
    install_hook!(
        api,
        interceptor,
        "umamusume.dll",
        "Gallop",
        "HttpHelper",
        "DecompressResponse",
        1,
        decompress_response_hook,
        ORIG_DECOMPRESS_RESPONSE
    );
    install_hook!(
        api,
        interceptor,
        "umamusume.dll",
        "Gallop",
        "Cryptographer",
        "Encode",
        1,
        gallop_encode_hook,
        ORIG_GALLOP_ENCODE
    );
    install_hook!(
        api,
        interceptor,
        "umamusume.dll",
        "Gallop",
        "Cryptographer",
        "Decode",
        1,
        gallop_decode_hook,
        ORIG_GALLOP_DECODE
    );
    install_hook!(
        api,
        interceptor,
        "umamusume.dll",
        "Gallop",
        "CryptAES",
        "Encrypt",
        1,
        crypt_aes_encrypt_hook,
        ORIG_CRYPT_AES_ENCRYPT
    );
    install_hook!(
        api,
        interceptor,
        "umamusume.dll",
        "Gallop",
        "AES256Crypt",
        "Encrypt",
        2,
        aes256_encrypt_hook,
        ORIG_AES256_ENCRYPT
    );
    install_hook!(
        api,
        interceptor,
        "umamusume.dll",
        "Gallop",
        "AES256Crypt",
        "Decrypt",
        2,
        aes256_decrypt_hook,
        ORIG_AES256_DECRYPT
    );
}
