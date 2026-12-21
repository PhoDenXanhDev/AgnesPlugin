use super::*;

fn summary() -> DialogTraceSummary {
    DialogTraceSummary {
        id: 0,
        source: "PushDialog",
        captured_ms: 1,
        title: "t".into(),
        text: "x".into(),
        contents_class: None,
        buttons: Vec::new(),
        node_count: 1,
        truncated: false,
        approx_bytes: 0,
        action: None,
        open: false,
    }
}

#[test]
fn action_kind_parses_known_values_only() {
    assert_eq!(ActionKind::parse("click", None), Some(ActionKind::Click));
    assert_eq!(ActionKind::parse("toggle", None), Some(ActionKind::Toggle));
    assert_eq!(ActionKind::parse("drag", None), None);
    assert_eq!(
        ActionKind::parse("set_text", Some(&json!("abc"))),
        Some(ActionKind::SetText("abc".into()))
    );
    assert_eq!(ActionKind::parse("set_text", Some(&json!(5))), None);
    assert_eq!(
        ActionKind::parse("set_text", Some(&json!("x".repeat(1001)))),
        None
    );
    assert_eq!(
        ActionKind::parse("set_value", Some(&json!(0.5))),
        Some(ActionKind::SetValue(0.5))
    );
    assert_eq!(ActionKind::parse("set_value", None), None);
}

#[test]
#[cfg(feature = "debug-api")]
fn action_rejects_bad_paths_before_touching_game() {
    assert!(dialog_trace_action(1, vec![], vec![], ActionKind::Click).is_err());
    assert!(dialog_trace_action(1, vec![0, 1], vec!["a".into()], ActionKind::Click).is_err());

    assert!(
        dialog_trace_action(999_999, vec![0], vec!["a".into()], ActionKind::Click).is_err()
    );
}

#[test]
fn store_caps_and_deletes() {
    let mut s = Store::default();
    for _ in 0..(MAX_RECORDS + 5) {
        s.push(summary(), json!({ "tree": {} }), 0, 0);
    }
    assert_eq!(s.records.len(), MAX_RECORDS);
    assert_eq!(s.stats.dropped_old, 5);
    let first = s.records[0].summary.id;
    assert_eq!(first, 6);
    assert!(s.records[0].json.contains("\"id\":6"));
    s.records.retain(|r| r.summary.id != first);
    assert_eq!(s.records.len(), MAX_RECORDS - 1);
}

#[test]
fn texts_skip_inactive_branches() {
    let tree = json!({
        "active": true,
        "components": [{ "text": " Hello " }],
        "children": [
            { "active": false, "components": [{ "text": "hidden" }] },
            { "active": true, "components": [{ "text": "World" }, { "text": "" }] }
        ]
    });
    let mut out = Vec::new();
    collect_texts(&tree, &mut out);
    assert_eq!(out, vec!["Hello", "World"]);
}

#[test]
fn button_texts_are_separated_from_content() {
    let tree = json!({
        "active": true,
        "components": [{ "text": "Body" }],
        "children": [
            { "name": "InputBlock", "active": true,
              "components": [{ "type": "Gallop.ButtonCommon", "interactable": true }] },
            { "name": "Name", "active": true,
              "components": [{ "type": "Gallop.InputFieldCommon", "interactable": true, "text": "Agnes" }] },
            { "name": "BtnOk", "active": true,
              "components": [{ "type": "Gallop.ButtonCommon", "interactable": true }],
              "children": [{ "active": true, "components": [{ "text": "OK" }] }] },
            { "name": "BtnNo", "active": true,
              "components": [{ "type": "Gallop.ButtonCommon", "interactable": false }] }
        ]
    });
    let (mut texts, mut buttons) = (Vec::new(), Vec::new());
    collect_parts(&tree, &mut texts, &mut buttons);
    assert_eq!(texts, vec!["Body"]);
    assert_eq!(buttons, vec!["[input] Agnes", "OK", "BtnNo (locked)"]);
}

#[test]
fn truncate_counts_chars() {
    assert_eq!(truncate("ウマ娘です", 3), "ウマ娘…");
    assert_eq!(truncate("ab", 3), "ab");
}
