use tiny_http::Header;

use super::http::*;
use super::router::handle_request;

struct Reply {
    status: u16,
    json: serde_json::Value,
    csp: Option<String>,
}

fn host(value: &str) -> Header {
    Header::from_bytes(&b"Host"[..], value.as_bytes()).unwrap()
}

#[test]
fn replay_host_must_be_loopback() {
    assert!(host_is_loopback(&[host("localhost:2016")]));
    assert!(host_is_loopback(&[host("127.0.0.1:2016")]));
    assert!(host_is_loopback(&[host("[::1]:2016")]));
    assert!(!host_is_loopback(&[host("evil.example:2016")]));
    assert!(!host_is_loopback(&[]));
}

fn call(base: &str, method: &str, path: &str, body: Option<(&str, &str)>) -> Reply {
    let request = ureq::request(method, &format!("{base}{path}"));
    let result = match body {
        Some((content_type, body)) => request.set("Content-Type", content_type).send_string(body),
        None => request.call(),
    };
    let response = match result {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(error) => panic!("{method} {path}: {error}"),
    };
    let status = response.status();
    let csp = response
        .header("Content-Security-Policy")
        .map(str::to_owned);
    let text = response.into_string().unwrap();
    let json = serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text));
    Reply { status, json, csp }
}

#[test]
fn debug_server_needs_no_login_but_writes_need_json() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let _ = handle_request(request);
        }
    });
    let base = format!("http://127.0.0.1:{port}");

    let page = call(&base, "GET", "/html", None);
    assert_eq!(page.status, 200);
    assert!(page.csp.unwrap_or_default().contains("connect-src 'self'"));
    let session = call(&base, "GET", "/html/session", None);
    assert_eq!(session.json["authenticated"], true);
    assert_eq!(session.json["secure"], false);

    let form = Some(("application/x-www-form-urlencoded", "a=1"));
    assert_eq!(call(&base, "POST", "/html/clear", form).status, 403);
    assert_eq!(call(&base, "POST", "/api/v1/trainee/select", form).status, 403);

    let json = Some(("application/json", "{}"));
    assert_eq!(call(&base, "POST", "/html/otp/request", json).status, 404);
    assert_eq!(call(&base, "GET", "/nothing", None).status, 404);
}
