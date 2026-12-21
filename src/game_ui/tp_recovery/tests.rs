use super::*;

fn item_dialog() -> TpDialog {
    TpDialog {
        mode: MODE_TP_RECOVERY,
        source: "item",
        item_id: Some(15),
        item_count: Some(3),
        selecting: 1,
        unit: 1,
        item_before_num: 3,
        item_after_text: "2".into(),
        can_recover: Some(true),
        ..TpDialog::default()
    }
}

fn carat_dialog() -> TpDialog {
    TpDialog {
        mode: MODE_TP_RECOVERY,
        source: "carat",
        selecting: 10,
        unit: 10,
        item_before_num: 1200,
        item_after_text: "<color=#ff0000>1,190</color>".into(),
        can_recover: Some(true),
        ..TpDialog::default()
    }
}

#[test]
fn parses_game_counts() {
    assert_eq!(parse_count("<color=#ff0000>1,150</color>"), Some(1150));
    assert_eq!(parse_count("2"), Some(2));
    assert_eq!(parse_count(""), None);
    assert_eq!(parse_count("<b></b>"), None);
}

#[test]
fn accepts_matching_item() {
    assert_eq!(refusal(&item_dialog(), TpSource::Item(15), None), None);
}

#[test]
fn refuses_other_item_or_source() {
    assert!(refusal(&item_dialog(), TpSource::Item(16), None).is_some());
    assert!(refusal(&item_dialog(), TpSource::Carat, Some(1000)).is_some());
    assert!(refusal(&carat_dialog(), TpSource::Item(15), None).is_some());
}

#[test]
fn refuses_shortage_because_right_button_opens_the_shop() {
    let mut d = carat_dialog();
    d.shortage = true;
    assert!(refusal(&d, TpSource::Carat, Some(1000)).unwrap().contains("shop"));
}

#[test]
fn refuses_more_than_one_use_and_wrong_mode() {
    let mut d = item_dialog();
    d.selecting = 2;
    assert!(refusal(&d, TpSource::Item(15), None).is_some());
    let mut d = item_dialog();
    d.mode = 1;
    assert!(refusal(&d, TpSource::Item(15), None).is_some());
    let mut d = item_dialog();
    d.complete = true;
    assert!(refusal(&d, TpSource::Item(15), None).is_some());
}

#[test]
fn carat_needs_exactly_ten_and_item_exactly_one() {
    for n in [0, 1, 9, 11, 20] {
        let mut d = carat_dialog();
        d.selecting = n;
        assert!(refusal(&d, TpSource::Carat, Some(1000)).unwrap().contains("only 10 is accepted"), "{n}");
    }
    let mut d = item_dialog();
    d.selecting = 10;
    assert!(refusal(&d, TpSource::Item(15), None).unwrap().contains("only 1 is accepted"));
}

#[test]
fn carat_cost_is_checked_against_max_cost() {
    assert_eq!(carat_dialog().cost(), Some(10));
    assert_eq!(refusal(&carat_dialog(), TpSource::Carat, Some(10)), None);
    assert!(refusal(&carat_dialog(), TpSource::Carat, Some(9)).is_some());
    assert!(refusal(&carat_dialog(), TpSource::Carat, None).is_some());
}

#[test]
fn carat_cost_takes_the_higher_estimate() {
    let mut d = carat_dialog();
    d.item_after_text = "1,100".into();
    assert_eq!(d.cost(), Some(100));
    assert!(refusal(&d, TpSource::Carat, Some(50)).is_some());
    d.item_after_text = String::new();
    assert_eq!(d.cost(), Some(10));
    d.selecting = 0;
    assert_eq!(d.cost(), None);
    d.item_after_text = "1,200".into();
    assert_eq!(d.cost(), None);
}
