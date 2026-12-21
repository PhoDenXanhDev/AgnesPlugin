//! Agnes Link: connections between the plugin and external tools.

mod control;
mod dispatch;
mod local_ws;
mod protocol;
mod race_live;
mod relay;

pub(crate) use race_live::publish as publish_race;
pub(crate) use relay::call_mihono_local;
pub(crate) use control::settings::peek_settings as control_settings;
pub(crate) use control::{
    set_enabled as control_set_enabled, set_link as control_set_link, status as control_status,
    LinkState as ControlState, LinkStatus as ControlStatus,
};

use std::sync::Arc;

use serde_json::json;

use crate::telemetry::debug_log;

const FIRST_PORT: u16 = 2026;
const PORT_ATTEMPTS: u16 = 20;

static LINK_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn link_port() -> u16 {
    LINK_PORT.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn mihono_link() -> Option<(String, String, &'static str)> {
    let status = relay::mihono_status();
    if status.get("online").and_then(serde_json::Value::as_bool) != Some(true) {
        return None;
    }
    let text = |v: Option<&serde_json::Value>| match v {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    let info = status.get("info");
    Some((
        text(info.and_then(|i| i.get("client"))),
        text(info.and_then(|i| i.get("version"))),
        relay::run_state().as_str(),
    ))
}

pub(crate) fn mihono_running() -> bool {
    relay::run_state() != relay::RunState::Idle
}

pub(crate) fn start() {
    let mut raw = [0u8; 24];
    if let Err(e) = crate::system::os_random(&mut raw) {
        debug_log(&format!(
            "[link] could not create the token: {e}; Agnes Link not started"
        ));
        return;
    }
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();

    let Some((listener, port)) = local_ws::bind(FIRST_PORT, PORT_ATTEMPTS) else {
        debug_log(&format!(
            "[link] could not bind 127.0.0.1:{FIRST_PORT}..+{PORT_ATTEMPTS}"
        ));
        return;
    };

    let info = json!({
        "protocol": protocol::PROTOCOL_VERSION,
        "host": "127.0.0.1",
        "port": port,
        "token": token,
        "pid": std::process::id(),
        "plugin_version": env!("CARGO_PKG_VERSION"),
    });
    let path = crate::telemetry::output_path("link.json");
    if let Err(e) = std::fs::write(
        &path,
        serde_json::to_string_pretty(&info).unwrap_or_default(),
    ) {
        debug_log(&format!(
            "[link] could not write {}: {e}; Agnes Link not started",
            path.display()
        ));
        return;
    }

    let token: Arc<str> = Arc::from(token);
    let spawned = std::thread::Builder::new()
        .name("agnes-link-accept".into())
        .spawn(move || local_ws::serve(listener, token, local_ws::controller_source));
    match spawned {
        Ok(_) => {
            LINK_PORT.store(port, std::sync::atomic::Ordering::Relaxed);
            debug_log(&format!(
                "[link] Agnes Link (WebSocket) listening on 127.0.0.1:{port}"
            ))
        }
        Err(e) => debug_log(&format!("[link] could not create the accept thread: {e}")),
    }

    control::start();
}
