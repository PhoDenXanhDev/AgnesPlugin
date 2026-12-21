//! `POST /api/v1/*`: game actions from loopback JSON requests only.

use std::io;

use serde_json::Value;
use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;
use crate::ops;

pub(super) fn handle(
    mut request: Request,
    api_path: &str,
    refresh_force: bool,
) -> io::Result<()> {
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let raw = read_body(&mut request);

    let body = if raw.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&raw).unwrap_or(Value::String(raw))
    };
    match ops::setup(api_path, &body, refresh_force) {
        Ok(value) => respond_json(request, &value),
        Err(e) => respond_error(request, StatusCode(e.status), &e.message),
    }
}
