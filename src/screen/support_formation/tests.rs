use super::{
    enrich_card_value, pick_friend, validate_card_choice, validate_deck_card_choices,
    FriendCardChoice, FriendWant, SupportCardChoice, SupportDeckChoice,
    SupportFormationSnapshot,
};

fn friend(viewer_id: i64, card_id: i32, limit_break: i32, level: i32) -> FriendCardChoice {
    FriendCardChoice {
        viewer_id,
        support_card_id: card_id,
        chara_id: 0,
        user_name: format!("user {viewer_id}"),
        name: format!("card {card_id}"),
        level,
        limit_break_count: limit_break,
        label: String::new(),
    }
}

#[test]
fn friend_is_picked_by_card_limit_break_and_level_from_any_lender() {
    let cards = [
        friend(1, 30010, 3, 45),
        friend(2, 30010, 4, 50),
        friend(3, 30010, 4, 50),
        friend(4, 30020, 4, 50),
    ];
    let want = FriendWant {
        card_id: 30010,
        limit_break: Some(4),
        level: Some(50),
        ..FriendWant::default()
    };
    assert_eq!(pick_friend(&cards, &want).map(|c| c.viewer_id), Some(2));
    let exact = FriendWant {
        level: Some(49),
        ..want.clone()
    };
    assert!(pick_friend(&cards, &exact).is_none());
    let by_lender = FriendWant {
        viewer_id: Some(1),
        card_id: 30010,
        ..FriendWant::default()
    };
    assert_eq!(pick_friend(&cards, &by_lender).map(|c| c.level), Some(45));
}

fn card(id: i32, chara_id: i32) -> SupportCardChoice {
    SupportCardChoice {
        id,
        chara_id,
        name: format!("card {id}"),
        title_name: format!("title {id}"),
        support_name: format!("support {id}"),
        level: 1,
        max_level: 50,
        limit_break_count: 0,
        label: format!("card {id}"),
        data: serde_json::Value::Null,
    }
}

#[test]
fn rejects_support_card_matching_trainee() {
    let snapshot = SupportFormationSnapshot {
        cards: vec![card(1, 10)],
        decks: vec![SupportDeckChoice {
            id: 1,
            name: "Deck".to_owned(),
            slots: vec![0; 5],
        }],
        selected_deck_id: 1,
        training_chara_id: 10,
        ..Default::default()
    };
    assert_eq!(
        validate_card_choice(&snapshot, &snapshot.cards[0], 0),
        Err("this support card matches the selected trainee character")
    );
}

#[test]
fn rejects_character_already_in_another_slot_but_allows_replacing_own_slot() {
    let snapshot = SupportFormationSnapshot {
        cards: vec![card(1, 10), card(2, 20)],
        decks: vec![SupportDeckChoice {
            id: 1,
            name: "Deck".to_owned(),
            slots: vec![1, 0, 0, 0, 0],
        }],
        selected_deck_id: 1,
        training_chara_id: 30,
        ..Default::default()
    };
    assert_eq!(
        validate_card_choice(&snapshot, &snapshot.cards[0], 1),
        Err("this character already has a support card in another deck slot")
    );
    assert_eq!(
        validate_card_choice(&snapshot, &snapshot.cards[0], 0),
        Ok(())
    );
}

#[test]
fn friend_choice_is_a_separate_sixth_slot_model() {
    let friend = FriendCardChoice {
        viewer_id: 1,
        support_card_id: 2,
        chara_id: 3,
        user_name: "Friend".to_owned(),
        name: "Support".to_owned(),
        level: 50,
        limit_break_count: 4,
        label: "Support".to_owned(),
    };
    let snapshot = SupportFormationSnapshot {
        friend_cards: vec![friend.clone()],
        selected_friend: Some(friend),
        ..Default::default()
    };
    assert_eq!(snapshot.friend_cards.len(), 1);
    assert_eq!(snapshot.selected_friend.unwrap().support_card_id, 2);
}

#[test]
fn exports_character_name_separately_from_support_card_title() {
    let mut card = card(1, 10);
    card.name = "Mayano Top Gun".to_owned();
    card.title_name = "[Cute + Cute = ?]".to_owned();
    let value = enrich_card_value(serde_json::json!({}), &card, 0, 0);
    assert_eq!(value["name"], "Mayano Top Gun");
    assert_eq!(value["chara_name"], "Mayano Top Gun");
    assert_eq!(value["title_name"], "[Cute + Cute = ?]");
}

#[test]
fn validates_all_five_cards_as_one_deck_selection() {
    let snapshot = SupportFormationSnapshot {
        cards: (1..=6).map(|id| card(id, id * 10)).collect(),
        training_chara_id: 60,
        ..Default::default()
    };
    assert_eq!(
        validate_deck_card_choices(&snapshot, &[1, 2, 3, 4, 5]),
        Ok(())
    );
    assert_eq!(
        validate_deck_card_choices(&snapshot, &[1, 2, 3, 4, 1]),
        Err("a character cannot occupy more than one support card slot")
    );
    assert_eq!(
        validate_deck_card_choices(&snapshot, &[1, 2, 3, 4, 6]),
        Err("a selected support card matches the trainee character")
    );
}
