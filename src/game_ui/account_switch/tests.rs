use super::*;

#[test]
fn input_is_checked() {
    assert!(check_input("123456789012", "password1").is_ok());
    assert!(check_input("", "password1").is_err());
    assert!(check_input("12ab", "password1").is_err());
    assert!(check_input("12345678901234567", "password1").is_err());
    assert!(check_input("123456789012", "").is_err());
    assert!(check_input("123456789012", "a\0b").is_err());
}

#[test]
fn confirmations_are_passed_with_ok_and_errors_stop() {
    assert_eq!(next_step("PushDialog", "Cancel", "OK", 0), Step::Ok);
    assert_eq!(next_step("PushDialog", "Cancel", "OK", 1), Step::Ok);
    assert_eq!(next_step("PushDialog", "", "", 2), Step::Ok);

    assert_eq!(next_step("PushErrorCommon", "", "", 0), Step::Fail);
    assert_eq!(next_step("PushErrorCommon", "Cancel", "OK", 2), Step::Fail);
    assert_eq!(next_step("PushDialog", "", "", 0), Step::Fail);
    assert_eq!(next_step("PushDialog", "", "OK", 1), Step::Fail);

    assert_eq!(next_step("PushDialog", "Cancel", "OK", MAX_OK), Step::Stop);
}

#[test]
fn masks_and_wipes() {
    assert_eq!(mask("123456789012"), "*********012");
    assert_eq!(mask("12"), "12");
    let mut s = String::from("secret");
    wipe(&mut s);
    assert!(s.is_empty());
}

#[test]
fn trace_is_suspended_while_switching() {
    {
        let _off = TraceOff::new();
        assert!(crate::telemetry::uma_api_test::trace_suspended());
    }
    assert!(!crate::telemetry::uma_api_test::trace_suspended());
}
