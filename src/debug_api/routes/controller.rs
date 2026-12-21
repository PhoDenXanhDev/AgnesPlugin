//! Dashboard routes: Controller state, UI snapshots, actions, Home camera.

use std::io;
use std::thread;

use serde_json::json;
use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;
use crate::telemetry::debug_log;

use super::Ctx;

pub(crate) fn controller_state(request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { url_str, .. } = *ctx;
    let since = query_param(&url_str, "since").parse::<u64>().unwrap_or(0);
    return respond_json(request, &crate::telemetry::controller_state(since));
}

pub(crate) fn controller_snapshot(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    thread::spawn(move || {
        let sent = match crate::telemetry::controller_snapshot() {
            Ok(value) => respond_json(request, &value),
            Err(error) => respond_error(request, StatusCode(503), &error),
        };
        if let Err(error) = sent {
            debug_log(&format!(
                "[api] controller snapshot response error: {}",
                error
            ));
        }
    });
    return Ok(());
}

pub(crate) fn controller_action(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let payload: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(error) => {
            return respond_error(request, StatusCode(400), &format!("invalid body: {error}"))
        }
    };
    let Some(action) = crate::game_ui::parse_controller_action(&payload) else {
        return respond_error(
            request,
            StatusCode(400),
            crate::game_ui::CONTROLLER_ACTION_HINT,
        );
    };
    thread::spawn(move || {
        let sent = match crate::game_ui::run_controller_action(action) {
            Ok(label) => respond_json(request, &json!({ "ok": true, "done": label })),
            Err(error) => respond_error(request, StatusCode(409), &error),
        };
        if let Err(error) = sent {
            debug_log(&format!(
                "[api] controller action response error: {}",
                error
            ));
        }
    });
    return Ok(());
}

pub(crate) fn home_swipe(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let dir = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("dir").and_then(|d| d.as_f64()))
        .filter(|d| *d != 0.0 && d.is_finite());
    let Some(dir) = dir else {
        return respond_error(request, StatusCode(400), "expected {dir: -1 | 1}");
    };
    thread::spawn(move || {
        let sent = match crate::telemetry::controller_home_swipe(dir as f32) {
            Ok(v) => respond_json(request, &v),
            Err(error) => respond_error(request, StatusCode(409), &error),
        };
        if let Err(error) = sent {
            debug_log(&format!("[api] home swipe response error: {}", error));
        }
    });
    return Ok(());
}

pub(crate) fn click_log(request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { url_str, .. } = *ctx;
    let since = query_param(&url_str, "since").parse::<u64>().unwrap_or(0);
    let epoch = query_param(&url_str, "epoch")
        .parse::<u64>()
        .unwrap_or(u64::MAX);
    respond_json(request, &crate::game_ui::click_log_state(since, epoch))
}

pub(crate) fn click_log_record(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let on = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("on").and_then(|b| b.as_bool()));
    let Some(on) = on else {
        return respond_error(request, StatusCode(400), "expected {on: true | false}");
    };
    respond_json(request, &crate::game_ui::click_log_set_recording(on))
}

pub(crate) fn click_log_clear(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    respond_json(request, &crate::game_ui::click_log_clear())
}

pub(crate) fn ui_map(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    respond_json(request, &crate::game_ui::ui_map_index())
}

pub(crate) fn ui_map_screen(request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { url_str, .. } = *ctx;
    let stem = query_param(&url_str, "stem");
    match crate::game_ui::ui_map_screen(&stem) {
        Ok(v) => respond_json(request, &v),
        Err(e) => respond_error(request, StatusCode(404), &e),
    }
}

pub(crate) fn ui_map_capture(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    thread::spawn(move || {
        let sent = match crate::game_ui::ui_map_capture() {
            Ok(v) => respond_json(request, &v),
            Err(e) => respond_error(request, StatusCode(503), &e),
        };
        if let Err(error) = sent {
            debug_log(&format!("[api] ui-map capture response error: {}", error));
        }
    });
    Ok(())
}

pub(crate) fn ui_map_clear(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    respond_json(request, &crate::game_ui::ui_map_clear())
}
