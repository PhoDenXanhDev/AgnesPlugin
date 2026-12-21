use super::*;

#[test]
fn setting_applies_only_when_a_scene_change_starts() {
    assert!(!latch(false, true, false, false));
    assert!(latch(true, false, false, false));

    assert!(latch(false, true, true, false));
    assert!(!latch(true, false, true, false));

    assert!(!latch(false, true, true, true));
}
