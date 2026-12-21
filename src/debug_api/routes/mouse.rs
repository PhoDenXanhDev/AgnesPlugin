//! Dashboard routes: Mouse button-to-handler scan.

use std::io;
use std::thread;

use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;
use crate::telemetry::debug_log;

use super::Ctx;

pub(crate) fn mouse_scan(request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    thread::spawn(move || {
        let sent = match crate::game_ui::mouse_scan() {
            Ok(value) => respond_json(request, &value),
            Err(error) => respond_error(request, StatusCode(503), &error),
        };
        if let Err(error) = sent {
            debug_log(&format!("[api] mouse scan response error: {error}"));
        }
    });
    Ok(())
}
