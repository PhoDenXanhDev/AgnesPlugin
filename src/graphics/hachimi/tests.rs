use super::*;

#[test]
fn untouched_options_lock_nothing() {
    let cfg = HachimiGraphics::parse(
        r#"{"render_scale":1.0,"msaa":"Disabled","aniso_level":"Default","graphics_quality":"Default","target_fps":140}"#,
    )
    .unwrap();
    assert!(cfg.found);
    assert_eq!(cfg.target_fps, Some(140));
    for knob in super::super::knobs::KNOBS {
        assert_eq!(cfg.lock_reason(knob.id), None, "{}", knob.id);
    }
    assert!(cfg.notes().is_empty());
}

#[test]
fn missing_keys_mean_hachimi_defaults() {
    let cfg = HachimiGraphics::parse("{}").unwrap();
    assert_eq!(cfg.lock_reason("urp_msaa"), None);
    assert_eq!(cfg.lock_reason("resolution_3d"), None);
    assert_eq!(cfg.vsync_count, None);
}

#[test]
fn options_set_in_hachimi_lock_the_matching_rows() {
    let cfg = HachimiGraphics::parse(
        r#"{"render_scale":0.8,"msaa":"_4x","aniso_level":"_16x","graphics_quality":"ToonFull"}"#,
    )
    .unwrap();
    assert_eq!(
        cfg.lock_reason("urp_msaa").as_deref(),
        Some("Hachimi msaa = 4x")
    );
    assert!(cfg.lock_reason("game_msaa").is_some());
    assert_eq!(
        cfg.lock_reason("resolution_3d").as_deref(),
        Some("Hachimi render_scale = 0.8")
    );
    assert_eq!(
        cfg.lock_reason("anisotropic").as_deref(),
        Some("Hachimi aniso_level = 16x")
    );
    assert_eq!(cfg.lock_reason("urp_render_scale"), None);
    assert_eq!(cfg.lock_reason("fx_bloom"), None);
    assert_eq!(cfg.notes().len(), 1);
}

#[test]
fn free_camera_flag_and_hotkeys_are_read() {
    let cfg = HachimiGraphics::parse(
        r#"{"free_camera":{"enabled":true},"menu_open_key":39,"race_playback_key":80,"hide_ingame_ui_hotkey_bind":0}"#,
    )
    .unwrap();
    assert!(cfg.free_camera_enabled);
    assert_eq!(cfg.hotkeys, vec![("menu_open_key".to_owned(), 39), ("race_playback_key".to_owned(), 80)]);
    assert!(!HachimiGraphics::parse("{}").unwrap().free_camera_enabled);
}

#[test]
fn broken_file_is_not_parsed() {
    assert!(HachimiGraphics::parse("{not json").is_none());
}
