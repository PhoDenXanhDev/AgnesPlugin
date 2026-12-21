use super::*;

#[test]
fn durations_read_naturally() {
    assert_eq!(format_duration(5), "5 s");
    assert_eq!(format_duration(185), "3 min 05 s");
    assert_eq!(format_duration(7260), "2 h 01 min");
}
