//! `agnes_request`: sends game server requests through the game's own engine.

use std::cell::Cell;
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::replay::{hex_encode, hex_to_bytes, ReplayRequest};
use super::*;

const API_ROOT: &str = "/umamusume/";
const WAIT: Duration = Duration::from_secs(40);
const MAX_ENDPOINT: usize = 128;

const MAX_RESPONSE_JSON: usize = 900 * 1024;

pub(super) const BODY_VARS: &[&str] = &[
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

const PRIVATE_VARS: &[&str] = &[
    "device_id",
    "device_name",
    "graphics_device_name",
    "ip_address",
    "dmm_onetime_token",
    "steam_id",
    "steam_session_ticket",
];

static CAPTURED: Mutex<Option<Captured>> = Mutex::new(None);

#[derive(Default, Clone)]
struct Captured {
    fields: Vec<(String, Vec<u8>)>,
    fields_at: u64,
    base_url: Option<String>,

    headers: Vec<(String, String)>,
    headers_at: u64,
}

pub(crate) struct RequestError {
    pub bad: bool,
    pub message: String,
}

pub(super) struct Sent {
    pub status: u16,
    pub elapsed_ms: u64,
    pub synced: bool,
    pub notes: Vec<String>,
    pub response: Value,
    pub raw: Vec<u8>,
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(count)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }

    fn be(&mut self, width: usize) -> Option<u64> {
        Some(
            self.take(width)?
                .iter()
                .fold(0u64, |acc, &b| (acc << 8) | b as u64),
        )
    }

    fn map_len(&mut self) -> Option<usize> {
        match self.byte()? {
            m @ 0x80..=0x8f => Some((m & 0x0f) as usize),
            0xde => self.be(2).map(|v| v as usize),
            0xdf => self.be(4).map(|v| v as usize),
            _ => None,
        }
    }

    fn str_value(&mut self) -> Option<&'a [u8]> {
        let length = match self.byte()? {
            m @ 0xa0..=0xbf => (m & 0x1f) as usize,
            0xd9 => self.be(1)? as usize,
            0xda => self.be(2)? as usize,
            0xdb => self.be(4)? as usize,
            _ => return None,
        };
        self.take(length)
    }

    fn skip(&mut self, depth: u32) -> Option<()> {
        self.value(depth).map(|_| ())
    }

    fn value(&mut self, depth: u32) -> Option<Value> {
        if depth > 64 {
            return None;
        }
        let marker = self.byte()?;
        Some(match marker {
            0x00..=0x7f => json!(marker),
            0xe0..=0xff => json!(marker as i8),
            0xc0 => Value::Null,
            0xc2 => json!(false),
            0xc3 => json!(true),
            0x80..=0x8f => return self.map((marker & 0x0f) as usize, depth),
            0x90..=0x9f => return self.array((marker & 0x0f) as usize, depth),
            0xa0..=0xbf => return self.text((marker & 0x1f) as usize),
            0xd9..=0xdb => {
                let n = self.be(1 << (marker - 0xd9))? as usize;
                return self.text(n);
            }
            0xc4..=0xc6 => {
                let n = self.be(1 << (marker - 0xc4))? as usize;
                json!(hex_encode(self.take(n)?))
            }
            0xc7..=0xc9 => {
                let n = self.be(1 << (marker - 0xc7))? as usize;
                self.take(n.checked_add(1)?)?;
                Value::Null
            }
            0xd4..=0xd8 => {
                self.take((1usize << (marker - 0xd4)) + 1)?;
                Value::Null
            }
            0xca => json!(f32::from_bits(self.be(4)? as u32) as f64),
            0xcb => json!(f64::from_bits(self.be(8)?)),
            0xcc..=0xcf => json!(self.be(1 << (marker - 0xcc))?),
            0xd0 => json!(self.be(1)? as u8 as i8),
            0xd1 => json!(self.be(2)? as u16 as i16),
            0xd2 => json!(self.be(4)? as u32 as i32),
            0xd3 => json!(self.be(8)? as i64),
            0xdc | 0xdd => {
                let n = self.be(if marker == 0xdc { 2 } else { 4 })? as usize;
                return self.array(n, depth);
            }
            0xde | 0xdf => {
                let n = self.be(if marker == 0xde { 2 } else { 4 })? as usize;
                return self.map(n, depth);
            }
            _ => return None,
        })
    }

    fn text(&mut self, n: usize) -> Option<Value> {
        Some(json!(String::from_utf8_lossy(self.take(n)?)))
    }

    fn array(&mut self, n: usize, depth: u32) -> Option<Value> {
        let mut items = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            items.push(self.value(depth + 1)?);
        }
        Some(Value::Array(items))
    }

    fn map(&mut self, n: usize, depth: u32) -> Option<Value> {
        let mut object = Map::new();
        for _ in 0..n {
            let key = match self.value(depth + 1)? {
                Value::String(s) => s,
                other => other.to_string(),
            };
            let value = self.value(depth + 1)?;
            object.insert(key, value);
        }
        Some(Value::Object(object))
    }
}

pub(super) enum Seg<'p> {
    Key(&'p str),
    Index(usize),
}

thread_local! {
    static PLUGIN_CALL: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn as_plugin_call<R>(f: impl FnOnce() -> R) -> R {
    let previous = PLUGIN_CALL.with(|c| c.replace(true));
    let result = f();
    PLUGIN_CALL.with(|c| c.set(previous));
    result
}

fn plugin_call() -> bool {
    PLUGIN_CALL.with(Cell::get)
}

fn with_captured<R>(f: impl FnOnce(&mut Captured) -> R) -> Option<R> {
    let mut guard = CAPTURED.lock().ok()?;
    Some(f(guard.get_or_insert_with(Captured::default)))
}

pub(crate) fn note_plaintext(plain: &[u8]) {
    if plugin_call() {
        return;
    }
    let Some(fields) = common_fields(plain) else {
        return;
    };
    let now = now_millis();
    with_captured(|c| {
        c.fields = fields;
        c.fields_at = now;
    });
}

pub(crate) fn note_post(url: &str, headers: Option<&str>, replay: bool) {
    if replay || plugin_call() {
        return;
    }
    let Some(base) = base_url(url) else {
        return;
    };
    let headers: Vec<(String, String)> = headers
        .unwrap_or("")
        .lines()
        .filter_map(|line| line.split_once(": "))
        .filter(|(name, _)| !name.eq_ignore_ascii_case("sid"))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    if headers.is_empty() {
        return;
    }
    let now = now_millis();
    with_captured(|c| {
        c.base_url = Some(base);
        c.headers = headers;
        c.headers_at = now;
    });
}

fn base_url(url: &str) -> Option<String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return None;
    }
    let index = url.find(API_ROOT)?;
    Some(url[..index + API_ROOT.len()].to_owned())
}

fn common_fields(plain: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let mut reader = Reader { buf: plain, pos: 0 };
    let count = reader.map_len()?;
    let mut found = Vec::with_capacity(BODY_VARS.len());
    for _ in 0..count {
        let key = reader.str_value()?;
        let start = reader.pos;
        reader.skip(0)?;
        let Ok(key) = std::str::from_utf8(key) else {
            continue;
        };
        if BODY_VARS.contains(&key) && !found.iter().any(|(k, _)| k == key) {
            found.push((key.to_owned(), plain[start..reader.pos].to_vec()));
        }
    }
    (found.len() == BODY_VARS.len()).then_some(found)
}

pub(crate) fn vars_json() -> Value {
    let c = with_captured(|c| c.clone()).unwrap_or_default();
    let missing: Vec<&str> = BODY_VARS
        .iter()
        .filter(|f| !c.fields.iter().any(|(k, _)| k == *f))
        .copied()
        .collect();
    let mut vars: Vec<String> = c.fields.iter().map(|(k, _)| k.clone()).collect();
    vars.extend(c.headers.iter().map(|(k, _)| format!("header:{k}")));
    json!({
        "ready": missing.is_empty() && c.base_url.is_some() && !c.headers.is_empty(),
        "vars": vars,
        "missing": missing,
        "base_url_known": c.base_url.is_some(),
        "body_captured_at_ms": (c.fields_at > 0).then_some(c.fields_at),
        "headers_captured_at_ms": (c.headers_at > 0).then_some(c.headers_at),
    })
}

fn bad(message: impl Into<String>) -> RequestError {
    RequestError {
        bad: true,
        message: message.into(),
    }
}

fn failed(message: impl Into<String>) -> RequestError {
    RequestError {
        bad: false,
        message: message.into(),
    }
}

pub(crate) fn run(payload: &Value) -> Result<Value, RequestError> {
    let endpoint = payload
        .get("endpoint")
        .and_then(Value::as_str)
        .map(|e| e.trim_matches('/'))
        .ok_or_else(|| bad("endpoint is required (path under the game API root)"))?;
    if !valid_endpoint(endpoint) {
        return Err(bad(
            "endpoint must look like `idle_single_mode/pre_start` (a-z, 0-9, _ and /)",
        ));
    }
    let body = payload
        .get("body")
        .filter(|b| b.is_object())
        .ok_or_else(|| bad("body must be an object"))?;
    let sync_session = payload
        .get("sync_session")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let sent = send(endpoint, body, &[], payload.get("headers"), sync_session)?;
    let out = json!({
        "endpoint": endpoint,
        "http_status": sent.status,
        "elapsed_ms": sent.elapsed_ms,
        "sid_synced": sent.synced,
        "notes": sent.notes,
        "response": sent.response,
    });
    let size = out.to_string().len();
    if size > MAX_RESPONSE_JSON {
        return Err(failed(format!(
            "{endpoint}: response too large for the link ({size} bytes)"
        )));
    }
    Ok(out)
}

pub(super) fn send(
    endpoint: &str,
    body: &Value,
    raws: &[(&str, &[u8])],
    headers: Option<&Value>,
    sync_session: bool,
) -> Result<Sent, RequestError> {
    if !valid_endpoint(endpoint) {
        return Err(bad(
            "endpoint must look like `idle_single_mode/pre_start` (a-z, 0-9, _ and /)",
        ));
    }
    let captured = with_captured(|c| c.clone()).ok_or_else(|| failed("state unavailable"))?;
    let base = captured.base_url.clone().ok_or_else(|| {
        failed("no game request seen yet: open any screen that talks to the server, then retry")
    })?;
    let mut plain = Vec::with_capacity(1024);
    encode(&mut plain, body, &captured, raws, 0)?;
    let headers = match headers {
        None | Some(Value::Null) => captured.headers.clone(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(name, value)| {
                let value = value
                    .as_str()
                    .ok_or_else(|| bad(format!("header {name} must be a string")))?;
                Ok((name.clone(), fill_text(value, &captured)?))
            })
            .collect::<Result<_, RequestError>>()?,
        Some(_) => return Err(bad("headers must be an object of strings")),
    };
    if headers.is_empty() {
        return Err(failed(
            "no game headers captured yet: open any screen that talks to the server, then retry",
        ));
    }

    let request = ReplayRequest {
        url: format!("{base}{endpoint}"),
        method: "POST".to_owned(),
        headers,
        body_hex: None,
        emulate_unity: false,
        plaintext_hex: Some(hex_encode(&plain)),
        sync_session,
    };
    let (sender, receiver) = mpsc::channel();
    super::native_replay::submit(
        request,
        Box::new(move |result| {
            let _ = sender.send(result);
        }),
    );
    let result = receiver
        .recv_timeout(WAIT)
        .map_err(|_| failed(format!("{endpoint}: no result within {} s", WAIT.as_secs())))?
        .map_err(|e| failed(format!("{endpoint}: {} ({})", e.message, e.status)))?;
    if let Some(error) = &result.error {
        return Err(failed(format!("{endpoint}: network error: {error}")));
    }
    let session = result.session.as_ref();
    let raw = session
        .and_then(|s| s.response_plain_hex.as_deref())
        .and_then(|hex| hex_to_bytes(hex).ok())
        .unwrap_or_default();
    let mut response = decode_msgpack(&raw).unwrap_or(Value::Null);
    clean_response(&mut response, &captured);
    let code = response.get("response_code").and_then(Value::as_i64);
    let synced = session.is_some_and(|s| s.synced);
    debug_log(&format!(
        "[agnes-request] {endpoint}: HTTP {}, response_code {code:?}, sid synced {synced}",
        result.status
    ));
    Ok(Sent {
        status: result.status,
        elapsed_ms: result.elapsed_ms,
        synced,
        notes: session.map(|s| s.notes.clone()).unwrap_or_default(),
        response,
        raw,
    })
}

fn valid_endpoint(endpoint: &str) -> bool {
    !endpoint.is_empty()
        && endpoint.len() <= MAX_ENDPOINT
        && endpoint.split('/').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

fn var_name(text: &str) -> Option<&str> {
    let name = text.strip_prefix('<')?.strip_suffix('>')?;
    let ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'));
    ok.then_some(name)
}

fn known_var(name: &str) -> bool {
    BODY_VARS.contains(&name) || name.starts_with("header:")
}

fn body_var<'a>(name: &str, captured: &'a Captured) -> Result<&'a [u8], RequestError> {
    if !BODY_VARS.contains(&name) {
        return Err(bad(format!("<{name}> is not a body variable")));
    }
    captured
        .fields
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_slice())
        .ok_or_else(|| {
            failed(format!(
                "<{name}> not captured yet: open any screen that talks to the server, then retry"
            ))
        })
}

fn var_text(name: &str, captured: &Captured) -> Result<String, RequestError> {
    if let Some(header) = name.strip_prefix("header:") {
        return captured
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(header))
            .map(|(_, v)| v.clone())
            .ok_or_else(|| failed(format!("<{name}> not captured yet")));
    }
    let raw = body_var(name, captured)?;
    Ok(match decode_msgpack(raw) {
        Some(Value::String(s)) => s,
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    })
}

fn fill_text(text: &str, captured: &Captured) -> Result<String, RequestError> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        match tail
            .find('>')
            .and_then(|end| var_name(&tail[..=end]).map(|n| (n, end)))
        {
            Some((name, end)) if known_var(name) => {
                out.push_str(&var_text(name, captured)?);
                rest = &tail[end + 1..];
            }
            Some((name, _)) => return Err(bad(format!("unknown variable <{name}>"))),
            None => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// JSON to MessagePack; strings equal to `<name>` of a body variable are replaced by the captured
/// bytes.
fn encode(
    out: &mut Vec<u8>,
    value: &Value,
    captured: &Captured,
    raws: &[(&str, &[u8])],
    depth: u32,
) -> Result<(), RequestError> {
    if depth > 32 {
        return Err(bad("body is nested too deeply"));
    }
    match value {
        Value::Null => out.push(0xc0),
        Value::Bool(b) => out.push(if *b { 0xc3 } else { 0xc2 }),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                write_uint(out, u);
            } else if let Some(i) = n.as_i64() {
                write_int(out, i);
            } else {
                out.push(0xcb);
                out.extend_from_slice(&n.as_f64().unwrap_or(0.0).to_be_bytes());
            }
        }
        Value::String(s) => match var_name(s) {
            Some(name) if BODY_VARS.contains(&name) => {
                out.extend_from_slice(body_var(name, captured)?)
            }
            Some(name) if name.starts_with("header:") => {
                let text = var_text(name, captured)?;
                write_str(out, &text);
            }
            Some(name) if name.starts_with("raw:") => {
                let bytes = raws
                    .iter()
                    .find(|(k, _)| *k == &name[4..])
                    .map(|(_, v)| *v)
                    .ok_or_else(|| bad(format!("unknown variable <{name}>")))?;
                out.extend_from_slice(bytes);
            }
            Some(name) => return Err(bad(format!("unknown variable <{name}>"))),
            None => write_str(out, s),
        },
        Value::Array(items) => {
            write_len(out, items.len(), [0x90, 0xdc, 0xdd], 16);
            for item in items {
                encode(out, item, captured, raws, depth + 1)?;
            }
        }
        Value::Object(map) => {
            write_len(out, map.len(), [0x80, 0xde, 0xdf], 16);
            for (key, item) in map {
                write_str(out, key);
                encode(out, item, captured, raws, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn clean_response(response: &mut Value, captured: &Captured) {
    if let Some(headers) = response
        .get_mut("data_headers")
        .and_then(Value::as_object_mut)
    {
        headers.remove("sid");
    }
    let secrets: Vec<(String, String)> = captured
        .fields
        .iter()
        .filter(|(k, _)| PRIVATE_VARS.contains(&k.as_str()))
        .filter_map(|(k, raw)| match decode_msgpack(raw)? {
            Value::String(s) if s.len() >= 4 => Some((s, format!("<{k}>"))),
            _ => None,
        })
        .collect();
    if !secrets.is_empty() {
        redact(response, &secrets, 0);
    }
}

fn redact(value: &mut Value, secrets: &[(String, String)], depth: u32) {
    if depth > 64 {
        return;
    }
    match value {
        Value::String(s) => {
            for (secret, label) in secrets {
                if s.contains(secret.as_str()) {
                    *s = s.replace(secret.as_str(), label);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| redact(v, secrets, depth + 1)),
        Value::Object(map) => map.values_mut().for_each(|v| redact(v, secrets, depth + 1)),
        _ => {}
    }
}

fn decode_msgpack(buf: &[u8]) -> Option<Value> {
    let mut reader = Reader { buf, pos: 0 };
    let value = reader.value(0)?;
    (reader.pos == buf.len()).then_some(value)
}

pub(super) fn msgpack_slice<'a>(buf: &'a [u8], path: &[Seg]) -> Option<&'a [u8]> {
    let mut reader = Reader { buf, pos: 0 };
    for seg in path {
        match seg {
            Seg::Key(want) => {
                let n = reader.map_len()?;
                let mut found = false;
                for _ in 0..n {
                    let key = reader.value(1)?;
                    if key.as_str() == Some(*want) {
                        found = true;
                        break;
                    }
                    reader.skip(1)?;
                }
                if !found {
                    return None;
                }
            }
            Seg::Index(i) => {
                let n = match reader.byte()? {
                    m @ 0x90..=0x9f => (m & 0x0f) as usize,
                    0xdc => reader.be(2)? as usize,
                    0xdd => reader.be(4)? as usize,
                    _ => return None,
                };
                if *i >= n {
                    return None;
                }
                for _ in 0..*i {
                    reader.skip(1)?;
                }
            }
        }
    }
    let start = reader.pos;
    reader.skip(1)?;
    buf.get(start..reader.pos)
}

fn write_len(out: &mut Vec<u8>, n: usize, markers: [u8; 3], fix_max: usize) {
    if n < fix_max {
        out.push(markers[0] | n as u8);
    } else if n <= u16::MAX as usize {
        out.push(markers[1]);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(markers[2]);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    }
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    let n = s.len();
    if n < 32 {
        out.push(0xa0 | n as u8);
    } else if n <= u8::MAX as usize {
        out.extend_from_slice(&[0xd9, n as u8]);
    } else if n <= u16::MAX as usize {
        out.push(0xda);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(0xdb);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    }
    out.extend_from_slice(s.as_bytes());
}

fn write_uint(out: &mut Vec<u8>, v: u64) {
    if v <= 0x7f {
        out.push(v as u8);
    } else if v <= u8::MAX as u64 {
        out.extend_from_slice(&[0xcc, v as u8]);
    } else if v <= u16::MAX as u64 {
        out.push(0xcd);
        out.extend_from_slice(&(v as u16).to_be_bytes());
    } else if v <= u32::MAX as u64 {
        out.push(0xce);
        out.extend_from_slice(&(v as u32).to_be_bytes());
    } else {
        out.push(0xcf);
        out.extend_from_slice(&v.to_be_bytes());
    }
}

fn write_int(out: &mut Vec<u8>, v: i64) {
    if v >= 0 {
        write_uint(out, v as u64);
    } else if v >= -32 {
        out.push(v as i8 as u8);
    } else if v >= i8::MIN as i64 {
        out.extend_from_slice(&[0xd0, v as i8 as u8]);
    } else if v >= i16::MIN as i64 {
        out.push(0xd1);
        out.extend_from_slice(&(v as i16).to_be_bytes());
    } else if v >= i32::MIN as i64 {
        out.push(0xd2);
        out.extend_from_slice(&(v as i32).to_be_bytes());
    } else {
        out.push(0xd3);
        out.extend_from_slice(&v.to_be_bytes());
    }
}

#[cfg(test)]
mod tests;
