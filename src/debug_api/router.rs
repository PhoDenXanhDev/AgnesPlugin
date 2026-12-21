//! Debug HTTP routing table (loopback only; writes require a bridge request).

use serde_json::json;
use tiny_http::{Method, Request, StatusCode};

use crate::debug_api::http::*;
use crate::debug_api::routes::{self, Ctx};

pub fn handle_request(request: Request) -> Result<(), std::io::Error> {
    let url_str = request.url().to_string();
    let method = request.method().clone();
    let (path, _) = url_str.split_once('?').unwrap_or((&url_str, ""));

    let is_page = method == Method::Get && (path == "/html" || path == "/html/");
    let is_mouse_page = method == Method::Get && (path == "/html/mouse" || path == "/html/mouse/");
    if is_page {
        return respond_trace_html(request);
    }
    if is_mouse_page {
        return respond_page_html(request, crate::debug_api::page::mouse_html());
    }

    let ctx = Ctx {
        url_str: &url_str,
        path,
    };
    match (&method, path) {
        (Method::Get, "/html/session") => respond_json(
            request,
            &json!({ "secure": false, "authenticated": true, "session_expires_in_secs": null,
                     "webhook_configured": false, "otp": { "active": false, "retry_after_secs": null } }),
        ),
        (Method::Get, "/html/data") => routes::trace::data(request, &ctx),
        (Method::Get, "/html/dialogs") => routes::dialog::dialogs(request, &ctx),
        (Method::Get, "/html/shaders") => routes::shaders::shaders(request, &ctx),
        (Method::Post, "/html/shaders/capture") => routes::shaders::shaders_capture(request, &ctx),
        (Method::Get, "/html/dialog-trace") => routes::dialog::dialog_trace_get(request, &ctx),
        (Method::Get, "/html/controller/state") => {
            routes::controller::controller_state(request, &ctx)
        }
        (Method::Get, "/html/system") => routes::system::system(request, &ctx),
        (Method::Get, "/html/render/cameras") => routes::system::render_cameras(request, &ctx),
        (Method::Post, "/html/render/low") => routes::system::render_low(request, &ctx),
        (Method::Post, "/html/photo/inject") => routes::photo::photo_inject(request, &ctx),
        (Method::Get, "/html/controller/snapshot") => {
            routes::controller::controller_snapshot(request, &ctx)
        }
        (Method::Post, "/html/dialog-trace/action") => routes::dialog::dialog_action(request, &ctx),
        (Method::Post, "/html/controller/action") => {
            routes::controller::controller_action(request, &ctx)
        }
        (Method::Post, "/html/controller/home-swipe") => {
            routes::controller::home_swipe(request, &ctx)
        }
        (Method::Get, "/html/click-log") => routes::controller::click_log(request, &ctx),
        (Method::Post, "/html/click-log/record") => {
            routes::controller::click_log_record(request, &ctx)
        }
        (Method::Post, "/html/click-log/clear") => {
            routes::controller::click_log_clear(request, &ctx)
        }
        (Method::Get, "/html/mouse/scan") => routes::mouse::mouse_scan(request, &ctx),
        (Method::Get, "/html/ui-map") => routes::controller::ui_map(request, &ctx),
        (Method::Get, "/html/ui-map/screen") => routes::controller::ui_map_screen(request, &ctx),
        (Method::Post, "/html/ui-map/capture") => routes::controller::ui_map_capture(request, &ctx),
        (Method::Post, "/html/ui-map/clear") => routes::controller::ui_map_clear(request, &ctx),
        (Method::Post, "/html/dialog-trace/delete")
        | (Method::Post, "/html/dialog-trace/clear") => {
            routes::dialog::dialog_trace_delete_clear(request, &ctx)
        }
        (Method::Post, "/html/dialogs/clear") => routes::dialog::dialogs_clear(request, &ctx),
        (Method::Post, "/html/trace-state") => routes::trace::trace_state(request, &ctx),
        (Method::Post, "/html/clear") | (Method::Post, "/html/delete") => {
            routes::trace::trace_clear_delete(request, &ctx)
        }
        (Method::Post, "/html/replay") => routes::replay::replay(request, &ctx),
        (Method::Post, "/html/replay-native") => routes::replay::replay_native(request, &ctx),
        (Method::Post, "/html/decompress") => routes::replay::decompress(request, &ctx),
        (Method::Post, "/html/compress") => routes::replay::compress(request, &ctx),
        _ => {
            if !url_str.starts_with("/api/v1/") {
                return respond_error(request, StatusCode(404), "not found");
            }
            crate::debug_api::v1::handle(request, &url_str, &method)
        }
    }
}
