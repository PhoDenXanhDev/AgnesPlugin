use super::*;

#[test]
fn accepts_base64_text() {
    let request = DecompressRequest {
        input_text: Some("QUJD\nREVG".to_string()),
        input_hex: None,
    };
    assert_eq!(parse_input(&request).unwrap(), b"QUJDREVG");
}

#[test]
fn accepts_hex_of_base64() {
    let request = DecompressRequest {
        input_text: None,
        input_hex: Some("51554a44".to_string()),
    };
    assert_eq!(parse_input(&request).unwrap(), b"QUJD");
}

#[test]
fn rejects_non_base64() {
    let request = DecompressRequest {
        input_text: None,
        input_hex: Some("83ad7265".to_string()),
    };
    assert!(parse_input(&request).is_err());
    let request = DecompressRequest {
        input_text: Some("abc".to_string()),
        input_hex: None,
    };
    assert!(parse_input(&request).is_err());
}

#[test]
fn rejects_empty() {
    let request = DecompressRequest {
        input_text: Some("   ".to_string()),
        input_hex: None,
    };
    assert!(parse_input(&request).is_err());
}

#[test]
fn compress_accepts_one_complete_msgpack_value() {
    let parse = |hex: &str| {
        parse_compress_input(&CompressRequest {
            input_hex: hex.to_string(),
        })
    };
    assert_eq!(parse("81a16101").unwrap(), vec![0x81, 0xa1, 0x61, 0x01]);
    assert!(parse("").is_err());
    assert!(parse("zz").is_err());

    assert!(parse("81a161").is_err());

    assert!(parse("81a1610100").is_err());
}

#[test]
fn pending_guard_limits_and_releases() {
    let guards: Vec<_> = (0..MAX_PENDING)
        .map(|_| PendingGuard::acquire().expect("within limit"))
        .collect();
    assert!(PendingGuard::acquire().is_err());
    drop(guards);
    assert!(PendingGuard::acquire().is_ok());
}
