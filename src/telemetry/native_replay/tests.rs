use super::*;

fn request(method: &str, url: &str, headers: &[(&str, &str)]) -> ReplayRequest {
    ReplayRequest {
        url: url.to_string(),
        method: method.to_string(),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        body_hex: Some("70696e67".to_string()),
        emulate_unity: false,
        plaintext_hex: None,
        sync_session: true,
    }
}

#[test]
fn prepare_filters_headers_and_keeps_order() {
    let prepared = prepare(&request(
        "post",
        " https://api.example.com/x ",
        &[
            ("SID", "abc"),
            ("Host", "bo-qua"),
            ("Content-Length", "1"),
            ("Bad Name", "x"),
            ("X-A", "line1\r\nInjected: 1"),
            ("SID", "trung"),
            ("ViewerID", "1"),
        ],
    ))
    .unwrap();
    assert_eq!(prepared.url, "https://api.example.com/x");
    assert_eq!(prepared.body, b"ping");
    assert_eq!(
        prepared.headers,
        vec![
            ("SID".to_string(), "abc".to_string()),
            ("ViewerID".to_string(), "1".to_string())
        ]
    );
    let skipped: Vec<(&str, &str)> = prepared
        .skipped
        .iter()
        .map(|header| (header.name.as_str(), header.reason))
        .collect();
    assert_eq!(skipped.len(), 5);
    assert!(skipped.contains(&("SID", "duplicate header name")));
    assert!(skipped.iter().any(|(name, _)| *name == "Host"));
}

#[test]
fn prepare_rejects_non_post_and_bad_urls() {
    assert_eq!(
        prepare(&request("GET", "https://a.b/", &[]))
            .unwrap_err()
            .status,
        400
    );
    assert_eq!(
        prepare(&request("POST", "ftp://a.b/", &[]))
            .unwrap_err()
            .status,
        400
    );
    assert_eq!(
        prepare(&request("POST", "https://a.b/\0", &[]))
            .unwrap_err()
            .status,
        400
    );
    let mut bad_hex = request("POST", "https://a.b/", &[]);
    bad_hex.body_hex = Some("zz".to_string());
    assert_eq!(prepare(&bad_hex).unwrap_err().status, 400);
}

#[test]
fn parses_header_lines_and_reason_phrases() {
    let headers =
        parse_header_lines("Content-Type: application/x-msgpack\nX-Empty: \nbad-line\n");
    assert_eq!(
        headers,
        vec![
            (
                "Content-Type".to_string(),
                "application/x-msgpack".to_string()
            ),
            ("X-Empty".to_string(), String::new())
        ]
    );
    assert_eq!(reason_phrase(200), "OK");
    assert_eq!(reason_phrase(418), "");
}

fn sample_response(sid: &str, with_sid: bool) -> Vec<u8> {
    fn text(out: &mut Vec<u8>, value: &str) {
        if value.len() < 32 {
            out.push(0xa0 | value.len() as u8);
        } else {
            out.push(0xd9);
            out.push(value.len() as u8);
        }
        out.extend_from_slice(value.as_bytes());
    }
    let mut out = vec![0x83];
    text(&mut out, "response_code");
    out.push(0x01);
    text(&mut out, "data_headers");
    out.push(if with_sid { 0x84 } else { 0x83 });
    text(&mut out, "viewer_id");
    out.extend_from_slice(&[0xcf, 0, 0, 0, 0xdd, 0x31, 0xe9, 0x48, 0x99]);
    if with_sid {
        text(&mut out, "sid");
        text(&mut out, sid);
    }
    text(&mut out, "servertime");
    out.extend_from_slice(&[0xce, 0x6b, 0x09, 0x31, 0xfb]);
    text(&mut out, "notifications");
    out.extend_from_slice(&[0x91, 0x81]);
    text(&mut out, "honor_id");
    out.extend_from_slice(&[0xce, 0, 4, 0xbb, 0x6a]);
    text(&mut out, "data");
    out.push(0x81);
    text(&mut out, "request_id");
    out.extend_from_slice(&[0xcd, 0x08, 0xf1]);
    out
}

#[test]
fn finds_sid_in_data_headers() {
    let sid = "3e0dcee02442858228a7c0357f11b77175e9f15537";
    assert_eq!(sid.len(), 42);
    assert_eq!(
        find_data_headers_sid(&sample_response(sid, true)).as_deref(),
        Some(sid)
    );

    assert_eq!(find_data_headers_sid(&sample_response(sid, false)), None);
}

#[test]
fn msgpack_reader_rejects_garbage_without_panicking() {
    assert_eq!(find_data_headers_sid(&[]), None);
    assert_eq!(find_data_headers_sid(&[0xc1]), None);
    assert_eq!(find_data_headers_sid(&[0x91, 0x01]), None);
    let full = sample_response("abc", true);
    for cut in 0..full.len() {
        let _ = find_data_headers_sid(&full[..cut]);
    }

    let deep = vec![0x91; 100];
    assert_eq!(find_data_headers_sid(&deep), None);
}

#[test]
fn replaces_sid_header_in_place() {
    let headers = vec![
        ("APP-VER".to_string(), "1.35.5".to_string()),
        ("sid".to_string(), "cu".to_string()),
        ("ViewerID".to_string(), "1".to_string()),
    ];
    let out = with_sid(&headers, "moi");
    assert_eq!(out[1], ("sid".to_string(), "moi".to_string()));
    assert_eq!(out.len(), 3);

    let out = with_sid(&headers[..1], "moi");
    assert_eq!(out[0], ("SID".to_string(), "moi".to_string()));
    assert_eq!(out.len(), 2);
}

#[test]
fn prepare_parses_plaintext_and_validates_it() {
    let mut ok = request("POST", "https://a.b/", &[("SID", "x")]);
    ok.plaintext_hex = Some("83 a1 6b 01".to_string());
    let prepared = prepare(&ok).unwrap();
    assert_eq!(
        prepared.plaintext.as_deref(),
        Some(&[0x83, 0xa1, 0x6b, 0x01][..])
    );
    assert!(prepared.sync_session);

    let mut bad = request("POST", "https://a.b/", &[]);
    bad.plaintext_hex = Some("xyz".to_string());
    assert_eq!(prepare(&bad).unwrap_err().status, 400);

    let mut blank = request("POST", "https://a.b/", &[]);
    blank.plaintext_hex = Some("   ".to_string());
    assert!(prepare(&blank).unwrap().plaintext.is_none());
}

#[test]
fn responder_gets_error_without_game() {
    let (sender, receiver) = mpsc::channel();
    submit(
        request("POST", "https://a.b/", &[("SID", "x")]),
        Box::new(move |result| {
            let _ = sender.send(result.map(|_| ()).map_err(|error| error.status));
        }),
    );
    let outcome = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(outcome, Err(500));
}
