//! HTTP transport for `/api/v1/*`, delegating to `crate::ops`.

use std::io;

use tiny_http::{Method, Request, StatusCode};

use crate::debug_api::http::*;
use crate::telemetry::debug_log;

mod get;
mod post;

pub(crate) fn handle(
    request: Request,
    url_str: &str,
    method: &Method,
) -> io::Result<()> {
    let full_api_path = &url_str[8..];

    let (api_path, _query) = full_api_path.split_once('?').unwrap_or((full_api_path, ""));
    let refresh_force = parse_refresh_param(url_str);
    debug_log(&format!(
        "[api] {} {} (refresh_force={})",
        method, api_path, refresh_force
    ));

    match method {
        Method::Get => get::handle(request, url_str, api_path, refresh_force),
        Method::Post => post::handle(request, api_path, refresh_force),
        _ => respond_error(request, StatusCode(405), "method not allowed"),
    }
}
