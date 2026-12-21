//! Dashboard routes: Network Trace.

use std::io;

use serde_json::json;
use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;

use super::Ctx;

pub(crate) fn data(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    return respond_json(
        request,
        &json!({
            "events": crate::telemetry::trace_snapshot(),
            "stats": crate::telemetry::trace_stats(),
            "active_dialogs": crate::telemetry::dialogs_active(),
        }),
    );
}

pub(crate) fn trace_state(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let payload: serde_json::Value = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return respond_error(
                request,
                StatusCode(400),
                &format!("invalid body: {}", error),
            )
        }
    };
    let requested = match payload.get("state").and_then(|v| v.as_str()) {
        Some("pause") => crate::config::TraceMode::Pause,
        Some("enable") => crate::config::TraceMode::Enable,
        _ => {
            return respond_error(
                request,
                StatusCode(400),
                "state must be \"pause\" or \"enable\"",
            )
        }
    };
    return match crate::telemetry::trace_set_mode(requested) {
        Ok(_) => respond_json(
            request,
            &json!({ "stats": crate::telemetry::trace_stats() }),
        ),
        Err(error) => respond_error(request, StatusCode(409), &error),
    };
}

pub(crate) fn trace_clear_delete(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { path, .. } = *ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let payload: serde_json::Value = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return respond_error(
                request,
                StatusCode(400),
                &format!("invalid body: {}", error),
            )
        }
    };
    let result = if path == "/html/clear" {
        let scope = payload
            .get("scope")
            .and_then(|v| v.as_str())
            .unwrap_or("all");
        crate::telemetry::trace_clear(scope)
    } else {
        let ids: Vec<u64> = payload
            .get("ids")
            .and_then(|v| v.as_array())
            .map(|items| items.iter().filter_map(|item| item.as_u64()).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            Err("expected a non-empty ids array".to_string())
        } else {
            crate::telemetry::trace_delete(&ids)
        }
    };
    return match result {
        Ok(removed) => respond_json(
            request,
            &json!({ "removed": removed, "stats": crate::telemetry::trace_stats() }),
        ),
        Err(error) => respond_error(request, StatusCode(400), &error),
    };
}
