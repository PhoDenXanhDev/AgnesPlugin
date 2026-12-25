use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::handshake::server::{ErrorResponse, Request as HsRequest, Response as HsResponse};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use super::dispatch;
use super::protocol::{self, ErrorCode, ProtoError, PROTOCOL_VERSION};
use crate::telemetry::debug_log;

const MAX_CONNECTIONS: usize = 4;
const MAX_INFLIGHT: usize = 4;
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

const READ_POLL: Duration = Duration::from_millis(10);
const EVENT_POLL: Duration = Duration::from_millis(250);

const OUTBOX: usize = 256;

pub(crate) type StateSource = fn(u64) -> Value;

struct Conn {
    ws: WebSocket<TcpStream>,
    authed: bool,
    last_seq: u64,
    inflight: Arc<AtomicUsize>,
    tx: SyncSender<String>,
    id: u64,

    service: bool,
}

impl Conn {
    fn send(&mut self, text: String) -> Result<(), tungstenite::Error> {
        self.ws.send(Message::Text(text))
    }
}

pub(crate) fn bind(first_port: u16, attempts: u16) -> Option<(TcpListener, u16)> {
    (0..attempts).find_map(|offset| {
        let port = first_port.checked_add(offset)?;
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).ok()?;
        let port = listener.local_addr().ok()?.port();
        Some((listener, port))
    })
}

pub(crate) fn controller_source(since: u64) -> Value {
    crate::game_ui::controller_state(since)
}

pub(crate) fn serve(listener: TcpListener, token: Arc<str>, source: StateSource) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if active.load(Ordering::Acquire) >= MAX_CONNECTIONS {
            debug_log("[link] connection refused: too many connections");
            drop(stream);
            continue;
        }
        active.fetch_add(1, Ordering::AcqRel);
        let token = token.clone();
        let conn_active = active.clone();
        let spawned = std::thread::Builder::new()
            .name("agnes-link-conn".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    connection(stream, &token, source)
                }));
                if result.is_err() {
                    debug_log("[link] panic in a connection (contained)");
                }
                conn_active.fetch_sub(1, Ordering::AcqRel);
            });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

fn reject_browser(req: &HsRequest, resp: HsResponse) -> Result<HsResponse, ErrorResponse> {
    if req.headers().contains_key("Origin") {
        let mut deny = ErrorResponse::new(Some("origin not allowed".into()));
        *deny.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
        return Err(deny);
    }
    Ok(resp)
}

fn token_matches(given: &str, expected: &str) -> bool {
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

/// One Mihono connection: refuses browsers, requires a hello with the token in time, then handles
/// commands and pushes UI changes and relayed events.
fn connection(stream: TcpStream, token: &str, source: StateSource) {
    let peer = stream
        .peer_addr()
        .map(|a| a.to_string())
        .unwrap_or_default();
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let config = WebSocketConfig {
        max_message_size: Some(MAX_MESSAGE_BYTES),
        max_frame_size: Some(MAX_MESSAGE_BYTES),
        ..Default::default()
    };
    let ws = match tungstenite::accept_hdr_with_config(stream, reject_browser, Some(config)) {
        Ok(ws) => ws,
        Err(e) => {
            debug_log(&format!("[link] handshake failed from {peer}: {e}"));
            return;
        }
    };
    let _ = ws.get_ref().set_read_timeout(Some(READ_POLL));
    let (tx, rx): (SyncSender<String>, Receiver<String>) = sync_channel(OUTBOX);
    static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let mut conn = Conn {
        ws,
        authed: false,
        last_seq: 0,
        inflight: Arc::new(AtomicUsize::new(0)),
        tx,
        id,
        service: false,
    };

    struct Unregister(u64);
    impl Drop for Unregister {
        fn drop(&mut self) {
            super::relay::unregister_mihono(self.0);
        }
    }
    let _unregister = Unregister(id);
    let opened = Instant::now();
    let mut next_event = Instant::now();
    debug_log(&format!("[link] new connection from {peer}"));

    loop {
        if crate::runtime::is_shutting_down() {
            let _ = conn.ws.close(None);
            let _ = conn.ws.flush();
            debug_log(&format!("[link] {peer}: game is quitting, closing"));
            return;
        }

        while let Ok(text) = rx.try_recv() {
            if conn.send(text).is_err() {
                return;
            }
        }

        if conn.authed && Instant::now() >= next_event {
            next_event = Instant::now() + EVENT_POLL;
            let state = source(conn.last_seq);
            let seq = state.get("seq").and_then(Value::as_u64).unwrap_or(0);
            if seq != conn.last_seq {
                conn.last_seq = seq;
                if conn.send(protocol::event("ui_changed", state)).is_err() {
                    return;
                }
            }
        }
        if !conn.authed && opened.elapsed() > AUTH_TIMEOUT {
            let _ = conn.ws.close(None);
            let _ = conn.ws.flush();
            debug_log(&format!("[link] {peer}: no hello in time, closing"));
            return;
        }

        match conn.ws.read() {
            Ok(Message::Text(text)) => {
                if !handle_text(&mut conn, &text, token) {
                    let _ = conn.ws.close(None);
                    let _ = conn.ws.flush();
                    return;
                }
            }
            Ok(Message::Close(_)) => {
                let _ = conn.ws.flush();
                debug_log(&format!("[link] {peer} closed the connection"));
                return;
            }
            Ok(Message::Binary(_)) => {
                let e = ProtoError::new(0, ErrorCode::BadRequest, "only JSON text frames are accepted");
                if conn.send(protocol::err(&e)).is_err() {
                    return;
                }
            }
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {}
            Err(e) => {
                debug_log(&format!("[link] {peer}: {e}"));
                return;
            }
        }

        match conn.ws.flush() {
            Ok(()) => {}
            Err(e) if is_timeout(&e) => {}
            Err(_) => return,
        }
    }
}

/// Handles one text frame. Returns `false` to close the connection.
fn handle_text(conn: &mut Conn, text: &str, token: &str) -> bool {
    let req = match protocol::parse(text) {
        Ok(req) => req,
        Err(e) => return conn.send(protocol::err(&e)).is_ok(),
    };
    if !conn.authed {
        if req.kind != "hello" {
            let e = ProtoError::new(req.id, ErrorCode::Unauthorized, "send hello first");
            return conn.send(protocol::err(&e)).is_ok();
        }
        let given = req
            .payload
            .get("token")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !token_matches(given, token) {
            let e = ProtoError::new(req.id, ErrorCode::Unauthorized, "wrong token");
            let _ = conn.send(protocol::err(&e));
            return false;
        }
        conn.authed = true;
        let client = req
            .payload
            .get("client")
            .and_then(Value::as_str)
            .unwrap_or("?");
        debug_log(&format!("[link] {client} authenticated"));
        let data = json!({
            "protocol": PROTOCOL_VERSION,
            "plugin_version": env!("CARGO_PKG_VERSION"),
            "commands": dispatch::COMMANDS,
            "events": ["ui_changed", "mihono_command", "control_state"],
        });
        if !conn.send(protocol::ok(req.id, data)).is_ok() {
            return false;
        }
        if req.payload.get("role").and_then(Value::as_str) == Some("service") {
            conn.service = true;
            let info = json!({
                "client": client,
                "version": req.payload.get("version").cloned().unwrap_or(Value::Null),
                "permissions": req.payload.get("permissions").cloned().unwrap_or(Value::Null),
            });
            super::relay::register_mihono(conn.id, conn.tx.clone(), info);
        }
        return true;
    }
    match req.kind.as_str() {
        "hello" => conn
            .send(protocol::ok(
                req.id,
                json!({ "protocol": PROTOCOL_VERSION }),
            ))
            .is_ok(),
        "ping" => conn
            .send(protocol::ok(req.id, json!({ "pong": true })))
            .is_ok(),
        "mihono_reply" | "mihono_report" if conn.service => {
            let r = if req.kind == "mihono_reply" {
                super::relay::mihono_reply(conn.id, &req.payload)
            } else {
                super::relay::mihono_report(conn.id, &req.payload)
            };
            let text = match r {
                Ok(()) => protocol::ok(req.id, json!({})),
                Err(m) => protocol::err(&ProtoError::new(req.id, ErrorCode::BadRequest, m)),
            };
            conn.send(text).is_ok()
        }

        kind if dispatch::is_command(kind) || (kind == "account_switch" && conn.service) => {
            if conn.inflight.load(Ordering::Acquire) >= MAX_INFLIGHT {
                let e = ProtoError::new(req.id, ErrorCode::Busy, "too many commands running");
                return conn.send(protocol::err(&e)).is_ok();
            }
            conn.inflight.fetch_add(1, Ordering::AcqRel);
            let inflight = conn.inflight.clone();
            let tx = conn.tx.clone();
            let id = req.id;
            let spawned = std::thread::Builder::new()
                .name("agnes-link-cmd".into())
                .spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if req.kind == "account_switch" {
                            run_account_switch(&req)
                        } else {
                            dispatch::run(&req)
                        }
                    }))
                    .unwrap_or_else(|_| {
                        Err(ProtoError::new(
                            id,
                            ErrorCode::Failed,
                            "panic while running the command",
                        ))
                    });
                    let text = match result {
                        Ok(data) => protocol::ok(id, data),
                        Err(e) => protocol::err(&e),
                    };

                    let _ = tx.send(text);
                    inflight.fetch_sub(1, Ordering::AcqRel);
                });
            if spawned.is_err() {
                conn.inflight.fetch_sub(1, Ordering::AcqRel);
                let e = ProtoError::new(id, ErrorCode::Failed, "could not create the thread");
                return conn.send(protocol::err(&e)).is_ok();
            }
            true
        }
        other => {
            let e = ProtoError::new(
                req.id,
                ErrorCode::UnknownType,
                format!("unsupported command: {other}"),
            );
            conn.send(protocol::err(&e)).is_ok()
        }
    }
}

fn run_account_switch(req: &protocol::Request) -> Result<Value, ProtoError> {
    let field = |k: &str| req.payload.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    crate::game_ui::switch_account(field("trainer_id"), field("password"))
        .map_err(|m| ProtoError::new(req.id, ErrorCode::Failed, m))
}

#[cfg(test)]
mod tests;
