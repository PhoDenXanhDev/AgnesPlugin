use super::*;

const fn bits(list: &[u32]) -> u32 {
    let mut m = 0;
    let mut i = 0;
    while i < list.len() {
        m |= 1 << list[i];
        i += 1;
    }
    m
}

#[test]
fn masks_from_the_camera_recon() {
    for keep in [bits(&[5]), bits(&[5, 21]), bits(&[21]), bits(&[22]), bits(&[17]), 0] {
        assert!(!should_hide(keep, false), "{keep:#x}");
    }

    for hide in [
        bits(&[0, 11, 12, 13, 25]),
        bits(&[13]),
        bits(&[27]),
        bits(&[1]),
        bits(&[18]),
        bits(&[4, 8, 11, 12, 13]),
        u32::MAX,
    ] {
        assert!(should_hide(hide, false), "{hide:#x}");
        assert!(should_hide(hide, true), "{hide:#x}");
    }

    assert!(should_hide(bits(&[15]), false));
    assert!(!should_hide(bits(&[15]), true));
}

#[test]
fn ui_cameras_and_off_mode_always_render() {
    let chara = bits(&[13]);
    assert!(decide(true, true, false, chara));
    assert!(!decide(false, true, false, chara));
    assert!(!decide(true, true, true, chara));
    assert!(!decide(true, true, false, bits(&[5])));
}

#[test]
fn passes_close_together_keep_the_fps() {
    let start = std::time::Instant::now();
    let at = |ms: u64| start + std::time::Duration::from_millis(ms);
    let mut meter = FpsMeter { from: None, value: None };
    assert_eq!(meter.measure(at(0), 100), None);
    assert_eq!(meter.measure(at(500), 130), Some(60.0));
    assert_eq!(meter.measure(at(510), 131), Some(60.0));
    assert_eq!(meter.measure(at(1000), 145), Some(30.0));
    assert_eq!(meter.measure(at(1500), 5), Some(30.0));
    assert_eq!(meter.measure(at(2000), 35), Some(60.0));
}
