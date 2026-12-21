//! Relays messages between AgnesControl and the Mihono service.

use std::collections::BTreeMap;
use std::sync::mpsc::SyncSender;
use std::sync::Mutex;

use serde_json::{json, Value};

use super::protocol::{self, ErrorCode, ProtoError};

const MAX_PENDING: usize = 64;

static HUB: Mutex<Hub> = Mutex::new(Hub {
    mihono: None,
    run_state: RunState::Idle,
    run: Value::Null,
    control: None,
    pending: BTreeMap::new(),
    local: BTreeMap::new(),
    next_cid: 0,
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunState {
    Idle,
    Running,
    Paused,
}

impl RunState {
    fn parse(s: &str) -> Self {
        match s {
            "running" => RunState::Running,
            "paused" => RunState::Paused,
            _ => RunState::Idle,
        }
    }
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RunState::Idle => "idle",
            RunState::Running => "running",
            RunState::Paused => "paused",
        }
    }
}

struct Mihono {
    conn_id: u64,
    tx: SyncSender<String>,
    info: Value,
}

struct Hub {
    mihono: Option<Mihono>,
    run_state: RunState,
    run: Value,
    control: Option<SyncSender<String>>,
    pending: BTreeMap<u64, u64>,

    local: BTreeMap<u64, SyncSender<Value>>,
    next_cid: u64,
}

fn with_hub<R>(f: impl FnOnce(&mut Hub) -> R) -> R {
    f(&mut HUB.lock().unwrap_or_else(|e| e.into_inner()))
}

fn send_control(hub: &Hub, text: String) {
    if let Some(tx) = &hub.control {
        let _ = tx.try_send(text);
    }
}

pub(crate) fn register_mihono(conn_id: u64, tx: SyncSender<String>, info: Value) {
    with_hub(|h| {
        let connected = h.control.is_some();
        let _ = tx.try_send(protocol::event(
            "control_state",
            json!({ "connected": connected }),
        ));
        h.mihono = Some(Mihono { conn_id, tx, info });
        h.run_state = RunState::Idle;
        send_control(h, protocol::event("mihono_status", status_of(h)));
    });
}

pub(crate) fn unregister_mihono(conn_id: u64) {
    with_hub(|h| {
        if h.mihono.as_ref().map(|m| m.conn_id) != Some(conn_id) {
            return;
        }
        h.mihono = None;
        h.run_state = RunState::Idle;
        h.run = Value::Null;

        let pending: Vec<u64> = std::mem::take(&mut h.pending).into_values().collect();
        for id in pending {
            let e = ProtoError::new(id, ErrorCode::Failed, "Mihono disconnected");
            send_control(h, protocol::err(&e));
        }
        for (_, tx) in std::mem::take(&mut h.local) {
            let _ = tx.try_send(json!({ "ok": false, "error": "Mihono disconnected." }));
        }
        send_control(h, protocol::event("mihono_status", status_of(h)));
    });
}

fn status_of(h: &Hub) -> Value {
    match &h.mihono {
        Some(m) => {
            json!({ "online": true, "info": m.info, "run_state": h.run_state.as_str(), "run": h.run })
        }
        None => json!({ "online": false, "run_state": "idle" }),
    }
}

pub(crate) fn mihono_status() -> Value {
    with_hub(|h| status_of(h))
}

pub(crate) fn run_state() -> RunState {
    with_hub(|h| h.run_state)
}

fn is_account_command(command: &Value) -> bool {
    command
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.starts_with("accounts_"))
}

pub(crate) fn call_mihono_local(mut command: Value) -> Result<std::sync::mpsc::Receiver<Value>, String> {
    if let Some(obj) = command.as_object_mut() {
        obj.insert("origin".into(), json!("overlay"));
    } else {
        return Err("command must be an object".into());
    }
    with_hub(|h| {
        let Some(m) = &h.mihono else {
            return Err("Mihono is not running.".to_string());
        };
        if h.local.len() >= MAX_PENDING {
            return Err("Too many requests are waiting for Mihono.".to_string());
        }
        h.next_cid += 1;
        let cid = h.next_cid;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let msg = protocol::event("mihono_command", json!({ "cid": cid, "command": command }));
        m.tx.try_send(msg)
            .map_err(|_| "The queue to Mihono is full.".to_string())?;
        h.local.insert(cid, tx);
        Ok(rx)
    })
}

pub(crate) fn forward_to_mihono(control_id: u64, mut command: Value) -> Result<(), ProtoError> {
    if is_account_command(&command) {
        return Err(ProtoError::new(
            control_id,
            ErrorCode::BadRequest,
            "account commands are only accepted from the game overlay",
        ));
    }
    if let Some(obj) = command.as_object_mut() {
        obj.remove("origin");
    }
    with_hub(|h| {
        let Some(m) = &h.mihono else {
            return Err(ProtoError::new(
                control_id,
                ErrorCode::Failed,
                "Mihono service is not running",
            ));
        };
        if h.pending.len() >= MAX_PENDING {
            return Err(ProtoError::new(
                control_id,
                ErrorCode::Busy,
                "too many Mihono commands waiting",
            ));
        }
        h.next_cid += 1;
        let cid = h.next_cid;
        let msg = protocol::event("mihono_command", json!({ "cid": cid, "command": command }));
        m.tx.try_send(msg)
            .map_err(|_| ProtoError::new(control_id, ErrorCode::Busy, "the queue to Mihono is full"))?;
        h.pending.insert(cid, control_id);
        Ok(())
    })
}

pub(crate) fn mihono_reply(conn_id: u64, payload: &Value) -> Result<(), String> {
    let cid = payload
        .get("cid")
        .and_then(Value::as_u64)
        .ok_or("expected cid")?;
    let reply = payload.get("reply").cloned().unwrap_or(Value::Null);
    with_hub(|h| {
        if h.mihono.as_ref().map(|m| m.conn_id) != Some(conn_id) {
            return Err("not the Mihono service".to_string());
        }
        if let Some(tx) = h.local.remove(&cid) {
            let _ = tx.try_send(reply);
            return Ok(());
        }
        let control_id = h.pending.remove(&cid).ok_or("cid is no longer waiting")?;
        send_control(h, protocol::ok(control_id, reply));
        Ok(())
    })
}

pub(crate) fn mihono_report(conn_id: u64, payload: &Value) -> Result<(), String> {
    with_hub(|h| {
        if h.mihono.as_ref().map(|m| m.conn_id) != Some(conn_id) {
            return Err("not the Mihono service".to_string());
        }
        if let Some(status) = payload.get("status") {
            let state = status
                .get("run_state")
                .and_then(Value::as_str)
                .unwrap_or("idle");
            h.run_state = RunState::parse(state);
            h.run = status.get("run").cloned().unwrap_or(Value::Null);
        }
        send_control(h, protocol::event("mihono_event", payload.clone()));
        Ok(())
    })
}

pub(crate) fn set_control(tx: Option<SyncSender<String>>) {
    with_hub(|h| {
        let connected = tx.is_some();
        h.control = tx;
        if !connected {
            h.pending.clear();
        }
        if let Some(m) = &h.mihono {
            let _ = m.tx.try_send(protocol::event(
                "control_state",
                json!({ "connected": connected }),
            ));
        }
    });
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    with_hub(|h| {
        h.mihono = None;
        h.run_state = RunState::Idle;
        h.run = Value::Null;
        h.control = None;
        h.pending.clear();
        h.local.clear();
    });
}

#[cfg(test)]
mod tests;
