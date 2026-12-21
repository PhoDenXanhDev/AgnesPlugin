use super::*;

#[test]
fn parses_valid_request() {
    let r = parse(r#"{"v":1,"id":7,"type":"snapshot"}"#).unwrap();
    assert_eq!(
        r,
        Request {
            id: 7,
            kind: "snapshot".into(),
            payload: Value::Null
        }
    );
    let r = parse(r#"{"v":1,"id":8,"type":"act","payload":{"a":1}}"#).unwrap();
    assert_eq!(r.payload["a"], 1);
}

#[test]
fn rejects_bad_requests_with_id_when_known() {
    assert_eq!(parse("nope").unwrap_err().code, ErrorCode::BadRequest);
    let e = parse(r#"{"v":2,"id":3,"type":"x"}"#).unwrap_err();
    assert_eq!((e.id, e.code), (3, ErrorCode::VersionMismatch));
    assert_eq!(
        parse(r#"{"v":1,"type":"x"}"#).unwrap_err().code,
        ErrorCode::BadRequest
    );
    let e = parse(r#"{"v":1,"id":4}"#).unwrap_err();
    assert_eq!((e.id, e.code), (4, ErrorCode::BadRequest));
}

#[test]
fn matches_shared_fixtures() {
    let path = std::env::var("AGNES_PROTOCOL_FIXTURES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../AgnesControl/protocol/fixtures/v1.json")
        });
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("skipped: {} not found", path.display());
        return;
    };
    let fx: Value = serde_json::from_str(&text).unwrap();
    for req in fx["valid_requests"].as_array().unwrap() {
        let r = parse(&req.to_string()).unwrap_or_else(|e| panic!("{req}: {e:?}"));
        assert_eq!(r.id, req["id"].as_u64().unwrap());
        let known = r.kind == "hello"
            || r.kind == "ping"
            || super::super::dispatch::is_command(&r.kind);
        assert!(known, "the plugin does not support command {} yet", r.kind);
    }
    for case in fx["invalid_requests"].as_array().unwrap() {
        let text = match &case["message"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let e = parse(&text).unwrap_err();
        assert_eq!(e.code.as_str(), case["code"], "{text}");
        assert_eq!(e.id, case["id"].as_u64().unwrap(), "{text}");
    }
    for res in fx["results"].as_array().unwrap() {
        let id = res["id"].as_u64().unwrap();
        let ours: Value = if res["ok"] == true {
            serde_json::from_str(&ok(id, res["data"].clone())).unwrap()
        } else {
            let code = res["error"]["code"].as_str().unwrap();
            let code = [
                ErrorCode::BadRequest,
                ErrorCode::Unauthorized,
                ErrorCode::UnknownType,
                ErrorCode::Busy,
                ErrorCode::Failed,
                ErrorCode::VersionMismatch,
            ]
            .into_iter()
            .find(|c| c.as_str() == code)
            .unwrap_or_else(|| panic!("unknown error code {code}"));
            let msg = res["error"]["message"].as_str().unwrap();
            serde_json::from_str(&err(&ProtoError::new(id, code, msg))).unwrap()
        };
        assert_eq!(&ours, res);
    }
    for ev in fx["events"].as_array().unwrap() {
        let ours: Value =
            serde_json::from_str(&event(ev["event"].as_str().unwrap(), ev["data"].clone()))
                .unwrap();
        assert_eq!(&ours, ev);
    }
}

#[test]
fn envelopes_have_stable_shape() {
    let v: Value = serde_json::from_str(&ok(5, json!({"x":1}))).unwrap();
    assert_eq!(
        (v["v"].as_u64(), v["id"].as_u64(), v["ok"].as_bool()),
        (Some(1), Some(5), Some(true))
    );
    let v: Value =
        serde_json::from_str(&err(&ProtoError::new(6, ErrorCode::Busy, "m"))).unwrap();
    assert_eq!(v["error"]["code"], "busy");
    let v: Value = serde_json::from_str(&event("ui_changed", json!({}))).unwrap();
    assert_eq!(
        (v["type"].as_str(), v["event"].as_str()),
        (Some("event"), Some("ui_changed"))
    );
    assert!(v.get("id").is_none());
}
