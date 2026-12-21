use super::*;

#[test]
fn hex_roundtrip() {
    let bytes = hex_to_bytes("00 01 aF\nff").unwrap();
    assert_eq!(bytes, vec![0x00, 0x01, 0xaf, 0xff]);
    assert_eq!(hex_encode(&bytes), "0001afff");
}

#[test]
fn rejects_bad_hex() {
    assert!(hex_to_bytes("abc").is_err());
    assert!(hex_to_bytes("zz").is_err());
}

#[test]
fn filters_transport_headers_and_injection() {
    assert!(is_transport_header("Content-Length"));
    assert!(!is_transport_header("Content-Type"));
    assert!(is_header_name("X-Game-Id"));
    assert!(!is_header_name("Bad Header"));
    assert!(is_header_value("ok"));
    assert!(!is_header_value("a\r\nInjected: 1"));
}

#[test]
#[cfg(feature = "debug-api")]
fn rejects_unsupported_url() {
    let request = ReplayRequest {
        url: "ftp://example.com".to_string(),
        method: "POST".to_string(),
        headers: Vec::new(),
        body_hex: None,
        emulate_unity: true,
        plaintext_hex: None,
        sync_session: true,
    };
    assert!(replay_fetch(&request).is_err());
}

#[test]
#[cfg(feature = "debug-api")]
fn wire_request_matches_unity_order_and_decodes_gzip() {
    use std::io::Write;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];

        loop {
            let n = stream.read(&mut buf).unwrap();
            raw.extend_from_slice(&buf[..n]);
            if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&raw[..end]).to_string();
                let length: usize = head
                    .lines()
                    .find_map(|line| line.strip_prefix("Content-Length: "))
                    .map(|v| v.parse().unwrap())
                    .unwrap_or(0);
                while raw.len() < end + 4 + length {
                    let n = stream.read(&mut buf).unwrap();
                    raw.extend_from_slice(&buf[..n]);
                }
                break;
            }
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"pong").unwrap();
        let gz = gz.finish().unwrap();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            gz.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&gz).unwrap();
        raw
    });

    let request = ReplayRequest {
        url: format!("http://127.0.0.1:{port}/umamusume/test"),
        method: "POST".to_string(),
        headers: vec![
            ("SID".to_string(), "abc".to_string()),
            (
                "Content-Type".to_string(),
                "application/x-msgpack".to_string(),
            ),
            ("Host".to_string(), "bi-bo-qua".to_string()),
        ],
        body_hex: Some(hex_encode(b"ping")),
        emulate_unity: true,
        plaintext_hex: None,
        sync_session: true,
    };
    let result = replay_fetch(&request).unwrap();
    let raw = server.join().unwrap();
    let text = String::from_utf8(raw).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let lines: Vec<&str> = head.split("\r\n").collect();
    let host = format!("Host: 127.0.0.1:{port}");
    assert_eq!(
        lines,
        vec![
            "POST /umamusume/test HTTP/1.1",
            host.as_str(),
            "User-Agent: UnityPlayer/2022.3.62f2 (UnityWebRequest/1.0, libcurl/8.10.1-DEV)",
            "Accept: */*",
            "Accept-Encoding: deflate, gzip",
            "SID: abc",
            "Content-Type: application/x-msgpack",
            "X-Unity-Version: 2022.3.62f2",
            "Content-Length: 4",
        ]
    );
    assert_eq!(body, "ping");

    let predicted: Vec<String> = result
        .sent_headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect();
    assert_eq!(predicted, lines[1..].to_vec());
    assert_eq!(result.skipped_headers.len(), 1);
    assert_eq!(result.skipped_headers[0].name, "Host");

    assert_eq!(result.content_encoding.as_deref(), Some("gzip"));
    assert!(result.decoded);
    assert_eq!(result.body_hex, hex_encode(b"pong"));
    assert!(result.wire_body_bytes > result.body_bytes);
}

#[test]
#[cfg(feature = "debug-api")]
fn keeps_game_value_when_game_sets_native_header() {
    let request = ReplayRequest {
        url: "https://example.com/".to_string(),
        method: "POST".to_string(),
        headers: vec![("User-Agent".to_string(), "game-ua".to_string())],
        body_hex: None,
        emulate_unity: true,
        plaintext_hex: None,
        sync_session: true,
    };
    let (planned, _) = plan_headers(&request);
    let names: Vec<&str> = planned.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        vec!["Accept", "Accept-Encoding", "User-Agent", "X-Unity-Version"]
    );
    assert_eq!(planned[2].1, "game-ua");
    assert_eq!(
        host_header("https://api.example.com:443/x?y=1"),
        "api.example.com"
    );
}

#[test]
#[cfg(feature = "debug-api")]
fn replays_against_local_server() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let handle = std::thread::spawn(move || loop {
        match server.recv_timeout(Duration::from_secs(5)) {
            Ok(Some(mut request)) => {
                let mut body = String::new();
                request.as_reader().read_to_string(&mut body).unwrap();
                assert_eq!(body, "ping");
                let header = request
                    .headers()
                    .iter()
                    .find(|header| header.field.equiv("X-Test"))
                    .expect("X-Test header missing");
                assert_eq!(header.value.as_str(), "1");
                request
                    .respond(tiny_http::Response::from_string("pong").with_status_code(418))
                    .unwrap();
                break;
            }
            Ok(None) => continue,
            Err(_) => break,
        }
    });

    let request = ReplayRequest {
        url: format!("http://127.0.0.1:{port}/replay"),
        method: "POST".to_string(),
        headers: vec![("X-Test".to_string(), "1".to_string())],
        body_hex: Some(hex_encode(b"ping")),
        emulate_unity: false,
        plaintext_hex: None,
        sync_session: true,
    };
    let result = replay_fetch(&request).unwrap();
    assert_eq!(result.status, 418);
    assert_eq!(result.body_hex, hex_encode(b"pong"));
    assert_eq!(result.body_bytes, 4);
    handle.join().unwrap();
}
