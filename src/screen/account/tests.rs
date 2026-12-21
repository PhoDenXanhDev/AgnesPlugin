use super::*;

#[test]
fn to_seconds_accepts_seconds_and_millis() {
    assert_eq!(to_seconds(1_765_000_000), 1_765_000_000);
    assert_eq!(to_seconds(1_765_000_000_123), 1_765_000_000);
}

#[test]
fn tp_cost_halved_matches_by_name() {
    assert!(tp_cost_halved(&json!({ "name": "Career TP Cost Halved!" })));
    assert!(!tp_cost_halved(&json!({ "name": "Friend Point Bonus" })));
}
