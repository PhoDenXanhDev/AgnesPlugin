use super::{build_guest_veteran_entries, normalize_field_name};
use serde_json::json;

#[test]
fn normalizes_race_backing_fields_and_private_names() {
    assert_eq!(
        normalize_field_name("<RaceHorse>k__BackingField"),
        "raceHorse"
    );
    assert_eq!(normalize_field_name("_raceMaster"), "raceMaster");
    assert_eq!(normalize_field_name("FinishOrder"), "finishOrder");
}

#[test]
fn adds_friend_names_and_rental_type_to_guest_veterans() {
    let response = json!({
        "data": {
            "succession_trained_chara_data": {
                "summary_user_info_array": [
                    { "viewer_id": 101, "name": "Friend A" }
                ],
                "succession_trained_chara_array": [
                    {
                        "viewer_id": 101,
                        "card_id": 1001,
                        "nested": { "owner_viewer_id": 101 }
                    }
                ]
            },
            "event_succession_trained_chara_data": {
                "summary_user_info_array": [
                    { "viewer_id": 202, "name": "Friend B" }
                ],
                "succession_trained_chara_array": [
                    { "viewer_id": 0, "owner_viewer_id": 202, "card_id": 1002 }
                ]
            }
        }
    });

    let entries = build_guest_veteran_entries(&response).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["player_name"], "Friend A");
    assert_eq!(entries[0]["rental_type"], "rental");
    assert_eq!(entries[0]["viewer_id"], 101);
    assert_eq!(entries[0]["card_id"], 1001);
    assert!(entries[0].get("owner_viewer_id").is_none());
    assert!(entries[0]["nested"].get("owner_viewer_id").is_none());
    assert_eq!(entries[1]["player_name"], "Friend B");
    assert_eq!(entries[1]["rental_type"], "event_rental");
    assert_eq!(entries[1]["viewer_id"], 202);
    assert!(entries[1].get("owner_viewer_id").is_none());
}
