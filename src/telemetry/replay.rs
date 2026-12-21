//! Request replay helpers.

#[cfg(feature = "debug-api")]
use std::io::Read;
#[cfg(feature = "debug-api")]
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[cfg(feature = "debug-api")]
macro_rules! unity_version {
    () => {
        "2022.3.62f2"
    };
}

#[cfg(feature = "debug-api")]
const TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(feature = "debug-api")]
const UNITY_USER_AGENT: &str = concat!(
    "UnityPlayer/",
    unity_version!(),
    " (UnityWebRequest/1.0, libcurl/8.10.1-DEV)"
);

#[cfg(feature = "debug-api")]
const UNITY_LEADING_HEADERS: &[(&str, &str)] = &[
    ("User-Agent", UNITY_USER_AGENT),
    ("Accept", "*/*"),
    ("Accept-Encoding", "deflate, gzip"),
];

#[cfg(feature = "debug-api")]
const UNITY_TRAILING_HEADERS: &[(&str, &str)] = &[("X-Unity-Version", unity_version!())];

#[derive(Debug, Deserialize)]
pub(crate) struct ReplayRequest {
    pub url: String,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body_hex: Option<String>,

    #[serde(default = "default_true")]
    #[cfg_attr(not(feature = "debug-api"), allow(dead_code))]
    pub emulate_unity: bool,

    #[serde(default)]
    pub plaintext_hex: Option<String>,

    #[serde(default = "default_true")]
    pub sync_session: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct SkippedHeader {
    pub name: String,
    pub value: String,
    pub reason: &'static str,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct SessionInfo {
    pub recompressed: bool,

    pub sid_header_refreshed: bool,

    pub new_sid_found: bool,

    pub synced: bool,
    pub notes: Vec<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_plain_hex: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ReplayResult {
    pub status: u16,
    pub status_text: String,
    pub final_url: String,

    pub headers: Vec<(String, String)>,

    pub body_hex: String,
    pub body_bytes: usize,

    pub wire_body_bytes: usize,
    pub content_encoding: Option<String>,
    pub decoded: bool,
    pub elapsed_ms: u64,
    pub emulate_unity: bool,

    pub sent_headers: Vec<(String, String)>,
    pub skipped_headers: Vec<SkippedHeader>,

    pub engine: &'static str,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionInfo>,
}

fn default_method() -> String {
    "POST".to_string()
}

fn default_true() -> bool {
    true
}

#[cfg(feature = "debug-api")]
fn plan_headers(request: &ReplayRequest) -> (Vec<(String, String)>, Vec<SkippedHeader>) {
    let mut skipped = Vec::new();
    let mut game = Vec::new();
    for (name, value) in &request.headers {
        let reason = if !is_header_name(name) {
            Some("invalid header name")
        } else if !is_header_value(value) {
            Some("value contains CR/LF/NUL or is longer than 8192 characters")
        } else if is_transport_header(name) {
            Some("set by ureq (Host, Content-Length, Connection, Transfer-Encoding)")
        } else {
            None
        };
        match reason {
            Some(reason) => skipped.push(SkippedHeader {
                name: name.clone(),
                value: value.clone(),
                reason,
            }),
            None => game.push((name.clone(), value.clone())),
        }
    }
    if !request.emulate_unity {
        return (game, skipped);
    }
    let game_has = |name: &str| game.iter().any(|(key, _)| key.eq_ignore_ascii_case(name));
    let native = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter()
            .filter(|(name, _)| !game_has(name))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    };
    let mut planned = native(UNITY_LEADING_HEADERS);
    planned.extend(game.iter().cloned());
    planned.extend(native(UNITY_TRAILING_HEADERS));
    (planned, skipped)
}

#[cfg(feature = "debug-api")]
fn host_header(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let default_port = match scheme {
        "http" => ":80",
        "https" => ":443",
        _ => "",
    };
    if !default_port.is_empty() && authority.ends_with(default_port) {
        authority[..authority.len() - default_port.len()].to_string()
    } else {
        authority.to_string()
    }
}

#[cfg(feature = "debug-api")]
fn decode_body(raw: Vec<u8>, encoding: Option<&str>) -> Result<(Vec<u8>, bool), String> {
    let Some(encoding) = encoding.map(|value| value.trim().to_ascii_lowercase()) else {
        return Ok((raw, false));
    };
    let mut out = Vec::new();
    match encoding.as_str() {
        "" | "identity" => return Ok((raw, false)),
        "gzip" | "x-gzip" => {
            flate2::read::MultiGzDecoder::new(raw.as_slice())
                .read_to_end(&mut out)
                .map_err(|error| format!("gzip decompression failed: {error}"))?;
        }
        "deflate" => {
            if flate2::read::ZlibDecoder::new(raw.as_slice())
                .read_to_end(&mut out)
                .is_err()
            {
                out.clear();
                flate2::read::DeflateDecoder::new(raw.as_slice())
                    .read_to_end(&mut out)
                    .map_err(|error| format!("deflate decompression failed: {error}"))?;
            }
        }

        _ => return Ok((raw, false)),
    }
    Ok((out, true))
}

/// Re-sends a request from the game process (not the browser) to avoid CORS.
#[cfg(feature = "debug-api")]
pub(crate) fn replay_fetch(request: &ReplayRequest) -> Result<ReplayResult, String> {
    let url = request.url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("url must start with http:// or https://".to_string());
    }
    let method = request.method.trim().to_ascii_uppercase();
    if method.is_empty() || !method.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err("invalid method".to_string());
    }
    let body = match request.body_hex.as_deref() {
        Some(hex) if !hex.trim().is_empty() => hex_to_bytes(hex)?,
        _ => Vec::new(),
    };

    let tls = ureq::native_tls::TlsConnector::new()
        .map_err(|error| format!("TLS setup failed: {error}"))?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(tls))
        .timeout(TIMEOUT)
        .build();
    let started = Instant::now();
    let (planned, skipped_headers) = plan_headers(request);
    let mut builder = agent.request(&method, url);
    for (name, value) in &planned {
        builder = builder.set(name, value);
    }

    let sends_body = !(body.is_empty() && matches!(method.as_str(), "GET" | "HEAD"));

    let has = |name: &str| {
        planned
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case(name))
    };
    let mut sent_headers = vec![("Host".to_string(), host_header(url))];
    if !has("user-agent") {
        sent_headers.push(("User-Agent".to_string(), "<ureq default>".to_string()));
    }
    if !has("accept") {
        sent_headers.push(("Accept".to_string(), "*/*".to_string()));
    }
    sent_headers.extend(planned.iter().cloned());
    if sends_body {
        sent_headers.push(("Content-Length".to_string(), body.len().to_string()));
    }

    let outcome = if sends_body {
        builder.send_bytes(&body)
    } else {
        builder.call()
    };

    let (status, response) = match outcome {
        Ok(response) => (response.status(), response),
        Err(ureq::Error::Status(code, response)) => (code, response),
        Err(error) => return Err(format!("fetch failed: {error}")),
    };

    let status_text = response.status_text().to_string();
    let final_url = response.get_url().to_string();
    let mut headers = Vec::new();
    for name in response.headers_names() {
        for value in response.all(&name) {
            headers.push((name.clone(), value.to_string()));
        }
    }
    let content_encoding = response.header("content-encoding").map(str::to_string);

    let mut received = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut received)
        .map_err(|error| format!("reading the response failed: {error}"))?;
    let wire_body_bytes = received.len();
    let (body, decoded) = decode_body(received, content_encoding.as_deref())?;

    Ok(ReplayResult {
        status,
        status_text,
        final_url,
        headers,
        body_hex: hex_encode(&body),
        body_bytes: body.len(),
        wire_body_bytes,
        content_encoding,
        decoded,
        elapsed_ms: started.elapsed().as_millis() as u64,
        emulate_unity: request.emulate_unity,
        sent_headers,
        skipped_headers,
        engine: "ureq",
        error: None,
        session: None,
    })
}

pub(super) fn is_transport_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("host")
        || name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("connection")
        || name.eq_ignore_ascii_case("transfer-encoding")
}

pub(super) fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

pub(super) fn is_header_value(value: &str) -> bool {
    value.len() <= 8192
        && !value
            .bytes()
            .any(|byte| byte == b'\r' || byte == b'\n' || byte == 0)
}

pub(super) fn hex_to_bytes(hex: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = hex
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if clean.len() % 2 != 0 {
        return Err("body_hex has an odd number of characters".to_string());
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.chunks(2) {
        let high =
            hex_nibble(pair[0]).ok_or_else(|| "body_hex contains non-hex characters".to_string())?;
        let low =
            hex_nibble(pair[1]).ok_or_else(|| "body_hex contains non-hex characters".to_string())?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(super) fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests;
