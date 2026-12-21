//! Replays a request through the game's own `Cute.Http.WWWRequest`.

use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::il2cpp_lookup::{find_class, lookup, require};
use super::replay::{
    hex_encode, hex_to_bytes, is_header_name, is_header_value, is_transport_header, ReplayRequest,
    ReplayResult, SessionInfo, SkippedHeader,
};
use super::uma_api_test::{
    dictionary_class, read_managed_string, read_string_dictionary, set_replay_active,
};
use crate::telemetry::{debug_log, Api, API};

const QUEUE_LEN: usize = 4;
const MAIN_THREAD_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const MAX_PLAINTEXT_BYTES: usize = 4 * 1024 * 1024;

const ARRAY_LENGTH_OFFSET: usize = 0x18;
const ARRAY_DATA_OFFSET: usize = 0x20;
const BOXED_VALUE_OFFSET: usize = 0x10;

const WWW_REQUEST_FIELD_OFFSET: usize = 0x10;

static QUEUE: OnceLock<mpsc::SyncSender<Job>> = OnceLock::new();
static MAIN_JOBS: Mutex<VecDeque<MainJob>> = Mutex::new(VecDeque::new());

pub(crate) type Responder = Box<dyn FnOnce(Result<ReplayResult, ReplayError>) + Send>;
type FnGetMainThread = unsafe extern "C" fn() -> *mut c_void;
type FnScheduleOnThread = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());

type MainJob = Box<dyn FnOnce() + Send>;
type FnGetMethod = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *const c_void;
type FnCreateArray = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;
type FnRuntimeInvoke = unsafe extern "C" fn(
    *const c_void,
    *mut c_void,
    *mut *mut c_void,
    *mut *mut c_void,
) -> *mut c_void;
type FnGcNew = unsafe extern "C" fn(*mut c_void, i32) -> u32;
type FnGcTarget = unsafe extern "C" fn(u32) -> *mut c_void;
type FnGcFree = unsafe extern "C" fn(u32);
type FnClassName = unsafe extern "C" fn(*mut c_void) -> *const c_char;

#[derive(Debug)]
pub(crate) struct ReplayError {
    pub status: u16,
    pub message: String,
}

impl ReplayError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

#[derive(Debug)]
struct Prepared {
    url: String,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
    skipped: Vec<SkippedHeader>,

    plaintext: Option<Vec<u8>>,
    sync_session: bool,
}

struct Job {
    prepared: Prepared,
    responder: Responder,
}

#[derive(Clone, Copy)]
struct Il2cpp {
    invoke: FnRuntimeInvoke,
    get_method: FnGetMethod,
    create_array: FnCreateArray,
    gc_new: FnGcNew,
    gc_target: FnGcTarget,
    gc_free: FnGcFree,
    class_name: Option<FnClassName>,
    class_namespace: Option<FnClassName>,
}

impl Il2cpp {
    unsafe fn load(api: &Api) -> Result<Self, String> {
        let optional = |name: &str| {
            let pointer = lookup(api, name);
            (!pointer.is_null()).then(|| std::mem::transmute::<*mut c_void, FnClassName>(pointer))
        };
        Ok(Self {
            invoke: std::mem::transmute(require(api, "il2cpp_runtime_invoke")?),
            get_method: std::mem::transmute(require(api, "il2cpp_get_method")?),
            create_array: std::mem::transmute(require(api, "il2cpp_create_array")?),
            gc_new: std::mem::transmute(require(api, "il2cpp_gchandle_new")?),
            gc_target: std::mem::transmute(require(api, "il2cpp_gchandle_get_target")?),
            gc_free: std::mem::transmute(require(api, "il2cpp_gchandle_free")?),
            class_name: optional("il2cpp_class_get_name"),
            class_namespace: optional("il2cpp_class_get_namespace"),
        })
    }

    unsafe fn method(
        &self,
        class: *mut c_void,
        name: &str,
        argc: i32,
    ) -> Result<*const c_void, ReplayError> {
        let name_c = CString::new(name).map_err(|_| internal("invalid method name"))?;
        let method = (self.get_method)(class, name_c.as_ptr(), argc);
        if method.is_null() {
            Err(internal(format!(
                "method {name}/{argc} not found"
            )))
        } else {
            Ok(method)
        }
    }

    unsafe fn call(
        &self,
        method: *const c_void,
        this: *mut c_void,
        params: &mut [*mut c_void],
    ) -> Result<*mut c_void, ReplayError> {
        let mut exception: *mut c_void = std::ptr::null_mut();
        let result = (self.invoke)(method, this, params.as_mut_ptr(), &mut exception);
        if exception.is_null() {
            Ok(result)
        } else {
            Err(internal(format!(
                "the game threw exception {}",
                self.exception_name(exception)
            )))
        }
    }

    unsafe fn exception_name(&self, exception: *mut c_void) -> String {
        let (Some(name_fn), Some(namespace_fn)) = (self.class_name, self.class_namespace) else {
            return "unknown kind".to_string();
        };
        let class = class_of(exception);
        if class.is_null() {
            return "unknown kind".to_string();
        }
        let read = |pointer: *const c_char| {
            if pointer.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(pointer)
                    .to_string_lossy()
                    .into_owned()
            }
        };
        let name = read(name_fn(class));
        let namespace = read(namespace_fn(class));
        if namespace.is_empty() {
            name
        } else {
            format!("{namespace}.{name}")
        }
    }
}

struct StartInput {
    url: String,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
    plaintext: Option<Vec<u8>>,
}

struct Started {
    handle: u32,

    headers: Vec<(String, String)>,

    sid_before: Option<String>,
}

struct RawResponse {
    status: i64,
    bytes: Vec<u8>,
    headers: Option<String>,
    error: Option<String>,
}

struct SessionPlan {
    sid_before: String,
    sync: bool,
}

struct MpReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> MpReader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(count)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|slice| slice[0])
    }

    fn uint(&mut self, width: usize) -> Option<usize> {
        let mut value = 0usize;
        for &byte in self.take(width)? {
            value = (value << 8) | byte as usize;
        }
        Some(value)
    }

    fn map_len(&mut self) -> Option<usize> {
        match self.byte()? {
            marker @ 0x80..=0x8f => Some((marker & 0x0f) as usize),
            0xde => self.uint(2),
            0xdf => self.uint(4),
            _ => None,
        }
    }

    fn str_value(&mut self) -> Option<&'a [u8]> {
        let length = match self.byte()? {
            marker @ 0xa0..=0xbf => (marker & 0x1f) as usize,
            0xd9 => self.uint(1)?,
            0xda => self.uint(2)?,
            0xdb => self.uint(4)?,
            _ => return None,
        };
        self.take(length)
    }

    fn skip(&mut self, depth: u32) -> Option<()> {
        if depth > 32 {
            return None;
        }
        match self.byte()? {
            0x00..=0x7f | 0xe0..=0xff | 0xc0 | 0xc2 | 0xc3 => Some(()),
            marker @ 0x80..=0x8f => self.skip_items(((marker & 0x0f) as usize) * 2, depth),
            marker @ 0x90..=0x9f => self.skip_items((marker & 0x0f) as usize, depth),
            marker @ 0xa0..=0xbf => self.take((marker & 0x1f) as usize).map(|_| ()),
            0xc4 | 0xd9 => {
                let length = self.uint(1)?;
                self.take(length).map(|_| ())
            }
            0xc5 | 0xda => {
                let length = self.uint(2)?;
                self.take(length).map(|_| ())
            }
            0xc6 | 0xdb => {
                let length = self.uint(4)?;
                self.take(length).map(|_| ())
            }
            0xc7 => {
                let length = self.uint(1)?;
                self.take(length + 1).map(|_| ())
            }
            0xc8 => {
                let length = self.uint(2)?;
                self.take(length + 1).map(|_| ())
            }
            0xc9 => {
                let length = self.uint(4)?;
                self.take(length + 1).map(|_| ())
            }
            0xca | 0xce | 0xd2 => self.take(4).map(|_| ()),
            0xcb | 0xcf | 0xd3 => self.take(8).map(|_| ()),
            0xcc | 0xd0 => self.take(1).map(|_| ()),
            0xcd | 0xd1 => self.take(2).map(|_| ()),
            0xd4 => self.take(2).map(|_| ()),
            0xd5 => self.take(3).map(|_| ()),
            0xd6 => self.take(5).map(|_| ()),
            0xd7 => self.take(9).map(|_| ()),
            0xd8 => self.take(17).map(|_| ()),
            0xdc => {
                let count = self.uint(2)?;
                self.skip_items(count, depth)
            }
            0xdd => {
                let count = self.uint(4)?;
                self.skip_items(count, depth)
            }
            0xde => {
                let count = self.uint(2)?;
                self.skip_items(count * 2, depth)
            }
            0xdf => {
                let count = self.uint(4)?;
                self.skip_items(count.checked_mul(2)?, depth)
            }
            _ => None,
        }
    }

    fn skip_items(&mut self, count: usize, depth: u32) -> Option<()> {
        for _ in 0..count {
            self.skip(depth + 1)?;
        }
        Some(())
    }
}

fn internal(message: impl Into<String>) -> ReplayError {
    ReplayError::new(500, message)
}

pub(crate) fn submit(request: ReplayRequest, responder: Responder) {
    let prepared = match prepare(&request) {
        Ok(prepared) => prepared,
        Err(error) => return responder(Err(error)),
    };
    let sender = QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel::<Job>(QUEUE_LEN);
        if let Err(error) = thread::Builder::new()
            .name("agnes-native-replay".to_owned())
            .spawn(move || worker(receiver))
        {
            debug_log(&format!("[native-replay] could not create the worker: {error}"));
        }
        sender
    });
    match sender.try_send(Job {
        prepared,
        responder,
    }) {
        Ok(()) => {}
        Err(TrySendError::Full(job)) => (job.responder)(Err(ReplayError::new(
            503,
            "too many replays pending, try again later",
        ))),
        Err(TrySendError::Disconnected(job)) => {
            (job.responder)(Err(internal("replay worker stopped")))
        }
    }
}

fn worker(receiver: mpsc::Receiver<Job>) {
    for job in receiver {
        let Job {
            prepared,
            responder,
        } = job;
        let result = catch_unwind(AssertUnwindSafe(|| execute(prepared)))
            .unwrap_or_else(|_| Err(internal("panic khi replay")));
        responder(result);
    }
}

/// Validates the input and filters headers. Does not touch the game.
fn prepare(request: &ReplayRequest) -> Result<Prepared, ReplayError> {
    let url = request.url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains('\0') {
        return Err(ReplayError::new(
            400,
            "url must start with http:// or https://",
        ));
    }
    if !request.method.trim().eq_ignore_ascii_case("POST") {
        return Err(ReplayError::new(
            400,
            "the game's engine can only send POST (WWWRequest only has Post)",
        ));
    }
    let body = match request.body_hex.as_deref() {
        Some(hex) if !hex.trim().is_empty() => {
            hex_to_bytes(hex).map_err(|error| ReplayError::new(400, error))?
        }
        _ => Vec::new(),
    };
    let plaintext = match request.plaintext_hex.as_deref() {
        Some(hex) if !hex.trim().is_empty() => {
            let bytes = hex_to_bytes(hex)
                .map_err(|error| ReplayError::new(400, format!("plaintext_hex: {error}")))?;
            if bytes.len() > MAX_PLAINTEXT_BYTES {
                return Err(ReplayError::new(400, "plaintext_hex too large"));
            }
            Some(bytes)
        }
        _ => None,
    };

    let mut headers: Vec<(String, String)> = Vec::new();
    let mut skipped = Vec::new();
    for (name, value) in &request.headers {
        let reason = if !is_header_name(name) {
            Some("invalid header name")
        } else if !is_header_value(value) {
            Some("value contains CR/LF/NUL or is longer than 8192 characters")
        } else if is_transport_header(name) {
            Some("set by Unity (Host, Content-Length, Connection, Transfer-Encoding)")
        } else if headers.iter().any(|(key, _)| key == name) {
            Some("duplicate header name")
        } else {
            None
        };
        match reason {
            Some(reason) => skipped.push(SkippedHeader {
                name: name.clone(),
                value: value.clone(),
                reason,
            }),
            None => headers.push((name.clone(), value.clone())),
        }
    }
    Ok(Prepared {
        url,
        body,
        headers,
        skipped,
        plaintext,
        sync_session: request.sync_session,
    })
}

unsafe extern "C" fn drain_main_jobs() {
    loop {
        let job = MAIN_JOBS
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_front());
        let Some(job) = job else {
            break;
        };

        let _ = catch_unwind(AssertUnwindSafe(job));
    }
}

fn run_on_main<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ReplayError> {
    let api = unsafe { API }.ok_or_else(|| internal("Hachimi API not initialized"))?;
    let (get_main_thread, schedule) = unsafe {
        let get_main_thread: FnGetMainThread =
            std::mem::transmute(require(&api, "il2cpp_get_main_thread").map_err(internal)?);
        let schedule: FnScheduleOnThread =
            std::mem::transmute(require(&api, "il2cpp_schedule_on_thread").map_err(internal)?);
        (get_main_thread, schedule)
    };
    let main_thread = unsafe { get_main_thread() };
    if main_thread.is_null() {
        return Err(internal("the game's main thread is not ready"));
    }

    let (sender, receiver) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = cancelled.clone();
    MAIN_JOBS
        .lock()
        .map_err(|_| internal("main thread queue poisoned"))?
        .push_back(Box::new(move || {
            if flag.load(Ordering::Acquire) {
                return;
            }
            let _ = sender.send(job());
        }));
    unsafe { schedule(main_thread, drain_main_jobs) };

    match receiver.recv_timeout(MAIN_THREAD_TIMEOUT) {
        Ok(value) => Ok(value),
        Err(RecvTimeoutError::Timeout) => {
            cancelled.store(true, Ordering::Release);
            Err(ReplayError::new(
                504,
                "the game's main thread did not run the job within 5 seconds (game quitting or frozen?)",
            ))
        }
        Err(RecvTimeoutError::Disconnected) => Err(internal("main thread job panicked")),
    }
}

unsafe fn class_of(object: *mut c_void) -> *mut c_void {
    *(object as *const *mut c_void)
}

unsafe fn new_string(api: &Api, value: &str) -> Result<*mut c_void, ReplayError> {
    let text = CString::new(value).map_err(|_| internal("string contains a NUL byte"))?;
    let string = (api.il2cpp_string_new)(text.as_ptr());
    if string.is_null() {
        Err(internal("il2cpp_string_new returned NULL"))
    } else {
        Ok(string)
    }
}

unsafe fn new_object(
    api: &Api,
    class: *mut c_void,
    what: &str,
) -> Result<*mut c_void, ReplayError> {
    let object = (api.il2cpp_object_new)(class);
    if object.is_null() {
        return Err(internal(format!("could not create {what}")));
    }
    (api.il2cpp_runtime_object_init)(object);
    Ok(object)
}

unsafe fn load() -> Result<(Api, Il2cpp), ReplayError> {
    let api = API.ok_or_else(|| internal("Hachimi API not initialized"))?;
    let il2cpp = Il2cpp::load(&api).map_err(internal)?;
    Ok((api, il2cpp))
}

unsafe fn make_byte_array(
    il2cpp: &Il2cpp,
    byte_class: *mut c_void,
    bytes: &[u8],
) -> Result<*mut c_void, ReplayError> {
    let array = (il2cpp.create_array)(byte_class, bytes.len());
    if array.is_null() {
        return Err(internal("could not create byte[]"));
    }
    if !bytes.is_empty() {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            (array as *mut u8).add(ARRAY_DATA_OFFSET),
            bytes.len(),
        );
    }
    Ok(array)
}

unsafe fn read_byte_array(array: *mut c_void) -> Result<Vec<u8>, ReplayError> {
    if array.is_null() {
        return Ok(Vec::new());
    }
    let length = *((array as *const u8).add(ARRAY_LENGTH_OFFSET) as *const usize);
    if length > MAX_RESPONSE_BYTES {
        return Err(internal(format!("array too large: {length} bytes")));
    }
    Ok(std::slice::from_raw_parts((array as *const u8).add(ARRAY_DATA_OFFSET), length).to_vec())
}

unsafe fn current_sid(api: &Api, il2cpp: &Il2cpp) -> Result<Option<String>, ReplayError> {
    let certification = find_class(
        api,
        &["umamusume.dll", "umamusume"],
        "Gallop",
        "Certification",
    )
    .map_err(internal)? as *mut c_void;
    let getter = il2cpp.method(certification, "get_SessionId", 0)?;
    let value = il2cpp.call(getter, std::ptr::null_mut(), &mut [])?;
    Ok(read_managed_string(value).filter(|sid| !sid.is_empty()))
}

fn with_sid(headers: &[(String, String)], sid: &str) -> Vec<(String, String)> {
    let mut replaced = false;
    let mut out = Vec::with_capacity(headers.len() + 1);
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("sid") {
            replaced = true;
            out.push((name.clone(), sid.to_string()));
        } else {
            out.push((name.clone(), value.clone()));
        }
    }
    if !replaced {
        out.insert(0, ("SID".to_string(), sid.to_string()));
    }
    out
}

unsafe fn start_request(input: StartInput) -> Result<Started, ReplayError> {
    let StartInput {
        url,
        body,
        headers,
        plaintext,
    } = input;
    let (api, il2cpp) = load()?;
    let dictionary_class = dictionary_class() as *mut c_void;
    if dictionary_class.is_null() {
        return Err(ReplayError::new(
            409,
            "no real request has gone through WWWRequest.Post yet to get the Dictionary<string,string> class; open a screen that calls the server, then try again",
        ));
    }
    let www_class = find_class(
        &api,
        &["Cute.Http.Assembly.dll", "Cute.Http.Assembly"],
        "Cute.Http",
        "WWWRequest",
    )
    .map_err(internal)? as *mut c_void;
    let byte_class = find_class(&api, &["mscorlib.dll", "mscorlib"], "System", "Byte")
        .map_err(internal)? as *mut c_void;

    let (array, sid_before, headers) = match plaintext {
        Some(plain) => {
            let sid = current_sid(&api, &il2cpp)?.ok_or_else(|| {
                ReplayError::new(409, "the game has no SID for the current session (not logged in?)")
            })?;
            let helper = find_class(
                &api,
                &["umamusume.dll", "umamusume"],
                "Gallop",
                "HttpHelper",
            )
            .map_err(internal)? as *mut c_void;
            let compress = il2cpp.method(helper, "CompressRequest", 1)?;
            let mut params = [make_byte_array(&il2cpp, byte_class, &plain)?];
            let compressed = super::agnes_request::as_plugin_call(|| {
                il2cpp.call(compress, std::ptr::null_mut(), &mut params)
            })?;
            if compressed.is_null() {
                return Err(internal("CompressRequest returned null"));
            }
            let headers = with_sid(&headers, &sid);
            (compressed, Some(sid), headers)
        }
        None => (make_byte_array(&il2cpp, byte_class, &body)?, None, headers),
    };

    let dictionary = new_object(&api, dictionary_class, "Dictionary header")?;
    let add = il2cpp.method(dictionary_class, "Add", 2)?;
    for (name, value) in &headers {
        let mut params = [new_string(&api, name)?, new_string(&api, value)?];
        il2cpp.call(add, dictionary, &mut params)?;
    }

    let url_object = new_string(&api, &url)?;
    let www = new_object(&api, www_class, "WWWRequest")?;
    let post = il2cpp.method(www_class, "Post", 3)?;
    let mut params = [url_object, array, dictionary];
    set_replay_active(true);
    let result = il2cpp.call(post, www, &mut params);
    set_replay_active(false);
    result?;
    Ok(Started {
        handle: (il2cpp.gc_new)(www, 0),
        headers,
        sid_before,
    })
}

unsafe fn poll(handle: u32) -> Result<bool, ReplayError> {
    let (_, il2cpp) = load()?;
    let www = (il2cpp.gc_target)(handle);
    if www.is_null() {
        return Err(internal("the WWWRequest object was collected"));
    }
    let method = il2cpp.method(class_of(www), "get_isDone", 0)?;
    let boxed = il2cpp.call(method, www, &mut [])?;
    Ok(!boxed.is_null() && *(boxed as *const u8).add(BOXED_VALUE_OFFSET) != 0)
}

unsafe fn dispose_and_free(il2cpp: &Il2cpp, handle: u32) {
    let www = (il2cpp.gc_target)(handle);
    if !www.is_null() {
        if let Ok(dispose) = il2cpp.method(class_of(www), "Dispose", 0) {
            let _ = il2cpp.call(dispose, www, &mut []);
        }
        (il2cpp.gc_free)(handle);
    }
}

unsafe fn read_all(il2cpp: &Il2cpp, www: *mut c_void) -> Result<RawResponse, ReplayError> {
    let class = class_of(www);
    let getter = |name: &str| -> Result<*mut c_void, ReplayError> {
        let method = il2cpp.method(class, name, 0)?;
        il2cpp.call(method, www, &mut [])
    };

    let bytes_object = getter("get_bytes")?;
    let bytes = if bytes_object.is_null() {
        Vec::new()
    } else {
        let length = *((bytes_object as *const u8).add(ARRAY_LENGTH_OFFSET) as *const usize);
        if length > MAX_RESPONSE_BYTES {
            return Err(internal(format!("response too large: {length} bytes")));
        }
        std::slice::from_raw_parts((bytes_object as *const u8).add(ARRAY_DATA_OFFSET), length)
            .to_vec()
    };
    let headers = read_string_dictionary(getter("get_responseHeaders")?);
    let error = read_managed_string(getter("get_error")?).filter(|message| !message.is_empty());

    let mut status = 0i64;
    let inner = *((www as *const u8).add(WWW_REQUEST_FIELD_OFFSET) as *const *mut c_void);
    if !inner.is_null() {
        if let Ok(method) = il2cpp.method(class_of(inner), "get_responseCode", 0) {
            if let Ok(boxed) = il2cpp.call(method, inner, &mut []) {
                if !boxed.is_null() {
                    status = ((boxed as *const u8).add(BOXED_VALUE_OFFSET) as *const i64)
                        .read_unaligned();
                }
            }
        }
    }
    Ok(RawResponse {
        status,
        bytes,
        headers,
        error,
    })
}

unsafe fn finish(
    handle: u32,
    plan: Option<SessionPlan>,
) -> Result<(RawResponse, Option<SessionInfo>), ReplayError> {
    let (_, il2cpp) = load()?;
    let www = (il2cpp.gc_target)(handle);
    if www.is_null() {
        return Err(internal("the WWWRequest object was collected"));
    }
    let result = read_all(&il2cpp, www);
    dispose_and_free(&il2cpp, handle);
    let raw = result?;
    let info = plan.map(|plan| {
        let mut info = SessionInfo {
            recompressed: true,
            sid_header_refreshed: true,
            ..SessionInfo::default()
        };
        if raw.bytes.is_empty() || raw.error.is_some() {
            info.notes
                .push("empty response or network error, session not updated".to_string());
        } else if let Err(error) = process_session(&plan, &raw.bytes, &mut info) {
            info.notes
                .push(format!("error while handling the session: {}", error.message));
        }
        info
    });
    Ok((raw, info))
}

unsafe fn process_session(
    plan: &SessionPlan,
    response: &[u8],
    info: &mut SessionInfo,
) -> Result<(), ReplayError> {
    let (api, il2cpp) = load()?;
    let byte_class = find_class(&api, &["mscorlib.dll", "mscorlib"], "System", "Byte")
        .map_err(internal)? as *mut c_void;
    let helper = find_class(
        &api,
        &["umamusume.dll", "umamusume"],
        "Gallop",
        "HttpHelper",
    )
    .map_err(internal)? as *mut c_void;
    let decompress = il2cpp.method(helper, "DecompressResponse", 1)?;
    let mut params = [make_byte_array(&il2cpp, byte_class, response)?];
    let plain = read_byte_array(il2cpp.call(decompress, std::ptr::null_mut(), &mut params)?)?;
    info.response_plain_hex = Some(hex_encode(&plain));

    let Some(new_sid) = find_data_headers_sid(&plain) else {
        info.notes
            .push("response has no data_headers.sid, not synced".to_string());
        return Ok(());
    };
    info.new_sid_found = true;
    if !plan.sync {
        info.notes
            .push("new SID not synced to the game (as requested)".to_string());
        return Ok(());
    }

    if current_sid(&api, &il2cpp)?.as_deref() != Some(plan.sid_before.as_str()) {
        info.notes.push(
            "sync skipped: the game's SID changed during the replay (the game got another response)"
                .to_string(),
        );
        return Ok(());
    }
    let certification = find_class(
        &api,
        &["umamusume.dll", "umamusume"],
        "Gallop",
        "Certification",
    )
    .map_err(internal)? as *mut c_void;
    let setter = il2cpp.method(certification, "set_SessionId", 1)?;
    let mut params = [new_string(&api, &new_sid)?];
    il2cpp.call(setter, std::ptr::null_mut(), &mut params)?;
    info.synced = true;
    Ok(())
}

#[cfg(feature = "debug-api")]
pub(super) fn is_single_msgpack_value(buf: &[u8]) -> bool {
    let mut reader = MpReader { buf, pos: 0 };
    reader.skip(0).is_some() && reader.pos == buf.len()
}

fn find_data_headers_sid(buf: &[u8]) -> Option<String> {
    let mut reader = MpReader { buf, pos: 0 };
    let top = reader.map_len()?;
    for _ in 0..top {
        let key = reader.str_value()?;
        if key != b"data_headers" {
            reader.skip(0)?;
            continue;
        }
        let entries = reader.map_len()?;
        for _ in 0..entries {
            let key = reader.str_value()?;
            if key == b"sid" {
                return String::from_utf8(reader.str_value()?.to_vec()).ok();
            }
            reader.skip(0)?;
        }
        return None;
    }
    None
}

unsafe fn cleanup(handle: u32) {
    if let Ok((_, il2cpp)) = load() {
        dispose_and_free(&il2cpp, handle);
    }
}

fn execute(prepared: Prepared) -> Result<ReplayResult, ReplayError> {
    let started = Instant::now();
    let Prepared {
        url,
        body,
        headers,
        skipped,
        plaintext,
        sync_session,
    } = prepared;

    let Started {
        handle,
        headers,
        sid_before,
    } = {
        let input = StartInput {
            url: url.clone(),
            body,
            headers,
            plaintext,
        };
        run_on_main(move || unsafe { start_request(input) })??
    };

    loop {
        thread::sleep(POLL_INTERVAL);
        match run_on_main(move || unsafe { poll(handle) }).and_then(|inner| inner) {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => {
                let _ = run_on_main(move || unsafe { cleanup(handle) });
                return Err(error);
            }
        }
        if started.elapsed() > TOTAL_TIMEOUT {
            let _ = run_on_main(move || unsafe { cleanup(handle) });
            return Err(ReplayError::new(
                504,
                format!(
                    "no server answer within {} seconds",
                    TOTAL_TIMEOUT.as_secs()
                ),
            ));
        }
    }

    let plan = sid_before.map(|sid_before| SessionPlan {
        sid_before,
        sync: sync_session,
    });
    let (raw, session) = run_on_main(move || unsafe { finish(handle, plan) })??;

    let response_headers = raw
        .headers
        .as_deref()
        .map(parse_header_lines)
        .unwrap_or_default();
    let content_encoding = response_headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-encoding"))
        .map(|(_, value)| value.clone());
    let status = u16::try_from(raw.status).unwrap_or(0);
    Ok(ReplayResult {
        status,
        status_text: reason_phrase(status).to_string(),
        final_url: url,
        headers: response_headers,
        body_hex: hex_encode(&raw.bytes),
        body_bytes: raw.bytes.len(),
        wire_body_bytes: raw.bytes.len(),

        decoded: content_encoding.is_some(),
        content_encoding,
        elapsed_ms: started.elapsed().as_millis() as u64,
        emulate_unity: false,
        sent_headers: headers,
        skipped_headers: skipped,
        engine: "game",
        error: raw.error,
        session,
    })
}

fn parse_header_lines(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn reason_phrase(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

#[cfg(test)]
mod tests;
