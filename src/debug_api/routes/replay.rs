//! Dashboard routes: request replay, native replay, compress/decompress.

use std::io;
use std::thread;

use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;
use crate::telemetry::debug_log;

use super::Ctx;

pub(crate) fn replay(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let payload: crate::telemetry::ReplayRequest = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return respond_error(
                request,
                StatusCode(400),
                &format!("invalid body: {}", error),
            )
        }
    };
    return match crate::telemetry::replay_fetch(&payload) {
        Ok(result) => respond_json(request, &serde_json::to_value(result).unwrap()),
        Err(error) => respond_error(request, StatusCode(400), &error),
    };
}

pub(crate) fn replay_native(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let payload: crate::telemetry::ReplayRequest = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return respond_error(
                request,
                StatusCode(400),
                &format!("invalid body: {}", error),
            )
        }
    };

    crate::telemetry::native_replay_submit(
        payload,
        Box::new(move |result| {
            let sent = match result {
                Ok(result) => respond_json(request, &serde_json::to_value(result).unwrap()),
                Err(error) => respond_error(request, StatusCode(error.status), &error.message),
            };
            if let Err(error) = sent {
                debug_log(&format!("[api] native replay response error: {}", error));
            }
        }),
    );
    return Ok(());
}

pub(crate) fn decompress(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let payload: crate::telemetry::DecompressRequest = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return respond_error(
                request,
                StatusCode(400),
                &format!("invalid body: {}", error),
            )
        }
    };

    thread::spawn(move || {
        let sent = match crate::telemetry::decompress_response(&payload) {
            Ok(result) => respond_json(request, &serde_json::to_value(result).unwrap()),
            Err(error) => respond_error(request, StatusCode(400), &error),
        };
        if let Err(error) = sent {
            debug_log(&format!("[api] decompress response error: {}", error));
        }
    });
    return Ok(());
}

pub(crate) fn compress(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;

    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let body = read_body(&mut request);
    let payload: crate::telemetry::CompressRequest = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return respond_error(
                request,
                StatusCode(400),
                &format!("invalid body: {}", error),
            )
        }
    };
    thread::spawn(move || {
        let sent = match crate::telemetry::compress_request(&payload) {
            Ok(result) => respond_json(request, &serde_json::to_value(result).unwrap()),
            Err(error) => respond_error(request, StatusCode(400), &error),
        };
        if let Err(error) = sent {
            debug_log(&format!("[api] compress response error: {}", error));
        }
    });
    return Ok(());
}
