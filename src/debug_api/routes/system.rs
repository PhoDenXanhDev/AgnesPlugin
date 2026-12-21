//! Dashboard routes: process memory, GC, threads and modules.

use std::io;
use std::thread;

use tiny_http::Request;

use crate::debug_api::http::*;
use crate::telemetry::debug_log;

use super::Ctx;

pub(crate) fn render_cameras(request: Request, _ctx: &Ctx) -> io::Result<()> {
    thread::spawn(move || {
        let value = crate::graphics::cameras::cameras_json();
        if let Err(error) = respond_json(request, &value) {
            debug_log(&format!("[api] render cameras response error: {}", error));
        }
    });
    Ok(())
}

pub(crate) fn render_low(mut request: Request, _ctx: &Ctx) -> io::Result<()> {
    let body: serde_json::Value = serde_json::from_str(&read_body(&mut request)).unwrap_or_default();
    let Some(on) = body.get("on").and_then(serde_json::Value::as_bool) else {
        return respond_json(request, &serde_json::json!({ "error": "body needs {\"on\": bool}" }));
    };
    let keep = body
        .get("keep_portraits")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or_else(|| crate::graphics::view().keep_portraits);
    crate::graphics::set_low_render(on, keep);
    if let Some(hollow) = body.get("hollow").and_then(serde_json::Value::as_bool) {
        crate::graphics::set_hollow_models(hollow);
    }
    if let Some(textures) = body.get("textures").and_then(serde_json::Value::as_bool) {
        crate::graphics::set_skip_textures(textures);
    }
    let view = crate::graphics::view();
    respond_json(
        request,
        &serde_json::json!({
            "low_render": view.low_render,
            "keep_portraits": view.keep_portraits,
            "hidden_cameras": view.hidden_cameras,
            "hook_calls": crate::graphics::low_render_hook_calls(),
            "hollow_models": view.hollow_models,
            "hollow": crate::graphics::hollow_stats(),
            "skip_textures": view.skip_textures,
            "textures": crate::graphics::texture_stats(),
        }),
    )
}

pub(crate) fn system(request: Request, ctx: &Ctx) -> io::Result<()> {
    let Ctx { url_str, .. } = *ctx;

    let since = query_param(&url_str, "since").parse::<u64>().unwrap_or(0);
    let modules = query_param(&url_str, "modules") == "1";
    thread::spawn(move || {
        let value = crate::telemetry::system_snapshot(since, modules);
        if let Err(error) = respond_json(request, &value) {
            debug_log(&format!("[api] system response error: {}", error));
        }
    });
    return Ok(());
}
