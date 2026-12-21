use super::*;

#[test]
fn effect_summarizes_dialog_and_screen() {
    let events = vec![
        json!({ "ms": 1100, "kind": "dialog_close", "detail": { "id": 1, "title": "Confirm" } }),
        json!({ "ms": 1600, "kind": "loading_start", "detail": {} }),
        json!({ "ms": 2100, "kind": "screen", "detail": { "from": "Home", "to": "SingleMode" } }),
    ];
    let e = build_effect(
        &events,
        1000,
        2100,
        Some(vec!["single_mode/start".into()]),
        None,
    );
    let s: Vec<&str> = e["summary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(
        s,
        [
            "Closed popup \"Confirm\"",
            "Loading",
            "Screen: Home → SingleMode",
            "API: single_mode/start"
        ]
    );
    assert_eq!(e["settle_ms"], 1100);
    assert_eq!(e["events"][0]["after_ms"], 100);
}

#[test]
fn effect_without_changes_says_so() {
    let e = build_effect(&[], 1000, 1000, None, None);
    assert_eq!(e["summary"].as_array().unwrap().len(), 1);
    assert!(e["api"].is_null());
}
