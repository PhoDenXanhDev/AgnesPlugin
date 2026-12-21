use super::*;

#[test]
fn resource_point_reports_null_until_seen_and_its_age() {
    let p = VfsPoint {
        point: 42,
        time: "12:34".into(),
    };
    let unseen = point_json(&p, 0, 10_000);
    assert!(
        unseen["point"].is_null(),
        "never drawn this session ⇒ unknown, not 0"
    );
    assert!(unseen["age_ms"].is_null());
    let seen = point_json(&p, 7_000, 10_000);
    assert_eq!(seen["point"], 42);
    assert_eq!(seen["time"], "12:34");
    assert_eq!(seen["age_ms"], 3_000);
}
