//! `GET /api/v1/*`: game data reads, delegated to `crate::ops`.

use std::io;

use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;
use crate::ops;

pub(super) fn handle(
    request: Request,
    url: &str,
    api_path: &str,
    refresh_force: bool,
) -> io::Result<()> {
    let params = parse_query_params(url);
    match ops::query_with(api_path, refresh_force, &params) {
        Ok(value) => respond_json(request, &value),
        Err(e) => respond_error(request, StatusCode(e.status), &e.message),
    }
}
