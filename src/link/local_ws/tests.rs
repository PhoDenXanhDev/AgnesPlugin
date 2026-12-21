use super::*;
use tungstenite::client::IntoClientRequest;

const TOKEN: &str = "test-token-123";

type Client = WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

fn fake_state(since: u64) -> Value {
    json!({ "seq": 3, "since": since, "screen": { "lines": ["Scene: Home"] } })
}

fn start() -> u16 {
    let (listener, port) = bind(0, 1).unwrap();
    std::thread::spawn(move || serve(listener, Arc::from(TOKEN), fake_state));
    port
}

fn connect(port: u16) -> WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>> {
    let (ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{port}/")).unwrap();
    ws
}

fn call_collect(ws: &mut Client, msg: Value, events: &mut Vec<Value>) -> Value {
    ws.send(Message::Text(msg.to_string())).unwrap();
    loop {
        let Message::Text(t) = ws.read().unwrap() else {
            continue;
        };
        let v: Value = serde_json::from_str(&t).unwrap();
        if v["type"] == "result" {
            return v;
        }
        events.push(v);
    }
}

fn call(ws: &mut Client, msg: Value) -> Value {
    call_collect(ws, msg, &mut Vec::new())
}

#[test]
fn hello_auth_ping_and_events() {
    let port = start();
    let mut ws = connect(port);

    let r = call(&mut ws, json!({"v":1,"id":1,"type":"ping"}));
    assert_eq!(r["error"]["code"], "unauthorized");

    let r = call(
        &mut ws,
        json!({"v":1,"id":2,"type":"hello","payload":{"token":TOKEN,"client":"test"}}),
    );
    assert_eq!(r["ok"], true);
    assert_eq!(r["data"]["protocol"], 1);
    assert!(r["data"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "snapshot"));

    let mut events = Vec::new();
    let r = call_collect(&mut ws, json!({"v":1,"id":3,"type":"ping"}), &mut events);
    assert_eq!(
        (r["id"].as_u64(), r["data"]["pong"].as_bool()),
        (Some(3), Some(true))
    );

    let r = call_collect(
        &mut ws,
        json!({"v":1,"id":4,"type":"format_c"}),
        &mut events,
    );
    assert_eq!(r["error"]["code"], "unknown_type");

    let r = call_collect(
        &mut ws,
        json!({"v":1,"id":5,"type":"act","payload":{"canvas":"x"}}),
        &mut events,
    );
    assert_eq!(r["error"]["code"], "bad_request");

    let deadline = Instant::now() + Duration::from_secs(2);
    while events.is_empty() && Instant::now() < deadline {
        let r = call_collect(&mut ws, json!({"v":1,"id":6,"type":"ping"}), &mut events);
        assert_eq!(r["ok"], true);
    }
    std::thread::sleep(EVENT_POLL * 3);
    call_collect(&mut ws, json!({"v":1,"id":7,"type":"ping"}), &mut events);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["event"], "ui_changed");
    assert_eq!(events[0]["data"]["seq"], 3);
}

#[test]
fn wrong_token_closes_connection() {
    let port = start();
    let mut ws = connect(port);
    let r = call(
        &mut ws,
        json!({"v":1,"id":1,"type":"hello","payload":{"token":"nope"}}),
    );
    assert_eq!(r["error"]["code"], "unauthorized");

    let closed = match ws.read() {
        Ok(Message::Close(_)) => true,
        Err(_) => true,
        Ok(_) => false,
    };
    assert!(closed);
}

#[test]
fn browser_origin_is_rejected() {
    let port = start();
    let mut req = format!("ws://127.0.0.1:{port}/")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("Origin", "https://evil.example".parse().unwrap());
    assert!(tungstenite::connect(req).is_err());
}

#[test]
fn token_compare() {
    assert!(token_matches("abc", "abc"));
    assert!(!token_matches("abd", "abc"));
    assert!(!token_matches("ab", "abc"));
}
