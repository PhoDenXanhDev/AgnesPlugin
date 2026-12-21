//! Dashboard routes: shader capture.

use std::io;

use serde_json::json;
use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;

use super::Ctx;

pub(crate) fn shaders(request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { url_str, .. } = *ctx;
    let query = query_param(&url_str, "q");
    let capture = crate::telemetry::shaders_snapshot();
    let histogram: Vec<serde_json::Value> = crate::telemetry::shader_histogram(&capture.materials)
        .into_iter()
        .map(|(shader, count)| json!({ "shader": shader, "materials": count }))
        .collect();
    let matched: Vec<&crate::telemetry::MaterialDump> = capture
        .materials
        .iter()
        .filter(|m| crate::telemetry::shader_matches_query(&query, m))
        .collect();
    return respond_json(
        request,
        &json!({
            "state": capture.state,
            "error": capture.error,
            "requested_ms": capture.requested_ms,
            "captured_ms": capture.captured_ms,
            "renderer_count": capture.renderer_count,
            "truncated": capture.truncated,
            "query": query,
            "shader_summary": histogram,
            "materials_total": capture.materials.len(),
            "materials": matched,
            "globals": capture.globals,
            "lights": capture.lights,
        }),
    );
}

pub(crate) fn shaders_capture(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    return match crate::telemetry::shaders_request_capture() {
        Ok(()) => respond_json(request, &json!({ "ok": true, "state": "pending" })),
        Err(error) => respond_error(request, StatusCode(409), &error),
    };
}
