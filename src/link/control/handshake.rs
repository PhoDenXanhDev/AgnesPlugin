//! Connects to AgnesControl and performs the `device_hello` handshake.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::Message;

use super::session::{is_timeout, set_read_timeout, Ws};
use crate::link::protocol::PROTOCOL_VERSION;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

pub(crate) enum Credential<'a> {
    Token(&'a str),
    PairCode(&'a str),
}

pub(crate) enum Outcome {
    Accepted {
        ws: Ws,
        device_id: String,
        new_token: Option<String>,
    },

    Rejected { code: String, message: String },

    Failed(String),
}

pub(crate) fn connect(url: &str) -> Result<Ws, String> {
    let request = url
        .into_client_request()
        .map_err(|e| format!("invalid url: {e}"))?;
    let uri = request.uri().clone();
    let host = uri
        .host()
        .ok_or("url has no host")?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("wss") {
            443
        } else {
            80
        });
    let addr = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("could not resolve {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("could not resolve {host}"))?;
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
        .map_err(|e| format!("could not connect to {host}:{port}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
    let config = WebSocketConfig {
        max_message_size: Some(MAX_MESSAGE_BYTES),
        max_frame_size: Some(MAX_MESSAGE_BYTES),
        ..Default::default()
    };
    let (ws, _) = tungstenite::client_tls_with_config(request, stream, Some(config), None)
        .map_err(|e| format!("WebSocket handshake failed: {e}"))?;
    Ok(ws)
}

pub(crate) fn hostname() -> Option<String> {
    let raw = std::env::var("COMPUTERNAME").ok()?;
    let name: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Sends `device_hello` and reads the answer (device id, new token or a rejection code).
pub(crate) fn hello(mut ws: Ws, steam_id: u64, cred: Credential, mihono: Value) -> Outcome {
    let mut payload = json!({
        "steam_id": steam_id.to_string(),
        "protocol": PROTOCOL_VERSION,
        "plugin_version": env!("CARGO_PKG_VERSION"),
        "mihono": mihono,
    });

    if let Some(name) = hostname() {
        payload["hostname"] = json!(name);
    }
    match cred {
        Credential::Token(t) => payload["device_token"] = json!(t),
        Credential::PairCode(c) => payload["pair_code"] = json!(c),
    }
    let msg = json!({ "v": PROTOCOL_VERSION, "id": 1, "type": "device_hello", "payload": payload });
    if let Err(e) = ws.send(Message::Text(msg.to_string())) {
        return Outcome::Failed(format!("sending device_hello failed: {e}"));
    }
    set_read_timeout(&ws, Duration::from_millis(200));
    let deadline = Instant::now() + HELLO_TIMEOUT;
    while Instant::now() < deadline {
        match ws.read() {
            Ok(Message::Text(text)) => {
                let Ok(v) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if v.get("type").and_then(Value::as_str) != Some("result")
                    || v.get("id").and_then(Value::as_u64) != Some(1)
                {
                    continue;
                }
                if v.get("ok").and_then(Value::as_bool) == Some(true) {
                    let data = v.get("data").cloned().unwrap_or(Value::Null);
                    let device_id = data
                        .get("device_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if device_id.is_empty() {
                        return Outcome::Failed("Control's answer has no device_id".into());
                    }
                    let new_token = data
                        .get("device_token")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    return Outcome::Accepted {
                        ws,
                        device_id,
                        new_token,
                    };
                }
                let err = v.get("error").cloned().unwrap_or(Value::Null);
                let code = err
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("failed")
                    .to_string();
                let message = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                return if matches!(
                    code.as_str(),
                    "unauthorized" | "steam_mismatch" | "version_mismatch"
                ) {
                    Outcome::Rejected { code, message }
                } else {
                    Outcome::Failed(format!("{code}: {message}"))
                };
            }
            Ok(Message::Close(_)) => {
                return Outcome::Failed("Control closed the connection during the handshake".into())
            }
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {}
            Err(e) => return Outcome::Failed(format!("connection lost during the handshake: {e}")),
        }
    }
    Outcome::Failed("Control did not answer device_hello".into())
}
