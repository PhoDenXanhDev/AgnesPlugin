use super::*;

#[test]
fn mask_keeps_last_three() {
    assert_eq!(mask("123456789012"), "*********012");
    assert_eq!(mask(""), "");
}

#[test]
fn reply_errors_and_switch_result_are_reported() {
    let mut tab = Tab::default();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    tab.pending = Some(("accounts_unlock".into(), rx, Instant::now()));
    tx.send(json!({ "ok": false, "error": "Wrong passphrase." })).unwrap();
    tab.poll();
    assert!(!tab.busy());
    assert_eq!(tab.message, Some((false, "Wrong passphrase.".into())));

    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    tab.pending = Some(("accounts_switch".into(), rx, Instant::now()));
    tx.send(json!({ "ok": true, "data": { "switched": true, "label": "Alt" } })).unwrap();
    tab.poll();
    assert!(tab.message.as_ref().is_some_and(|m| m.0 && m.1.contains("Alt")));
    assert!(tab.fetched.is_none());

    let (tx, rx) = std::sync::mpsc::sync_channel::<Value>(1);
    tab.pending = Some(("accounts_state".into(), rx, Instant::now()));
    drop(tx);
    tab.poll();
    assert_eq!(tab.message, Some((false, "Mihono disconnected.".into())));
}
