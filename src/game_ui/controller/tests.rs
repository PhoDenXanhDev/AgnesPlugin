use super::*;

#[test]
fn region_matches_across_nested_canvases() {
    let path = "MainCanvas/View/Step(Clone)/NextButton";
    let suffix = format!("/{path}");
    let r = json!({ "path": "GameCanvas/Root/MainCanvas/View/Step(Clone)/NextButton", "ip": [0, 0, 5, 1, 0, 3] });
    assert!(region_matches(&r, path, &suffix, &[5, 1, 0, 3]));
    assert!(!region_matches(&r, path, &suffix, &[5, 1, 0, 4]));
    let other = json!({ "path": "GameCanvas/Root/XMainCanvas/View/Step(Clone)/NextButton", "ip": [0, 0, 5, 1, 0, 3] });
    assert!(!region_matches(&other, path, &suffix, &[5, 1, 0, 3]));
    let same = json!({ "path": path, "ip": [5, 1, 0, 3] });
    assert!(region_matches(&same, path, &suffix, &[5, 1, 0, 3]));
}

#[test]
fn field_path_parses_steps_and_indexes() {
    let steps = parse_field_path("_dialogCommon._currentDialogObj._rightButton").unwrap();
    assert_eq!(steps.len(), 3);
    assert_eq!(
        steps[2],
        FieldStep {
            name: "_rightButton".into(),
            index: None
        }
    );
    let steps = parse_field_path("_toggleGroupCommon._toggleArray[1]").unwrap();
    assert_eq!(
        steps[1],
        FieldStep {
            name: "_toggleArray".into(),
            index: Some(1)
        }
    );
    assert!(parse_field_path("<Next>k__BackingField").is_ok());
}

#[test]
fn field_path_rejects_bad_input() {
    for bad in [
        "",
        "a..b",
        "a[",
        "a[x]",
        "a[1",
        "a b",
        "a[-1]",
        "a;b",
        "a.b.c.d.e.f.g.h.i",
    ] {
        assert!(parse_field_path(bad).is_err(), "{bad}");
    }
}

#[test]
fn field_select_parses_and_rejects_bad_input() {
    assert!(parse_field_select(None).unwrap().is_none());
    assert!(parse_field_select(Some(&Value::Null)).unwrap().is_none());
    let s = parse_field_select(Some(&json!({"field": "_icon", "getter": "get_ItemId", "equals": 32})))
        .unwrap()
        .unwrap();
    assert_eq!(s.steps, vec![FieldStep { name: "_icon".into(), index: None }]);
    assert_eq!((s.getter.as_str(), s.equals), ("get_ItemId", 32));
    for bad in [
        json!({"getter": "get_ItemId", "equals": 32}),
        json!({"field": "_icon", "equals": 32}),
        json!({"field": "_icon", "getter": "Use", "equals": 32}),
        json!({"field": "_icon", "getter": "get_ItemId()", "equals": 32}),
        json!({"field": "_icon", "getter": "get_ItemId", "equals": "32"}),
        json!({"field": "a..b", "getter": "get_ItemId", "equals": 32}),
    ] {
        assert!(parse_field_select(Some(&bad)).is_err(), "{bad}");
    }
}

#[test]
fn owner_defaults_to_gallop() {
    assert_eq!(
        split_owner("SingleModeStartStepRouteSelect").unwrap(),
        ("Gallop".into(), "SingleModeStartStepRouteSelect".into())
    );
    assert_eq!(
        split_owner("Gallop.DialogCommon").unwrap(),
        ("Gallop".into(), "DialogCommon".into())
    );
    assert_eq!(split_owner("A.B.C").unwrap(), ("A.B".into(), "C".into()));
    for bad in ["", ".X", "X.", "X<int>", "a b"] {
        assert!(split_owner(bad).is_err(), "{bad}");
    }
}

#[test]
fn parses_screen_lines() {
    let lines = vec![
        "Scene: Home (2)".to_string(),
        "View: Home Hub (101)".to_string(),
    ];
    assert_eq!(parse_line(&lines, "Scene: "), Some(("Home".into(), 2)));
    assert_eq!(parse_line(&lines, "View: "), Some(("Home Hub".into(), 101)));
    assert_eq!(parse_line(&lines, "Nested view: "), None);
    assert_eq!(screen_label(&lines), "Home / Home Hub");
}

#[test]
fn normalizes_with_top_left_origin() {
    let canvas = [0.0, 0.0, 16.0, 9.0];
    let r = normalize([8.0, 0.0, 16.0, 4.5], canvas);
    assert_eq!(r, [0.5, 0.5, 0.5, 0.5]);
}

#[test]
fn canvas_aspect_picks_steam_area() {
    assert_eq!(area_for_aspect(0.75).0, "game");
    assert_eq!(area_for_aspect(0.137).0, "left");
    assert_eq!(area_for_aspect(0.89).0, "side");
    assert_eq!(area_for_aspect(1.78).0, "full");

    assert!((AREA_LEFT[2] + AREA_GAME[2] + AREA_SIDE[2] - 1.0).abs() < 1e-9);
    assert!((AREA_GAME[0] + AREA_GAME[2] - AREA_SIDE[0]).abs() < 1e-9);
}

#[test]
fn loading_flags_listed() {
    let l = Loading {
        now_loading: true,
        lock_all_canvas: true,
        ..Default::default()
    };
    assert_eq!(l.active(), vec!["now_loading", "lock_all_canvas"]);
    assert!(Loading::default().active().is_empty());
}

#[test]
fn lone_game_canvas_lock_settles_into_waiting_for_a_tap() {
    let read = |lock_game_canvas: bool, change_view: bool, now: u64| {
        let mut l = Loading {
            lock_game_canvas,
            change_view,
            ..Default::default()
        };
        l.settle_game_lock(now);
        l
    };
    read(false, false, 0);

    let l = read(true, false, 10_000);
    assert_eq!(
        (l.active(), l.game_locked()),
        (vec!["lock_game_canvas"], false)
    );
    let l = read(true, false, 12_999);
    assert_eq!(l.active(), vec!["lock_game_canvas"]);

    let l = read(true, false, 13_000);
    assert!(l.active().is_empty() && l.game_locked());

    let l = read(true, true, 14_000);
    assert_eq!(
        (l.active(), l.game_locked()),
        (vec!["change_view", "lock_game_canvas"], false)
    );
    let l = read(true, false, 15_000);
    assert!(!l.game_locked(), "timer restarted after the view change");
    read(false, false, 16_000);
}

#[test]
fn monitor_emits_events_once() {
    let mut m = Monitor::default();
    m.push("screen", json!({}));
    m.push("toast", json!({ "text": "x" }));
    assert_eq!(m.seq, 2);
    assert_eq!(m.events.len(), 2);
    assert_eq!(m.events[1]["kind"], "toast");
}
