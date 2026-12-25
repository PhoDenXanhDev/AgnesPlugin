use super::*;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn vclose(a: Vec3, b: Vec3) -> bool {
    close(a.x, b.x) && close(a.y, b.y) && close(a.z, b.z)
}

#[test]
fn yaw_pitch_round_trip() {
    for (yaw, pitch) in [(0.0, 0.0), (90.0, 0.0), (-45.0, 30.0), (170.0, -60.0)] {
        let (y, p) = yaw_pitch_of(quat_from_yaw_pitch(yaw, pitch));
        assert!(close(y, yaw), "{yaw} {pitch} -> {y}");
        assert!(close(p, pitch), "{yaw} {pitch} -> {p}");
    }
    let f = forward_of(Quat::default());
    assert!(vclose(f, Vec3::new(0.0, 0.0, 1.0)));
}

#[test]
fn quaternion_product_and_rotation_match_euler() {
    let q = quat_from_yaw_pitch(90.0, 0.0);

    assert!(vclose(q.rotate(Vec3::new(0.0, 0.0, 1.0)), Vec3::new(1.0, 0.0, 0.0)));

    let a = quat_from_yaw_pitch(30.0, 0.0).mul(quat_from_yaw_pitch(0.0, 20.0));
    let b = quat_from_yaw_pitch(30.0, 20.0);
    assert!(vclose(forward_of(a), forward_of(b)));
    assert!(vclose(a.rotate(Vec3::new(0.0, 0.0, 1.0)), forward_of(b)));
}

#[test]
fn step_moves_along_view_and_clamps_pitch() {
    let mut pose = Pose { pos: Vec3::default(), yaw: 90.0, pitch: 0.0 };
    pose.step(Input { forward: 1.0, ..Default::default() }, 1.0 / 10.0, 2.0, 90.0, 4.0);
    assert!(close(pose.pos.x, 0.2) && close(pose.pos.z, 0.0));
    pose.step(Input { up: 1.0, fast: true, ..Default::default() }, 0.05, 2.0, 90.0, 4.0);
    assert!(close(pose.pos.y, 0.4));
    let mut pose = Pose::default();
    for _ in 0..100 {
        pose.step(Input { pitch: 1.0, ..Default::default() }, 0.1, 1.0, 360.0, 4.0);
    }
    assert!(close(pose.pitch, 89.0));
}

#[test]
fn head_offset_follows_head_rotation() {
    let head = quat_from_yaw_pitch(90.0, 0.0);
    let off = HeadOffset { pos: Vec3::new(0.0, 0.0, 0.1), ..Default::default() };
    let (pos, rot) = off.apply(Vec3::new(1.0, 1.5, 0.0), head, false, 0.0);
    assert!(vclose(pos, Vec3::new(1.1, 1.5, 0.0)));
    assert!(vclose(forward_of(rot), Vec3::new(1.0, 0.0, 0.0)));

    let (_, rot) = HeadOffset::default().apply(Vec3::default(), head, true, 0.0);
    assert!(vclose(forward_of(rot), Vec3::new(-1.0, 0.0, 0.0)));

    let turned = HeadOffset { yaw: 90.0, ..Default::default() };
    let (_, rot) = turned.apply(Vec3::default(), Quat::default(), false, 0.0);
    assert!(vclose(forward_of(rot), Vec3::new(1.0, 0.0, 0.0)));

    let (pos, _) = turned.apply(Vec3::default(), head, false, 0.12);
    assert!(vclose(pos, Vec3::new(0.12, 0.0, 0.0)));
}

#[test]
fn camera_settings_parse_defaults_completeness_and_old_flat_form() {
    let (s, complete) = CameraSettings::parse(&serde_json::json!({}));
    assert_eq!(s, CameraSettings::default());
    assert!(!complete);

    let mut want = CameraSettings::default();
    want.common.fov = Some(45.0);
    want.first_person.head_offset = Vec3::new(0.0, 0.05, 0.1);
    want.free.fast_multiplier = 6.0;
    let (s, complete) = CameraSettings::parse(&serde_json::to_value(&want).unwrap());
    assert_eq!(s, want);
    assert!(complete);
    let (s, complete) = CameraSettings::parse(&serde_json::to_value(CameraSettings::default()).unwrap());
    assert_eq!(s.common.fov, None);
    assert!(complete);

    let (s, complete) = CameraSettings::parse(&serde_json::json!({"common": {"auto_in_race": true}, "free": {}, "first_person": {}}));
    assert!(s.common.auto_in_race && s.first_person.hide_head && !complete);

    let (s, complete) = CameraSettings::parse(&serde_json::json!({
        "race_first_person": true, "auto_in_race": true, "hide_head": false, "face_offset": 0.2,
        "flip": true, "move_speed": 3.0, "look_speed": 120.0
    }));
    assert!(!complete);
    assert!(s.common.auto_in_race && s.first_person.in_every_race && !s.first_person.hide_head && s.first_person.flip);
    assert_eq!((s.free.move_speed, s.free.turn_speed, s.first_person.face_offset), (3.0, 120.0, 0.2));

    let (s, _) = CameraSettings::parse(&serde_json::json!({"first_person": {"hide_head": "no"}}));
    assert_eq!(s, CameraSettings::default());
}

#[test]
fn game_fov_too_narrow_falls_back() {
    assert_eq!(sane_game_fov(1.2), 60.0);
    assert_eq!(sane_game_fov(f32::NAN), 60.0);
    assert_eq!(sane_game_fov(33.0), 33.0);
    assert_eq!(sane_game_fov(170.0), FOV_MAX);
}

#[test]
fn race_transitions_follow_saved_settings() {
    let a = race_transition(false, true, true, true, false, false, false);
    assert_eq!(a, RaceActions { turn_on: true, turn_off: false, first_person: true });

    let a = race_transition(false, true, true, false, true, false, false);
    assert_eq!(a, RaceActions { turn_on: false, turn_off: false, first_person: true });

    assert_eq!(race_transition(false, true, true, false, false, false, false), RaceActions::default());

    assert_eq!(race_transition(true, true, true, true, true, true, false), RaceActions::default());

    assert!(race_transition(true, false, true, true, true, true, false).turn_off);
    assert!(!race_transition(true, false, true, true, true, false, false).turn_off);

    assert!(race_transition(true, false, true, false, true, false, true).turn_off);
    assert!(!race_transition(true, false, true, false, false, false, true).turn_off);
}

#[test]
fn without_a_free_mode_only_first_person_moves_the_camera() {
    assert!(mode_allowed(Mode::Free, true));
    assert!(mode_allowed(Mode::FirstPerson, true));
    assert!(!mode_allowed(Mode::Free, false));
    assert!(mode_allowed(Mode::FirstPerson, false));
}

#[test]
fn race_runs_from_gate_in_until_result_board() {
    for s in [2, 3, 4, 5] {
        assert!(race_running(true, RaceState::At(s)), "{s}");
    }
    for s in [-1, 0, 1, 6, 7, 8, 9] {
        assert!(!race_running(true, RaceState::At(s)), "{s}");
    }
    assert!(!race_running(false, RaceState::At(4)));
}

#[test]
fn a_race_that_is_still_loading_is_not_running() {
    assert!(!race_running(true, RaceState::NotReady));
    assert!(race_running(true, RaceState::Unreadable));
    assert!(!race_running(false, RaceState::Unreadable));
}

#[test]
fn fov_steps_and_clamps() {
    assert!(close(step_fov(60.0, 1.0, 0.1), 63.0));
    assert!(close(step_fov(6.0, -1.0, 0.1), FOV_MIN));
    assert!(close(step_fov(119.0, 1.0, 0.1), FOV_MAX));
}

#[test]
fn control_keys_skip_shift_and_toggle() {
    for vk in [b'W' as u16, VK_RIGHT, VK_RCONTROL, KEY_MODE, KEY_FOV_WIDE, VK_OEM_4, VK_OEM_6] {
        assert!(is_control_key(vk), "{vk}");
    }
    assert!(!is_control_key(VK_SHIFT) && !is_control_key(TOGGLE_KEY) && !is_control_key(b'G' as u16));
}
