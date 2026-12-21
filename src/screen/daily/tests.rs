use super::*;

#[test]
fn mission_state_names() {
    assert_eq!(state_name(0), "not_clear");
    assert_eq!(state_name(1), "clear");
    assert_eq!(state_name(2), "got_reward");
    assert_eq!(state_name(7), "unknown");
}
