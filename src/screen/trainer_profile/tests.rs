use super::card_rarity_row_id;

#[test]
fn card_rarity_row_id_appends_the_rarity() {
    assert_eq!(card_rarity_row_id(100102, 3), Some(10010203));
    assert_eq!(card_rarity_row_id(100901, 2), Some(10090102));
    assert_eq!(card_rarity_row_id(i32::MAX, 1), None);
}
