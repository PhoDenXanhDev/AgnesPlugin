use super::*;
use std::sync::mpsc::sync_channel;

fn parse(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

#[test]
fn relay_roundtrip_lock_and_disconnect() {
    let _g = crate::link::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    reset_for_test();
    let (ctl_tx, ctl_rx) = sync_channel(16);
    set_control(Some(ctl_tx));

    assert!(forward_to_mihono(1, json!({"type": "status"})).is_err());

    let (m_tx, m_rx) = sync_channel(16);
    register_mihono(7, m_tx, json!({"version": "x"}));
    assert_eq!(parse(m_rx.recv().unwrap())["data"]["connected"], true);
    assert_eq!(parse(ctl_rx.recv().unwrap())["event"], "mihono_status");

    forward_to_mihono(5, json!({"type": "status"})).unwrap();
    let cmd = parse(m_rx.recv().unwrap());
    assert_eq!(cmd["event"], "mihono_command");
    let cid = cmd["data"]["cid"].as_u64().unwrap();

    assert!(mihono_reply(8, &json!({"cid": cid, "reply": {}})).is_err());
    mihono_reply(7, &json!({"cid": cid, "reply": {"ok": true}})).unwrap();
    let res = parse(ctl_rx.recv().unwrap());
    assert_eq!(
        (res["id"].as_u64(), res["data"]["ok"].as_bool()),
        (Some(5), Some(true))
    );

    mihono_report(
        7,
        &json!({"status": {"run_state": "running"}, "events": []}),
    )
    .unwrap();
    assert_eq!(run_state(), RunState::Running);
    assert_eq!(parse(ctl_rx.recv().unwrap())["event"], "mihono_event");

    forward_to_mihono(9, json!({"type": "stop"})).unwrap();
    unregister_mihono(7);
    let err = parse(ctl_rx.recv().unwrap());
    assert_eq!(
        (err["id"].as_u64(), err["ok"].as_bool()),
        (Some(9), Some(false))
    );
    assert_eq!(run_state(), RunState::Idle);
    reset_for_test();
}

#[test]
fn overlay_calls_are_local_and_control_cannot_use_accounts() {
    let _g = crate::link::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    reset_for_test();
    let (ctl_tx, ctl_rx) = sync_channel(16);
    set_control(Some(ctl_tx));
    let (m_tx, m_rx) = sync_channel(16);
    register_mihono(7, m_tx, json!({}));
    let _ = m_rx.recv();
    let _ = ctl_rx.recv();

    assert!(forward_to_mihono(1, json!({"type": "accounts_state"})).is_err());
    forward_to_mihono(2, json!({"type": "status", "origin": "overlay"})).unwrap();
    let cmd = parse(m_rx.recv().unwrap());
    assert!(cmd["data"]["command"].get("origin").is_none());

    let rx = call_mihono_local(json!({"type": "accounts_state"})).unwrap();
    let cmd = parse(m_rx.recv().unwrap());
    assert_eq!(cmd["data"]["command"]["origin"], "overlay");
    let cid = cmd["data"]["cid"].as_u64().unwrap();
    mihono_reply(7, &json!({"cid": cid, "reply": {"ok": true, "data": 1}})).unwrap();
    assert_eq!(rx.recv().unwrap()["data"], 1);
    assert!(ctl_rx.try_recv().is_err());

    let rx = call_mihono_local(json!({"type": "accounts_state"})).unwrap();
    unregister_mihono(7);
    assert_eq!(rx.recv().unwrap()["ok"], false);
    reset_for_test();
}
