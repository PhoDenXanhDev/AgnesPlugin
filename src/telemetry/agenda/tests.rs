use super::*;

#[test]
fn normalizes_reserved_race_info() {
    let info = json!({
        "default_deck_num": 2,
        "needs_default_confirm": 0,
        "reserved_race_array": [
            { "deck_num": 1, "deck_name": "", "race_array": [] },
            { "deck_num": 2, "deck_name": " Sprint ", "race_array": [
                { "year": 1, "program_id": 1001 }, { "year": 2, "program_id": 2003 }
            ]}
        ]
    });
    let out = normalize_agenda(&info, 4, 100, "test").unwrap();
    assert_eq!(out["scenario_id"], 4);
    assert_eq!(out["default_deck_num"], 2);
    assert_eq!(out["decks"][0]["name"], "Agenda 1");
    assert_eq!(out["decks"][1]["name"], "Sprint");
    assert_eq!(out["decks"][1]["race_count"], 2);
    assert_eq!(out["decks"][1]["races"][1]["program_id"], 2003);
}

#[test]
fn scenario_and_its_source_are_attached() {
    let info = json!({ "default_deck_num": 1, "reserved_race_array": [] });
    let entry = normalize_agenda(&info, 0, 5, "t").unwrap();
    let out = with_scenario(entry, 4, "career_start");
    assert_eq!(out["scenario_id"], 4);
    assert_eq!(out["scenario_source"], "career_start");
    assert_eq!(out["fetched_at"], 5);
}

#[test]
fn rejects_unexpected_shape() {
    assert!(normalize_agenda(&json!({ "x": 1 }), 4, 0, "t").is_none());
    assert!(normalize_agenda(&json!([]), 4, 0, "t").is_none());
}
