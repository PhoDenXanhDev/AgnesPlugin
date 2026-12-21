use super::*;

#[test]
fn record_adds_new_cameras_once_per_view() {
    let mut r = Map::new();
    let ui = json!({ "name": "UICamera", "path": "", "role": "ui", "culling_mask": "0x00000800", "target_texture": null });
    let chara = json!({ "name": "MainCamera", "path": "Home", "role": null, "culling_mask": "0x00008002", "target_texture": null });
    merge_record(&mut r, 2, 101, &[ui.clone()], 1);
    merge_record(&mut r, 2, 101, &[ui.clone(), chara.clone()], 2);
    merge_record(&mut r, 3, 301, &[ui.clone()], 3);
    let home = &r["2:101"];
    assert_eq!(home["seen"], 2);
    assert_eq!(home["first_seen"], 1);
    assert_eq!(home["last_seen"], 2);
    assert_eq!(home["cameras"].as_array().unwrap().len(), 2);
    assert_eq!(r["3:301"]["cameras"].as_array().unwrap().len(), 1);
}
