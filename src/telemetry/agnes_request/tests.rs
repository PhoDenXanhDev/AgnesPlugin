use super::*;

const TICKET: &str = "140000001234abcdef";

fn sample_request() -> Vec<u8> {
    let mut out = Vec::new();
    write_len(&mut out, BODY_VARS.len() + 1, [0x80, 0xde, 0xdf], 16);
    write_str(&mut out, "deck_id");
    write_int(&mut out, 3);
    for key in BODY_VARS {
        write_str(&mut out, key);
        match *key {
            "viewer_id" => write_uint(&mut out, 684_067_517_680),
            "device" | "keychain" => write_int(&mut out, 4),
            "dmm_viewer_id" | "dmm_onetime_token" => out.push(0xc0),
            "steam_session_ticket" => write_str(&mut out, TICKET),
            other => write_str(&mut out, &format!("v-{other}")),
        }
    }
    out
}

fn captured() -> Captured {
    Captured {
        fields: common_fields(&sample_request()).unwrap(),
        fields_at: 1,
        base_url: Some("https://api.example.jp/umamusume/".into()),
        headers: vec![
            ("APP-VER".into(), "1.36.0".into()),
            ("ViewerID".into(), "684067517680".into()),
        ],
        headers_at: 1,
    }
}

#[test]
fn common_fields_need_all_keys() {
    let fields = common_fields(&sample_request()).unwrap();
    assert_eq!(fields.len(), BODY_VARS.len());
    assert_eq!(fields[0].0, "viewer_id");
    assert_eq!(fields[11].1, vec![0xc0]);
    let mut short = Vec::new();
    write_len(&mut short, 1, [0x80, 0xde, 0xdf], 16);
    write_str(&mut short, "viewer_id");
    write_int(&mut short, 1);
    assert!(common_fields(&short).is_none());
    assert!(common_fields(&[0x92, 0x01, 0x02]).is_none());
}

#[test]
fn body_variables_keep_their_type() {
    let c = captured();
    let body = json!({
        "scenario_id": 0,
        "viewer_id": "<viewer_id>",
        "steam_session_ticket": "<steam_session_ticket>",
        "dmm_viewer_id": "<dmm_viewer_id>",
        "note": "a <viewer_id> b",
        "app": "<header:APP-VER>",
        "neg": -40000,
        "f": 1.5,
    });
    let mut out = Vec::new();
    assert!(encode(&mut out, &body, &c, &[], 0).is_ok());
    let back = decode_msgpack(&out).unwrap();
    assert_eq!(back["viewer_id"], 684_067_517_680u64);
    assert_eq!(back["steam_session_ticket"], TICKET);
    assert!(back["dmm_viewer_id"].is_null());
    assert_eq!(back["note"], "a <viewer_id> b");
    assert_eq!(back["app"], "1.36.0");
    assert_eq!(back["neg"], -40000);
    assert_eq!(back["f"], 1.5);
    assert_eq!(back["scenario_id"], 0);
}

#[test]
fn unknown_or_missing_variables_are_errors() {
    let c = captured();
    let mut out = Vec::new();
    let e = encode(&mut out, &json!({"x": "<steam_session_id>"}), &c, &[], 0)
        .err()
        .unwrap();
    assert!(e.bad && e.message.contains("<steam_session_id>"));
    let e = fill_text("<nope>", &c).err().unwrap();
    assert!(e.bad && e.message.contains("unknown variable"));
    let e = body_var("steam_id", &Captured::default()).err().unwrap();
    assert!(!e.bad && !e.message.contains("v-"));
}

#[test]
fn header_values_are_filled_as_text() {
    let c = captured();
    assert_eq!(fill_text("<viewer_id>", &c).ok().unwrap(), "684067517680");
    assert_eq!(
        fill_text("v<header:app-ver>!", &c).ok().unwrap(),
        "v1.36.0!"
    );
    assert_eq!(fill_text("a < b <>", &c).ok().unwrap(), "a < b <>");
    assert_eq!(fill_text("<dmm_viewer_id>", &c).ok().unwrap(), "");
}

#[test]
fn response_drops_sid_and_hides_private_values() {
    let c = captured();
    let mut response = json!({
        "data_headers": {"sid": "abc", "viewer_id": 684_067_517_680u64},
        "data": {"echo": format!("t={TICKET}"), "list": ["v-steam_id"]},
    });
    clean_response(&mut response, &c);
    assert!(response["data_headers"].get("sid").is_none());
    assert_eq!(response["data_headers"]["viewer_id"], 684_067_517_680u64);
    assert_eq!(response["data"]["echo"], "t=<steam_session_ticket>");
    assert_eq!(response["data"]["list"][0], "<steam_id>");
}

#[test]
fn endpoint_and_base_url_rules() {
    assert!(valid_endpoint("idle_single_mode/pre_start"));
    for bad in ["", "a//b", "../x", "https://x", "A/b", "a b", "a?x=1"] {
        assert!(!valid_endpoint(bad), "{bad}");
    }
    assert_eq!(
        base_url("https://api.example.jp/umamusume/load/index").as_deref(),
        Some("https://api.example.jp/umamusume/")
    );
    assert!(base_url("https://api.example.jp/other").is_none());
    assert!(base_url("file:///umamusume/x").is_none());
}

#[test]
fn decoder_round_trips_and_rejects_trailing_bytes() {
    let value = json!({"a": [1, -1, 300, -300, 70000, "x"], "b": null, "c": true});
    let mut out = Vec::new();
    assert!(encode(&mut out, &value, &Captured::default(), &[], 0).is_ok());
    assert_eq!(decode_msgpack(&out).unwrap(), value);
    out.push(0);
    assert!(decode_msgpack(&out).is_none());
    assert_eq!(
        decode_msgpack(&[0xc4, 0x02, 0xab, 0xcd]).unwrap(),
        json!("abcd")
    );
}

#[test]
fn vars_list_names_only() {
    let v = vars_json();
    assert!(!v.to_string().contains(TICKET));
    assert!(v["vars"].is_array());
}

#[test]
fn plugin_calls_are_not_captured() {
    as_plugin_call(|| {
        assert!(plugin_call());
        note_plaintext(&sample_request());
    });
    assert!(!plugin_call());
}
