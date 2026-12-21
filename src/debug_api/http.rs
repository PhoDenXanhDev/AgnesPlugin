//! Shared HTTP helpers for the debug server: JSON replies, queries, bridge-request checks.

use tiny_http::{Header, Response, StatusCode};

use crate::ops::models::ErrorResponse;

pub(crate) const TRACE_PAGE_CSP: &str = "default-src 'none'; \
    script-src 'unsafe-inline'; \
    style-src 'unsafe-inline'; \
    img-src data:; \
    connect-src 'self'; \
    base-uri 'none'; \
    form-action 'none'; \
    frame-ancestors 'none'";

pub(crate) const BRIDGE_REJECTED: &str =
    "needs Content-Type: application/json from a loopback client (Host 127.0.0.1 / localhost)";

#[cfg(test)]
mod query_param_tests {
    use super::*;

    #[test]
    fn parses_and_decodes() {
        let p =
            parse_query_params("/api/v1/catalog/skills?q=corner%20adept&limit=5&x=a+b&bad=%zz&e");
        assert_eq!(p["q"], "corner adept");
        assert_eq!(p["limit"], "5");
        assert_eq!(p["x"], "a b");
        assert_eq!(p["bad"], "%zz");
        assert_eq!(p["e"], "");
        assert_eq!(parse_query_params("/a?q=%E3%82%A2")["q"], "ア");
        assert_eq!(parse_query_params("/a"), serde_json::json!({}));
    }
}

pub(crate) fn json_header() -> Header {
    Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap()
}

pub(crate) fn respond_json(
    request: tiny_http::Request,
    value: &serde_json::Value,
) -> Result<(), std::io::Error> {
    let body = serde_json::to_string_pretty(value).unwrap();
    let mut resp = Response::from_string(body);
    resp.add_header(json_header());
    request.respond(resp)
}

pub(crate) fn respond_raw_json(
    request: tiny_http::Request,
    body: String,
) -> Result<(), std::io::Error> {
    let mut resp = Response::from_string(body);
    resp.add_header(json_header());
    request.respond(resp)
}

pub(crate) fn respond_trace_html(request: tiny_http::Request) -> Result<(), std::io::Error> {
    respond_page_html(request, crate::debug_api::page::dashboard_html())
}

pub(crate) fn respond_page_html(
    request: tiny_http::Request,
    html: &'static str,
) -> Result<(), std::io::Error> {
    let response = Response::from_string(html)
        .with_header(
            Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..]).unwrap(),
        )
        .with_header(Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).unwrap())
        .with_header(
            Header::from_bytes(&b"Content-Security-Policy"[..], TRACE_PAGE_CSP.as_bytes()).unwrap(),
        )
        .with_header(Header::from_bytes(&b"X-Content-Type-Options"[..], &b"nosniff"[..]).unwrap());
    request.respond(response)
}

pub(crate) fn respond_error(
    request: tiny_http::Request,
    code: StatusCode,
    message: &str,
) -> Result<(), std::io::Error> {
    let error_resp = ErrorResponse {
        error: message.to_string(),
        code: code.0,
    };
    let body = serde_json::to_string(&error_resp).unwrap();
    let body_len = body.len();
    let resp = Response::empty(code)
        .with_header(json_header())
        .with_data(std::io::Cursor::new(body), Some(body_len));
    request.respond(resp)
}

pub(crate) fn read_body(request: &mut tiny_http::Request) -> String {
    let mut body = String::new();
    request.as_reader().read_to_string(&mut body).unwrap_or(0);
    body
}

pub(crate) fn header_value<'a>(headers: &'a [Header], name: &'static str) -> Option<&'a str> {
    headers
        .iter()
        .find(|header| header.field.equiv(name))
        .map(|header| header.value.as_str())
}

pub(crate) fn host_is_loopback(headers: &[Header]) -> bool {
    let Some(host) = header_value(headers, "Host") else {
        return false;
    };
    let host = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

pub(crate) fn is_json_request(request: &tiny_http::Request) -> bool {
    header_value(request.headers(), "Content-Type")
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
        .unwrap_or(false)
}

pub(crate) fn is_bridge_request(request: &tiny_http::Request) -> bool {
    if !is_json_request(request) {
        return false;
    }
    let is_local = request
        .remote_addr()
        .map(|addr| addr.ip().is_loopback())
        .unwrap_or(false);
    is_local && host_is_loopback(request.headers())
}

pub(crate) fn query_param(url: &str, key: &str) -> String {
    let Some((_path, query)) = url.split_once('?') else {
        return String::new();
    };
    for part in query.split('&') {
        if let Some((k, v)) = part.split_once('=') {
            if k == key {
                return percent_decode(v);
            }
        }
    }
    String::new()
}

pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(b'?'));
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn parse_query_params(url: &str) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    if let Some((_path, query)) = url.split_once('?') {
        for part in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            map.insert(
                percent_decode(k),
                serde_json::Value::String(percent_decode(v)),
            );
        }
    }
    serde_json::Value::Object(map)
}

pub(crate) fn parse_refresh_param(url: &str) -> bool {
    if let Some((_path, query)) = url.split_once('?') {
        for part in query.split('&') {
            if let Some((k, v)) = part.split_once('=') {
                if k == "refresh" {
                    return v == "true" || v == "1";
                }
            }
        }
    }
    false
}
