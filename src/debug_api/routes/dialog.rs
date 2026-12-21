//! Dashboard routes: open dialogs and Dialog Trace.

use std::io;
use std::thread;

use serde_json::json;
use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;
use crate::telemetry::debug_log;

use super::Ctx;

pub(crate) fn dialogs(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    let (entries, stats) = crate::telemetry::dialogs_snapshot();
    return respond_json(
        request,
        &json!({
            "active": crate::telemetry::dialogs_active(),
            "dialogs": entries,
            "stats": stats,
        }),
    );
}

pub(crate) fn dialog_trace_get(request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { url_str, .. } = *ctx;
    let id = query_param(&url_str, "id");
    if !id.is_empty() {
        let Ok(id) = id.parse::<u64>() else {
            return respond_error(request, StatusCode(400), "invalid id");
        };
        return match crate::telemetry::dialog_trace_get(id) {
            Some(body) => respond_raw_json(request, body),
            None => respond_error(
                request,
                StatusCode(404),
                "no such snapshot (it may have been deleted)",
            ),
        };
    }
    let (records, stats) = crate::telemetry::dialog_trace_list();
    return respond_json(
        request,
        &json!({ "records": records, "stats": stats, "trace": crate::telemetry::trace_stats() }),
    );
}

pub(crate) fn dialog_action(mut request: Request, ctx: &Ctx) -> io::Result<()> {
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
    let id = payload.get("id").and_then(|v| v.as_u64());
    let kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .and_then(|kind| crate::telemetry::DialogActionKind::parse(kind, payload.get("value")));
    let path_idx: Option<Vec<usize>> =
        payload.get("path").and_then(|v| v.as_array()).map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_u64().map(|n| n as usize))
                .collect()
        });
    let names: Option<Vec<String>> = payload
        .get("names")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_owned))
                .collect()
        });
    let (Some(id), Some(kind), Some(path_idx), Some(names)) = (id, kind, path_idx, names) else {
        return respond_error(
            request,
            StatusCode(400),
            "expected {id, kind: \"click\"|\"toggle\"|\"set_text\"|\"set_value\", value?, path: [number], names: [string]}",
        );
    };

    thread::spawn(move || {
        let sent = match crate::telemetry::dialog_trace_action(id, path_idx, names, kind) {
            Ok(label) => respond_json(request, &json!({ "ok": true, "done": label })),
            Err(error) => respond_error(request, StatusCode(409), &error),
        };
        if let Err(error) = sent {
            debug_log(&format!("[api] dialog action response error: {}", error));
        }
    });
    return Ok(());
}

pub(crate) fn dialog_trace_delete_clear(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { path, .. } = *ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let removed = if path.ends_with("/clear") {
        crate::telemetry::dialog_trace_clear()
    } else {
        let body = read_body(&mut request);
        let ids: Vec<u64> = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("ids").and_then(|v| v.as_array()).cloned())
            .map(|items| items.iter().filter_map(|item| item.as_u64()).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return respond_error(request, StatusCode(400), "expected a non-empty ids array");
        }
        crate::telemetry::dialog_trace_delete(&ids)
    };
    return respond_json(
        request,
        &json!({ "removed": removed, "stats": crate::telemetry::dialog_trace_stats() }),
    );
}

pub(crate) fn dialogs_clear(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    crate::telemetry::dialogs_clear();
    return respond_json(request, &json!({ "ok": true }));
}
