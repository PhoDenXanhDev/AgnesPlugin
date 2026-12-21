use super::*;
use flate2::read::GzDecoder;
use std::io::Read;

fn unbase64(s: &str) -> Vec<u8> {
    const T: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for c in s.chars().filter(|c| *c != '=') {
        bits = bits << 6 | T.find(c).unwrap() as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

#[test]
fn base64_matches_rfc4648() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
}

#[test]
fn race_info_round_trips() {
    let race = json!({ "numRaceHorses": 12, "simDataBase64": "x".repeat(5000) });
    let ev = race_info_event(7, &race).unwrap();
    let v: Value = serde_json::from_str(&ev.event).unwrap();
    assert_eq!(v["event"], "race_info");
    assert_eq!(v["data"]["race_id"], 7);
    let mut text = String::new();
    GzDecoder::new(&unbase64(v["data"]["data"].as_str().unwrap())[..])
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), race);
    assert!(
        v["data"]["data"].as_str().unwrap().len() < 1000,
        "compressed"
    );
}

#[test]
fn end_keeps_a_newer_race() {
    let _g = crate::link::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    set_latest_for_test(5, &json!({}));

    let ev: Value = serde_json::from_str(&end(4).unwrap()).unwrap();
    assert_eq!(
        (ev["event"].as_str(), ev["data"]["race_id"].as_u64()),
        (Some("race_end"), Some(4))
    );
    assert_eq!(latest().map(|(id, _)| id), Some(5));
    assert!(end(5).is_some());
    assert!(latest().is_none());
    assert!(end(0).is_none());
}

#[test]
fn race_screen_detection() {
    assert!(in_race_screen(&json!({ "scene": { "name": "Race" } })));
    assert!(in_race_screen(
        &json!({ "scene": { "name": "Race" }, "view": { "name": "Race Main" } })
    ));
    assert!(in_race_screen(
        &json!({ "scene": { "name": "Team Stadium" }, "view": { "name": "Team Stadium Paddock" } })
    ));
    assert!(in_race_screen(
        &json!({ "scene": { "name": "Career" }, "view": { "name": "Career Paddock" } })
    ));
    assert!(!in_race_screen(
        &json!({ "scene": { "name": "Team Stadium" }, "view": { "name": "Team Stadium Race List" } })
    ));
    assert!(!in_race_screen(
        &json!({ "scene": { "name": "Daily Race" }, "view": { "name": "Practice Race Hub" } })
    ));
    assert!(!in_race_screen(
        &json!({ "scene": { "name": "Home" }, "view": { "name": "Training" } })
    ));
    assert!(!in_race_screen(&Value::Null));
    assert!(!screen_known(&json!({ "scene": null, "view": null })));
    assert!(screen_known(&json!({ "scene": { "name": "Home" } })));
    assert_eq!(
        screen_names(&json!({ "scene": { "name": "Race" }, "view": { "name": "Paddock" } })),
        "Race / Paddock"
    );
}
