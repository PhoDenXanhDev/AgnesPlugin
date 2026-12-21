use super::*;
use crate::link::protocol::parse;

fn code(text: &str) -> ErrorCode {
    run(&parse(text).unwrap()).unwrap_err().code
}

#[test]
fn query_and_setup_reject_unlisted_or_malformed() {
    assert_eq!(
        code(r#"{"v":1,"id":1,"type":"query","payload":{}}"#),
        ErrorCode::BadRequest
    );
    assert_eq!(
        code(r#"{"v":1,"id":2,"type":"query","payload":{"path":"../config"}}"#),
        ErrorCode::BadRequest
    );
    assert_eq!(
        code(r#"{"v":1,"id":3,"type":"setup","payload":{"op":"career/delete"}}"#),
        ErrorCode::BadRequest
    );
    assert_eq!(
        code(r#"{"v":1,"id":4,"type":"setup","payload":{"args":{}}}"#),
        ErrorCode::BadRequest
    );

    assert_eq!(
        code(r#"{"v":1,"id":5,"type":"tap","payload":{"x":0.5}}"#),
        ErrorCode::BadRequest
    );
    assert_eq!(
        code(r#"{"v":1,"id":6,"type":"tap","payload":{"x":1.5,"y":0.5}}"#),
        ErrorCode::BadRequest
    );
}

#[test]
fn query_and_setup_are_commands() {
    assert!(is_command("query") && is_command("setup"));
}
