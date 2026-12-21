use super::*;

#[test]
fn url_rules() {
    assert!(check_url("wss://agnes.example/ws/device").is_ok());
    assert!(check_url("ws://127.0.0.1:3000/ws/device").is_ok());
    assert!(check_url("ws://localhost:3000/ws/device").is_ok());
    assert!(check_url("ws://[::1]:3000/ws/device").is_ok());
    assert!(check_url("ws://agnes.example/ws/device").is_err());
    assert!(check_url("http://agnes.example").is_err());
    assert!(check_url("wss://").is_err());
}

fn link(url: &str, code: Option<&str>) -> Link {
    Link {
        url: url.to_owned(),
        pair_code: code.map(str::to_owned),
    }
}

#[test]
fn link_from_control_gets_the_right_scheme() {
    assert_eq!(
        parse_link("localhost:5173/ws/device@8PQPR4B6").unwrap(),
        link("ws://localhost:5173/ws/device", Some("8PQPR4B6"))
    );
    assert_eq!(
        parse_link("  127.0.0.1:3000/ws/device @ 8pqp-r4b6 ").unwrap(),
        link("ws://127.0.0.1:3000/ws/device", Some("8PQPR4B6"))
    );
    assert_eq!(
        parse_link("[::1]:5173/ws/device@ABCD").unwrap(),
        link("ws://[::1]:5173/ws/device", Some("ABCD"))
    );
    assert_eq!(
        parse_link("agnes.example/ws/device@8PQPR4B6").unwrap(),
        link("wss://agnes.example/ws/device", Some("8PQPR4B6"))
    );
}

#[test]
fn link_keeps_an_explicit_scheme_and_fills_the_path() {
    assert_eq!(
        parse_link("wss://agnes.example/ws/device@CODE1234").unwrap(),
        link("wss://agnes.example/ws/device", Some("CODE1234"))
    );
    assert_eq!(
        parse_link("localhost:5173").unwrap(),
        link("ws://localhost:5173/ws/device", None)
    );
    assert_eq!(
        parse_link("agnes.example/ws/device").unwrap(),
        link("wss://agnes.example/ws/device", None)
    );
}

#[test]
fn bad_links_are_rejected() {
    assert!(parse_link("").is_err());
    assert!(parse_link("@8PQPR4B6").is_err());
    assert!(parse_link("localhost:5173/ws/device@").is_err());
    assert!(parse_link("localhost:5173/ws/device@AB").is_err());
    assert!(parse_link("localhost:5173/ws/device@ab/cd").is_err());

    assert!(parse_link("ws://agnes.example/ws/device@8PQPR4B6").is_err());
    assert!(parse_link("http://agnes.example/ws/device@8PQPR4B6").is_err());
}

#[test]
fn update_keeps_other_keys() {
    let dir = std::env::temp_dir().join(format!("agnes-control-settings-{}", std::process::id()));
    let path = dir.join("control.json");
    let _ = std::fs::remove_dir_all(&dir);
    update_settings_at(&path, Some(true), Some("ws://localhost:1/ws/device"), Some("ABCD")).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let mut value: Value = serde_json::from_str(&text).unwrap();
    value["extra"] = Value::from(7);
    std::fs::write(&path, value.to_string()).unwrap();

    update_settings_at(&path, Some(false), None, Some("")).unwrap();
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(value["enabled"], false);
    assert_eq!(value["url"], "ws://localhost:1/ws/device");
    assert_eq!(value["pair_code"], "");
    assert_eq!(value["extra"], 7);

    std::fs::write(&path, "[1]").unwrap();
    assert!(update_settings_at(&path, Some(true), None, None).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
