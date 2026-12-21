use super::*;

#[test]
fn lock_rules() {
    let none = json!({});
    let dialog = json!({ "dialog_response": true });
    assert!(!locked(RunState::Idle, &none));
    assert!(locked(RunState::Running, &none));
    assert!(locked(RunState::Running, &dialog));
    assert!(locked(RunState::Paused, &none));
    assert!(!locked(RunState::Paused, &dialog));
}

#[test]
fn capture_rate() {
    let ms = |v: Value| snapshot_every(&v).map(|d| d.as_millis() as u64);
    assert_eq!(ms(Value::Null), Some(1500), "default 1.5 s");
    assert_eq!(
        ms(json!({ "interval_ms": 0 })),
        None,
        "0 = only on UI change"
    );
    assert_eq!(ms(json!({ "interval_ms": 100 })), Some(500));
    assert_eq!(ms(json!({ "interval_ms": 60_000 })), Some(10_000));
    assert_eq!(ms(json!({ "interval_ms": 3000 })), Some(3000));
    assert_eq!(ms(json!({ "interval_ms": "fast" })), Some(1500));
}
