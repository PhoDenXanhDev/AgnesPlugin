use super::*;

#[test]
fn support_level_comes_only_from_exp() {
    let table = [(3, 1, 0), (3, 2, 100), (3, 3, 300), (2, 1, 0), (2, 2, 50)];
    assert_eq!(support_level(&table, 3, 250), Some(2));
    assert_eq!(support_level(&table, 3, 300), Some(3));
    assert_eq!(support_level(&table, 2, 60), Some(2));
    assert_eq!(support_level(&table, 1, 60), None);
    let mut v = serde_json::json!({ "support_card_list": [

        { "support_card_id": 30028, "exp": 0, "limit_break_count": 4 },
        { "support_card_id": 30029, "exp": 120, "limit_break_count": 0 },
        { "support_card_id": 20012, "limit_break_count": 1 }
    ]});
    apply_support_levels(&mut v, &table);
    assert_eq!(v["support_card_list"][0]["level"], 1);
    assert_eq!(v["support_card_list"][1]["level"], 2);
    assert!(v["support_card_list"][2].get("level").is_none());
    assert!(v["support_card_list"][0].get("max_level").is_none());
}

fn row(id: i32, name: &str) -> SkillRow {
    SkillRow {
        id,
        name: name.to_owned(),
        rarity: Some(1),
        icon_id: None,
    }
}

#[test]
fn grade_letters() {
    assert_eq!(grade_letter(8), "S");
    assert_eq!(grade_letter(1), "G");
    assert_eq!(grade_letter(0), "-");
}

#[test]
fn support_types() {
    assert_eq!(support_type(101), "speed");
    assert_eq!(support_type(106), "wit");
    assert_eq!(support_type(0), "friend");
}

#[test]
fn veteran_gets_chara_and_race_dress_from_card_and_rarity() {
    let looks = CardLooks {
        chara: [(100102, 1001)].into_iter().collect(),
        dress: [((100102, 3), 100130), ((100102, 2), 101)]
            .into_iter()
            .collect(),
    };
    let mut items = vec![
        json!({ "card_id": 100102, "rarity": 3 }),
        json!({ "card_id": 100102, "rarity": 2 }),
        json!({ "card_id": 100102, "rarity": 5 }),
        json!({ "card_id": 105201, "rarity": 1 }),
        json!({ "name": null }),
    ];
    for item in &mut items {
        apply_card_looks(item, Some(&looks));
    }
    assert_eq!(
        (items[0]["chara_id"].clone(), items[0]["dress_id"].clone()),
        (json!(1001), json!(100130))
    );
    assert_eq!(items[1]["dress_id"], 101);
    assert_eq!(items[2]["dress_id"], Value::Null);

    assert_eq!(items[3]["chara_id"], 1052);
    assert!(items[4].get("chara_id").is_none());

    let mut bare = json!({ "card_id": 100901, "rarity": 2 });
    apply_card_looks(&mut bare, None);
    assert_eq!(
        (bare["chara_id"].clone(), bare["dress_id"].clone()),
        (json!(1009), Value::Null)
    );
}

#[test]
fn skill_ranking_prefers_prefix_then_shorter() {
    let rows = vec![
        row(3, "Corner Recovery"),
        row(1, "Professor of Curvature"),
        row(2, "Corner Adept"),
    ];
    let ids: Vec<i32> = rank_skills(&rows, "corner", 10)
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, vec![2, 3]);
    let ids: Vec<i32> = rank_skills(&rows, "CURV", 10)
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, vec![1]);
    assert!(rank_skills(&rows, "  ", 10).is_empty());
    assert_eq!(rank_skills(&rows, "1", 10)[0].id, 1);
    assert_eq!(rank_skills(&rows, "corner", 1).len(), 1);
}
