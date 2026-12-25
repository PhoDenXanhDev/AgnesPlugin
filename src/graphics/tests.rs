use super::*;

#[test]
fn hollow_waits_only_while_first_person_runs() {
    assert!(hollow_wanted(true, false));
    assert!(!hollow_wanted(true, true));
    assert!(!hollow_wanted(false, false));
    assert!(!hollow_wanted(false, true));
}

#[test]
fn status_follows_the_last_read() {
    let v = Some(Value::Float(0.5));
    assert_eq!(row_status(true, ReadState::Ok, v, v, None), Status::Locked);
    assert_eq!(
        row_status(false, ReadState::Unknown, None, None, None),
        Status::Unknown
    );
    assert_eq!(
        row_status(false, ReadState::Unknown, None, v, None),
        Status::Pending
    );
    assert_eq!(
        row_status(false, ReadState::Missing, None, v, None),
        Status::Missing
    );
    assert_eq!(
        row_status(false, ReadState::NoInstance, None, v, None),
        Status::NoInstance
    );
    assert_eq!(
        row_status(false, ReadState::Ok, v, None, None),
        Status::Game
    );
    assert_eq!(
        row_status(false, ReadState::Ok, v, v, None),
        Status::Applied
    );
    let game = Some(Value::Float(1.0));
    assert_eq!(row_status(false, ReadState::Ok, game, v, v), Status::Failed);

    assert_eq!(
        row_status(false, ReadState::Ok, game, Some(Value::Float(0.6)), v),
        Status::Pending
    );
}

#[test]
fn file_round_trips_and_skips_bad_entries() {
    let mut overrides = HashMap::new();
    overrides.insert("resolution_3d", Value::Float(0.6));
    overrides.insert("fx_bloom", Value::Bool(false));
    overrides.insert("urp_msaa", Value::Int(1));
    let data = FileData { overrides: overrides.clone(), low_when_unfocused: true, low_render: true, keep_portraits: false, hollow_models: true, skip_textures: true, target_fps: 120 };
    let json = file_json(&data);
    assert!(json.get("version").is_none());
    assert_eq!(parse_section(&json), Some(data));

    let old = serde_json::json!({ "version": 1, "overrides": {} }).to_string();
    assert_eq!(parse_file(&old).map(|d| d.low_when_unfocused), Some(false));
    assert_eq!(parse_file(&old).map(|d| (d.low_render, d.keep_portraits, d.hollow_models)), Some((false, true, false)));
    assert_eq!(parse_file(&old).map(|d| d.skip_textures), Some(false));
    assert_eq!(parse_file(&old).map(|d| d.target_fps), Some(frame_rate::GAME));

    let parsed = parse_file(
        r#"{"version":1,"overrides":{"fx_bloom":false,"unknown":1,"urp_msaa":3,"lod_bias":"x"}}"#,
    )
    .unwrap()
    .overrides;
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed.get("fx_bloom"), Some(&Value::Bool(false)));
    assert_eq!(parse_file("[]"), None);
    assert_eq!(parse_file("{broken"), None);
}

#[test]
fn low_mode_needs_the_switch_and_three_seconds_unfocused() {
    let s = |n| Some(Duration::from_secs(n));
    assert!(!low_should_be_active(false, s(60)));
    assert!(!low_should_be_active(true, None));
    assert!(!low_should_be_active(true, Some(Duration::from_millis(2999))));
    assert!(low_should_be_active(true, s(3)));
}

#[test]
fn low_mode_overrides_wanted_except_locked_rows_and_gives_back_on_focus() {
    let mut s = Shared::new();
    let scale = knobs::by_id("resolution_3d").unwrap();
    let bloom = knobs::by_id("fx_bloom").unwrap();
    s.overrides.insert(scale.id, Value::Float(0.8));
    assert_eq!(s.wanted(scale), Some(Value::Float(0.8)));
    assert_eq!(s.wanted(bloom), None);
    s.low_active = true;

    assert_eq!(s.wanted(scale), Some(Value::Float(0.8)));
    assert_eq!(s.wanted(bloom), Some(Value::Bool(false)));
    for id in ["game_msaa", "max_lod"] {
        assert_eq!(s.wanted(knobs::by_id(id).unwrap()), None, "{id}");
    }
    assert_eq!(s.wanted(knobs::by_id("lod_bias").unwrap()), Some(Value::Float(0.1)));

    s.low_active = false;
    assert_eq!(s.wanted(scale), Some(Value::Float(0.8)));
    assert_eq!(s.wanted(bloom), None);
}
