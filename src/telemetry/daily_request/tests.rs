use super::*;

#[test]
fn mission_index_keeps_only_daily_missions_known_to_master() {
    let list = vec![
        json!({ "mission_id": 100011, "exec_count": 1, "mission_status": 1, "mission_type": 1, "event_id": 0 }),
        json!({ "mission_id": 100010, "exec_count": 0, "mission_status": 0, "mission_type": 1, "event_id": 0 }),
        json!({ "mission_id": 100099, "exec_count": 0, "mission_status": 0, "mission_type": 1, "event_id": 0 }),
        json!({ "mission_id": 301000, "exec_count": 1, "mission_status": 2, "mission_type": 3, "event_id": 0 }),

        json!({ "mission_id": 100012, "exec_count": 0, "mission_status": 0, "mission_type": 13, "event_id": 0 }),
    ];
    let master = vec![
        json!([
            100010,
            10001,
            1,
            2,
            1,
            20,
            1,
            "Win a race in career",
            "Carat"
        ]),
        json!([100011, 20003, 1, 3, 1, 20, 1, "Daily Race"]),
        json!([100012, 60010, 1, 9, 1, 20, 1, null]),
    ];
    let out = daily_from_index(&list, &master);
    let ids: Vec<i64> = out["missions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![100010, 100011]);
    assert_eq!(out["unknown"], 1);
    assert_eq!(
        out["summary"],
        json!({ "not_clear": 1, "clear": 1, "got_reward": 0 })
    );
    let first = &out["missions"][0];
    assert_eq!(first["transition_type"], 10001);
    assert_eq!(first["state_name"], "not_clear");
    assert_eq!(first["progress"], json!([0, 1]));
    assert_eq!(first["name"], "Win a race in career");
    assert_eq!(first["reward"]["name"], "Carat");
    assert_eq!(out["missions"][1]["reward"]["name"], Value::Null);
}

fn legend_row(id: i64, start: i64) -> Value {
    json!([id, start, 1, 1014, 102, 101401, 10, 90, 43, 150, 592001, 10006, 2400, 1, 2, 1,
           "El Condor Pasa", "Japan Cup (Hard)", "Tokyo Racecourse"])
}

#[test]
fn legend_races_merge_master_and_index() {
    let master = [legend_row(10001, 100), legend_row(10002, 100), legend_row(10003, 999)];
    let records = [json!({"daily_legend_race_id": 10001, "is_cleared": 1, "is_played": 1})];
    let races = legend_races(&master, &records, 500);
    assert_eq!(races.len(), 2, "race not open yet is hidden");
    let r = &races[0];
    assert_eq!(r["trainee"]["name"], "El Condor Pasa");
    assert_eq!(r["trainee"]["card_id"], 101401);
    assert_eq!((r["star_pieces"].as_i64(), r["first_clear_carats"].as_i64()), (Some(10), Some(150)));
    assert_eq!((r["played"].as_bool(), r["cleared"].as_bool()), (Some(true), Some(true)));
    assert_eq!((r["track"].as_str(), r["distance"].as_i64()), (Some("Tokyo Racecourse"), Some(2400)));
    assert_eq!((r["ground"].as_str(), r["turn"].as_str()), (Some("turf"), Some("left")));
    assert!(r["course"].is_null());
    assert_eq!(races[1]["played"], false);
}

#[test]
fn legend_args_and_rewards() {
    assert!(LegendRace::from_json(&json!({"daily_legend_race_id": 10001, "trained_chara_id": 5, "running_style": 2})).is_ok());
    assert!(LegendRace::from_json(&json!({"daily_legend_race_id": 10001, "trained_chara_id": 5, "running_style": 5})).is_err());
    assert!(LegendRace::from_json(&json!({"daily_legend_race_id": 10001, "running_style": 1})).is_err());
    let replay = json!({
        "rank": 1,
        "first_clear_reward_array": [{"item_type": 90, "item_id": 43, "item_num": 150}],
        "victory_reward_array": [{"item_type": 102, "item_id": 101901, "item_num": 1}],
        "reward_summary_info": {"add_piece_list": [{"piece_id": 101901, "piece_num": 11}]}
    });
    assert_eq!(legend_rewards(&replay), (11, 150));
}

#[test]
fn only_network_failures_are_retried() {
    assert!(is_network_error("x: network error: timeout", None));
    assert!(is_network_error("x: no result within 30 s", None));
    assert!(is_network_error("", Some(503)));
    assert!(is_network_error("", Some(0)));
    assert!(!is_network_error("", Some(400)));
    assert!(!is_network_error("no game headers captured yet", None));
}

#[test]
fn body_adds_every_common_field_as_variable() {
    let body = body_with(json!({ "round": 5 }));
    assert_eq!(body["round"], 5);
    for name in BODY_VARS {
        assert_eq!(body[*name], json!(format!("<{name}>")));
    }
}

#[test]
fn race_must_be_cleared_and_played() {
    let records = vec![
        json!({ "daily_race_id": 4, "is_cleared": 0, "is_played": 0 }),
        json!({ "daily_race_id": 8, "is_cleared": 0, "is_played": 1 }),
        json!({ "daily_race_id": 7, "is_cleared": 1, "is_played": 1 }),
    ];
    assert!(!race_skippable(&records, 4));
    assert!(!race_skippable(&records, 8));
    assert!(race_skippable(&records, 7));
    assert!(!race_skippable(&records, 1));
}

#[test]
fn race_skip_args_are_checked() {
    let ok =
        json!({ "daily_race_id": 8, "trained_chara_id": 12, "count": 3, "running_style": 2 });
    assert_eq!(RaceSkip::from_json(&ok).unwrap().count, 3);
    for (k, v) in [
        ("daily_race_id", 9),
        ("count", 0),
        ("running_style", 5),
        ("trained_chara_id", 0),
    ] {
        let mut bad = ok.clone();
        bad[k] = json!(v);
        assert!(RaceSkip::from_json(&bad).is_err(), "{k}");
    }
}

#[test]
fn runner_must_belong_to_the_signed_in_trainer() {
    let list = json!([{ "trained_chara_id": 55 }, { "trained_chara_id": 56 }]);
    assert!(runner_check(Some(1), Some(1), Some(&list), 55).is_ok());
    let other = runner_check(Some(1), Some(2), Some(&list), 55).unwrap_err();
    assert!(other.contains("not a veteran"), "{other}");
    let missing = runner_check(Some(1), Some(1), Some(&list), 99).unwrap_err();
    assert!(missing.contains("not a veteran"), "{missing}");
    assert!(runner_check(None, Some(1), Some(&list), 55).is_err());
    assert!(runner_check(Some(1), None, Some(&list), 55).is_err());
}

#[test]
fn opponent_is_found_by_strength_not_position() {
    let list = json!([{ "strength": 3 }, { "strength": 1 }, { "strength": 2 }]);
    assert_eq!(opponent_index(&list, 1), Some(1));
    assert_eq!(opponent_index(&list, 3), Some(0));
    assert_eq!(opponent_index(&json!([]), 2), None);
}

#[test]
fn fans_and_tickets_are_summed_and_found() {
    let end = json!({ "add_fan_info_array": [{ "add_fan": 288 }, { "add_fan": 298 }] });
    assert_eq!(fans_gained(&end), 586);
    assert_eq!(fans_gained(&json!({})), 0);
    let items = json!([{ "item_id": 5, "number": 1 }, { "item_id": 96, "number": 2 }]);
    assert_eq!(ticket_count(&items), Some(2));
}

#[test]
fn raw_slice_returns_exact_bytes_of_an_array_element() {
    let mut buf = vec![0x81];
    buf.extend(b"\xa4data");
    buf.push(0x81);
    buf.extend(b"\xb3opponent_info_array");
    buf.push(0x92);
    let first = b"\x81\xa8strength\x01".to_vec();
    let second = b"\x82\xa8strength\x02\xa1x\x92\x01\x02".to_vec();
    buf.extend(&first);
    buf.extend(&second);
    let path = [
        Seg::Key("data"),
        Seg::Key("opponent_info_array"),
        Seg::Index(1),
    ];
    assert_eq!(msgpack_slice(&buf, &path), Some(&second[..]));
    let path0 = [
        Seg::Key("data"),
        Seg::Key("opponent_info_array"),
        Seg::Index(0),
    ];
    assert_eq!(msgpack_slice(&buf, &path0), Some(&first[..]));
    let missing = [Seg::Key("data"), Seg::Key("nope")];
    assert_eq!(msgpack_slice(&buf, &missing), None);
}
