use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::{accept, Message};

use super::handshake::{self, Credential, Outcome};
use super::session::{self, Game};
use crate::link::protocol::{ErrorCode, ProtoError, Request};
use crate::link::relay;

const HOME: u8 = 0;
const RACE: u8 = 1;

const LOADING: u8 = 2;

type ServerWs = tungstenite::WebSocket<std::net::TcpStream>;

struct FakeGame {
    seq: AtomicU64,
}

impl Game for FakeGame {
    fn state(&self, _since: u64) -> Value {
        json!({ "seq": self.seq.load(Ordering::Relaxed), "screen": { "lines": ["Scene: Home (2)"] }, "busy": false,
                "blocked": false, "dialogs": [], "events": [] })
    }
    fn run(&self, req: &Request) -> Result<Value, ProtoError> {
        match req.kind.as_str() {
            "snapshot" => Ok(json!({ "regions": [], "screen": ["Scene: Home (2)"] })),
            "act" => Ok(json!({ "done": "Btn: click" })),
            _ => Err(ProtoError::new(req.id, ErrorCode::UnknownType, "x")),
        }
    }
}

struct RaceGame;

impl Game for RaceGame {
    fn state(&self, _since: u64) -> Value {
        json!({ "seq": 1, "screen": { "scene": { "name": "Race", "id": 5 } }, "busy": false, "blocked": false,
                "dialogs": [], "events": [] })
    }
    fn run(&self, req: &Request) -> Result<Value, ProtoError> {
        match req.kind.as_str() {
            "snapshot" => Ok(json!({ "regions": [] })),
            _ => Err(ProtoError::new(req.id, ErrorCode::UnknownType, "x")),
        }
    }
    fn race_time(&self) -> Option<f32> {
        Some(12.5)
    }
}

struct LeavingRaceGame {
    phase: Arc<std::sync::atomic::AtomicU8>,
}

impl Game for LeavingRaceGame {
    fn state(&self, _since: u64) -> Value {
        let (screen, busy) = match self.phase.load(Ordering::Relaxed) {
            RACE => (json!({ "scene": { "name": "Race", "id": 1 } }), false),
            LOADING => (json!({ "scene": null, "view": null }), true),
            _ => (json!({ "scene": { "name": "Home", "id": 2 } }), false),
        };
        json!({ "seq": 1, "screen": screen, "busy": busy, "blocked": false, "dialogs": [], "events": [] })
    }
    fn run(&self, req: &Request) -> Result<Value, ProtoError> {
        Err(ProtoError::new(req.id, ErrorCode::UnknownType, "x"))
    }
}

fn read_json(ws: &mut ServerWs) -> Value {
    loop {
        if let Message::Text(t) = ws.read().unwrap() {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

fn read_until(ws: &mut ServerWs, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < deadline, "timed out waiting for a message");
        let v = read_json(ws);
        if pred(&v) {
            return v;
        }
    }
}

fn send(ws: &mut ServerWs, v: Value) {
    ws.send(Message::Text(v.to_string())).unwrap();
}

#[test]
fn pair_status_watch_lock_and_relay() {
    let _g = crate::link::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    relay::reset_for_test();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = accept(stream).unwrap();

        let hello = read_json(&mut ws);
        assert_eq!(hello["type"], "device_hello");
        assert_eq!(hello["payload"]["pair_code"], "PAIR1234");
        assert_eq!(hello["payload"]["steam_id"], "76561198000000001");
        assert_eq!(
            hello["payload"]["hostname"].as_str().map(str::to_string),
            super::handshake::hostname()
        );
        send(
            &mut ws,
            json!({"v":1,"id":1,"type":"result","ok":true,"data":{"device_id":"dev-1","device_token":"tok-1"}}),
        );

        let status = read_until(&mut ws, |v| v["event"] == "status");
        assert_eq!(status["data"]["mihono"]["online"], false);

        send(&mut ws, json!({"v":1,"id":10,"type":"ping"}));
        assert_eq!(read_until(&mut ws, |v| v["id"] == 10)["data"]["pong"], true);
        send(&mut ws, json!({"v":1,"id":11,"type":"format_c"}));
        assert_eq!(
            read_until(&mut ws, |v| v["id"] == 11)["error"]["code"],
            "unknown_type"
        );

        send(&mut ws, json!({"v":1,"id":12,"type":"watch_start"}));
        read_until(&mut ws, |v| v["event"] == "snapshot");

        send(&mut ws, json!({"v":1,"id":13,"type":"act","payload":{}}));
        assert_eq!(
            read_until(&mut ws, |v| v["id"] == 13)["data"]["done"],
            "Btn: click"
        );
        let (m_tx, m_rx) = sync_channel(16);
        relay::register_mihono(99, m_tx, json!({}));
        relay::mihono_report(99, &json!({"status": {"run_state": "running"}})).unwrap();
        send(&mut ws, json!({"v":1,"id":14,"type":"act","payload":{}}));
        assert_eq!(
            read_until(&mut ws, |v| v["id"] == 14)["error"]["code"],
            "locked_by_run"
        );

        send(
            &mut ws,
            json!({"v":1,"id":15,"type":"mihono","payload":{"type":"status"}}),
        );
        let cmd: Value = loop {
            let v: Value =
                serde_json::from_str(&m_rx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
            if v["event"] == "mihono_command" {
                break v;
            }
        };
        assert_eq!(cmd["data"]["command"]["type"], "status");
        relay::mihono_reply(
            99,
            &json!({"cid": cmd["data"]["cid"], "reply": {"ok": true, "data": "x"}}),
        )
        .unwrap();
        assert_eq!(read_until(&mut ws, |v| v["id"] == 15)["data"]["data"], "x");
        relay::unregister_mihono(99);
        ws.close(None).unwrap();
        let _ = ws.flush();
    });

    let ws = handshake::connect(&format!("ws://127.0.0.1:{port}/ws/device")).unwrap();
    let outcome = handshake::hello(
        ws,
        76561198000000001,
        Credential::PairCode("PAIR1234"),
        relay::mihono_status(),
    );
    let Outcome::Accepted {
        ws,
        device_id,
        new_token,
    } = outcome
    else {
        panic!("must be accepted")
    };
    assert_eq!(
        (device_id.as_str(), new_token.as_deref()),
        ("dev-1", Some("tok-1"))
    );
    let reason = session::run(
        ws,
        Arc::new(FakeGame {
            seq: AtomicU64::new(1),
        }),
    );
    server.join().unwrap();
    assert!(
        reason.contains("closed") || reason.contains("connection lost"),
        "{reason}"
    );
    relay::reset_for_test();
}

#[test]
fn rejected_identity_is_reported() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = accept(stream).unwrap();
        read_json(&mut ws);
        send(
            &mut ws,
            json!({"v":1,"id":1,"type":"result","ok":false,"error":{"code":"steam_mismatch","message":"different Steam ID"}}),
        );
        let _ = ws.read();
    });
    let ws = handshake::connect(&format!("ws://127.0.0.1:{port}/")).unwrap();
    match handshake::hello(ws, 1, Credential::Token("t"), json!({})) {
        Outcome::Rejected { code, .. } => assert_eq!(code, "steam_mismatch"),
        _ => panic!("must be refused"),
    }
    server.join().unwrap();
}

#[test]
fn live_race_info_then_clock_while_watching() {
    let _g = crate::link::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    relay::reset_for_test();
    crate::link::race_live::set_latest_for_test(42, &json!({ "numRaceHorses": 9 }));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = accept(stream).unwrap();
        read_json(&mut ws);
        send(
            &mut ws,
            json!({"v":1,"id":1,"type":"result","ok":true,"data":{"device_id":"dev-1"}}),
        );

        let info = read_until(&mut ws, |v| v["event"] == "race_info");
        assert_eq!(info["data"]["race_id"], 42);
        assert_eq!(info["data"]["encoding"], "gzip+base64");

        send(
            &mut ws,
            json!({"v":1,"id":2,"type":"watch_start","payload":{"interval_ms":0}}),
        );
        let clock = read_until(&mut ws, |v| v["event"] == "race_clock");
        assert_eq!(clock["data"]["race_id"], 42);
        assert_eq!(clock["data"]["time"], 12.5);
        ws.close(None).unwrap();
        let _ = ws.flush();
    });
    let ws = handshake::connect(&format!("ws://127.0.0.1:{port}/ws/device")).unwrap();
    let Outcome::Accepted { ws, .. } =
        handshake::hello(ws, 76561198000000001, Credential::Token("t"), json!({}))
    else {
        panic!("must be accepted")
    };
    session::run(ws, Arc::new(RaceGame));
    server.join().unwrap();
    relay::reset_for_test();
}

#[test]
fn live_race_is_sent_only_on_a_race_screen_and_ends_when_leaving() {
    let _g = crate::link::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    relay::reset_for_test();
    crate::link::race_live::set_latest_for_test(77, &json!({ "numRaceHorses": 9 }));
    let phase = Arc::new(std::sync::atomic::AtomicU8::new(HOME));
    let flag = phase.clone();

    fn none_until_pong(ws: &mut ServerWs, id: u64, event: &str, why: &str) {
        send(ws, json!({"v":1,"id":id,"type":"ping"}));
        loop {
            let v = read_json(ws);
            assert_ne!(v["event"], event, "{why}");
            if v["id"] == id {
                break;
            }
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = accept(stream).unwrap();
        read_json(&mut ws);
        send(
            &mut ws,
            json!({"v":1,"id":1,"type":"result","ok":true,"data":{"device_id":"dev-1"}}),
        );

        none_until_pong(
            &mut ws,
            2,
            "race_info",
            "no live race outside a Race screen",
        );
        flag.store(RACE, Ordering::Relaxed);
        assert_eq!(
            read_until(&mut ws, |v| v["event"] == "race_info")["data"]["race_id"],
            77
        );

        flag.store(LOADING, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(1500));
        none_until_pong(
            &mut ws,
            3,
            "race_end",
            "loading between Paddock and the race keeps the race",
        );
        flag.store(RACE, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(1200));
        none_until_pong(
            &mut ws,
            4,
            "race_info",
            "back on the Race screen: the race is not sent twice",
        );
        flag.store(HOME, Ordering::Relaxed);

        crate::link::race_live::set_latest_for_test(78, &json!({ "numRaceHorses": 9 }));
        assert_eq!(
            read_until(&mut ws, |v| v["event"] == "race_end")["data"]["race_id"],
            77
        );
        flag.store(RACE, Ordering::Relaxed);
        assert_eq!(
            read_until(&mut ws, |v| v["event"] == "race_info")["data"]["race_id"],
            78
        );
        ws.close(None).unwrap();
        let _ = ws.flush();
    });
    let ws = handshake::connect(&format!("ws://127.0.0.1:{port}/ws/device")).unwrap();
    let Outcome::Accepted { ws, .. } =
        handshake::hello(ws, 76561198000000001, Credential::Token("t"), json!({}))
    else {
        panic!("must be accepted")
    };
    session::run(ws, Arc::new(LeavingRaceGame { phase }));
    server.join().unwrap();
    assert_eq!(
        crate::link::race_live::latest().map(|(id, _)| id),
        Some(78),
        "the newer race survived the end of race 77"
    );
    relay::reset_for_test();
}

#[test]
fn overlay_shows_only_the_host_of_the_control_url() {
    assert_eq!(
        super::url_host("wss://ctl.example.com:8443/agnes/ws?x=1").as_deref(),
        Some("ctl.example.com:8443")
    );
    assert_eq!(super::url_host("ws://user:pw@host.local/ws").as_deref(), Some("host.local"));
    assert_eq!(super::url_host("").as_deref(), None);
}
