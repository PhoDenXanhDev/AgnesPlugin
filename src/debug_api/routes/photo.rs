//! Dashboard routes: inject an image into the game's photo save flow.

use std::io;

use serde_json::Value;
use tiny_http::{Request, StatusCode};

use crate::debug_api::http::*;

use super::Ctx;

const MAX_BASE64_CHARS: usize = 14 * 1024 * 1024;

pub(crate) fn photo_inject(mut request: Request, ctx: &Ctx) -> io::Result<()> {
    let _ = ctx;
    if !is_bridge_request(&request) {
        return respond_error(request, StatusCode(403), BRIDGE_REJECTED);
    }
    let raw = read_body(&mut request);
    let payload: Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(_) => {
            return respond_error(
                request,
                StatusCode(400),
                "body must be JSON {image_base64, place?}",
            );
        }
    };
    let declared = payload
        .get("image_base64")
        .and_then(Value::as_str)
        .unwrap_or("");
    if declared.len() > MAX_BASE64_CHARS {
        return respond_error(request, StatusCode(413), "image too large (limit ~10 MB)");
    }
    let encoded = match declared.split_once("base64,") {
        Some((_, rest)) => rest,
        None => declared,
    };
    let image = match base64_decode(encoded) {
        Some(bytes) => bytes,
        None => return respond_error(request, StatusCode(400), "invalid image_base64"),
    };
    let place = payload
        .get("place")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .clamp(0, 5) as i32;
    return match crate::game_ui::photo_inject(&image, place) {
        Ok(value) => respond_json(request, &value),
        Err(error) => respond_error(request, StatusCode(500), &error),
    };
}

fn base64_value(byte: u8) -> Option<u32> {
    match byte {
        b'A'..=b'Z' => Some((byte - b'A') as u32),
        b'a'..=b'z' => Some((byte - b'a') as u32 + 26),
        b'0'..=b'9' => Some((byte - b'0') as u32 + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(input.len() / 4 * 3 + 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for ch in input.chars() {
        if !ch.is_ascii() {
            return None;
        }
        match ch {
            '=' => break,
            '\n' | '\r' | ' ' | '\t' => continue,
            _ => {}
        }
        let value = base64_value(ch as u8)?;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}
