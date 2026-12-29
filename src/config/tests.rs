use super::*;

const OLD_FORMAT: &str = r#"{
  "access_key": "my-key",
  "backend": true,
  "bind_ip": "127.0.0.1",
  "bind_port": 2500,
  "discord_webhook": "",
  "transport_finger": ["e8ef531c7ad45eeba5bc33c99d7dca51"],
  "transport_secure": false,
  "transport_trace": "pause",
  "transport_whitelist": ["127.0.0.1", "::1", "localhost"]
}"#;

#[test]
fn defaults_are_conservative() {
    let config = Config::default();
    assert!(config.backend);
    assert_eq!(config.bind_port, 2016);
    assert_eq!(config.transport_trace, TraceMode::Enable);
}

#[test]
fn partial_file_fills_defaults_and_ignores_unknown_keys() {
    let config: Config = serde_json::from_str(
        r#"{"bind_port": 3000, "transport_trace": "Pause", "access_key": "x",
                "transport_secure": false, "discord_webhook": "", "bind_ip": "0.0.0.0",
                "transport_whitelist": ["1.2.3.4"], "transport_finger": ["abc"]}"#,
    )
    .unwrap();
    assert_eq!(config.bind_port, 3000);
    assert_eq!(config.transport_trace, TraceMode::Pause);
    assert!(config.backend);
}

#[test]
fn rejects_bad_trace_mode() {
    let error = serde_json::from_str::<Config>(r#"{"transport_trace": "maybe"}"#).unwrap_err();
    assert!(error.to_string().contains("transport_trace"));
}

#[test]
fn trace_mode_round_trips_as_lowercase() {
    let json = serde_json::to_string(&Config::default()).unwrap();
    assert!(json.contains(r#""transport_trace":"enable""#));
    assert!(!json.contains("access_key") && !json.contains("webhook"));
    assert_eq!(
        serde_json::from_str::<Config>(&json).unwrap(),
        Config::default()
    );
}

#[cfg(feature = "debug-api")]
#[test]
fn debug_http_always_binds_loopback() {
    let loaded = Loaded::from_config(Config {
        bind_port: 2500,
        ..Config::default()
    });
    assert_eq!(loaded.bind_addr(), (IpAddr::V4(Ipv4Addr::LOCALHOST), 2500));
}

fn temp_path(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("agnes-config-test-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("config.json")
}

#[test]
fn store_creates_default_file_and_reloads_on_change() {
    let path = temp_path("reload");
    let _ = std::fs::remove_file(&path);
    let start = Instant::now();
    let mut store = Store::open(path.clone(), start);
    assert!(path.exists(), "the default file must be created");
    assert_eq!(store.current.config.bind_port, 2016);

    std::thread::sleep(Duration::from_millis(30));
    std::fs::write(&path, r#"{"bind_port": 2100}"#).unwrap();

    store.reload(false, start + Duration::from_millis(10));
    assert_eq!(store.current.config.bind_port, 2016);

    store.reload(false, start + Duration::from_secs(2));
    assert_eq!(store.current.config.bind_port, 2100);

    std::thread::sleep(Duration::from_millis(30));
    std::fs::write(&path, "{ not json").unwrap();
    store.reload(true, start + Duration::from_secs(4));
    assert_eq!(store.current.config.bind_port, 2100);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn migrate_upgrades_old_file_keeping_user_values_and_backing_up() {
    let path = temp_path("migrate");
    std::fs::write(&path, OLD_FORMAT).unwrap();
    assert_eq!(migrate(&path), Ok(true));

    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["backend", "bind_port", "camera", "graphics", "skins", "title_video", "transport_trace"]);

    assert_eq!(value["bind_port"], 2500);
    assert_eq!(value["transport_trace"], "pause");

    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        OLD_FORMAT
    );

    assert_eq!(migrate(&path), Ok(false));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn migrate_leaves_broken_or_current_files_alone() {
    let path = temp_path("migrate-broken");
    for broken in ["{ not json", "[1,2]", r#"{"transport_trace":"maybe"}"#] {
        std::fs::write(&path, broken).unwrap();
        assert!(migrate(&path).is_err(), "{broken}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        assert!(!backup_path(&path).exists());
    }

    let current = serde_json::to_string_pretty(&Config::default()).unwrap();
    std::fs::write(&path, &current).unwrap();
    assert_eq!(migrate(&path), Ok(false));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), current);
    assert!(!backup_path(&path).exists());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn store_open_migrates_once_and_reload_never_rewrites() {
    let path = temp_path("store-migrate");
    let _ = std::fs::remove_file(backup_path(&path));
    std::fs::write(&path, OLD_FORMAT).unwrap();
    let start = Instant::now();
    let mut store = Store::open(path.clone(), start);
    assert_eq!(store.current.config.bind_port, 2500);
    assert!(backup_path(&path).exists());

    std::thread::sleep(Duration::from_millis(30));
    let edited = r#"{"bind_port": 2600, "transport_trac": "typo"}"#;
    std::fs::write(&path, edited).unwrap();
    store.reload(true, start + Duration::from_secs(5));
    assert_eq!(store.current.config.bind_port, 2600);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn legacy_graphics_file_is_absorbed_once() {
    let path = temp_path("absorb");
    let legacy = path.with_file_name("graphics.json");
    let migrated = path.with_file_name("graphics.json.migrated");
    let _ = std::fs::remove_file(&migrated);
    std::fs::write(&path, r#"{"backend": true, "bind_port": 2016, "transport_trace": "enable"}"#).unwrap();
    std::fs::write(&legacy, r#"{"version": 1, "low_render": true, "overrides": {}}"#).unwrap();
    assert_eq!(absorb_legacy(&path), Ok(vec!["graphics"]));
    let raw = read_raw(&path).unwrap();
    assert_eq!(raw["graphics"], serde_json::json!({"low_render": true, "overrides": {}}));
    assert_eq!(raw["bind_port"], 2016);
    assert!(!legacy.exists() && migrated.exists());

    std::fs::write(&legacy, r#"{"low_render": false, "overrides": {}}"#).unwrap();
    assert_eq!(absorb_legacy(&path), Ok(vec![]));
    assert_eq!(read_raw(&path).unwrap()["graphics"]["low_render"], true);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn section_write_keeps_other_keys_and_refuses_broken_file() {
    let path = temp_path("section");
    std::fs::write(&path, r#"{"bind_port": 2100, "graphics": {"low_render": true}, "note": "mine"}"#).unwrap();
    write_section(&path, "camera", serde_json::json!({"hide_head": false})).unwrap();
    let raw = read_raw(&path).unwrap();
    assert_eq!(raw["bind_port"], 2100);
    assert_eq!(raw["graphics"]["low_render"], true);
    assert_eq!(raw["note"], "mine");
    assert_eq!(raw["camera"]["hide_head"], false);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\n  \"camera\": {\n    \"hide_head\": false"), "pretty: {text}");
    assert!(!path.with_extension("json.tmp").exists());
    std::fs::write(&path, "{ not json").unwrap();
    assert!(write_section(&path, "camera", serde_json::json!({})).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn config_with_bom_is_accepted() {
    let path = temp_path("bom");
    std::fs::write(&path, "\u{feff}{\"bind_port\": 4000}").unwrap();
    assert_eq!(read_config(&path).unwrap().bind_port, 4000);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
