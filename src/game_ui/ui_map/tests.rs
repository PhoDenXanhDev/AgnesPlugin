use super::*;

#[test]
fn stem_is_safe_and_distinct() {
    let a = stem("Home / HomeHub ‖ popup: Confirm");
    let b = stem("Home / HomeHub ‖ popup: Confirm!");
    assert_ne!(a, b);
    assert!(a
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));
    assert!(a.starts_with("Home_HomeHub_popup"));
}

#[test]
fn ingest_unions_paths_and_counts_duplicates() {
    let mut m = Map {
        loaded: true,
        ..Default::default()
    };
    let r = |label: &str, inter: bool| {
        json!({ "kind": "button", "canvas": "GameCanvas", "path": "Root/List/Item",
        "label": label, "interactable": inter, "x": 0.1, "y": 0.1, "w": 0.1, "h": 0.1 })
    };
    let snap1 =
        json!({ "regions": [r("A", false), r("B", false), { "kind": "text", "label": "x" }] });
    let snap2 = json!({ "regions": [r("C", true)] });
    ingest(&mut m, "S", &snap1);
    ingest(&mut m, "S", &snap2);
    let p = &m.screens["S"]["paths"][0];
    assert_eq!(m.screens["S"]["paths"].as_array().unwrap().len(), 1);
    assert_eq!(p["max_dupes"], 2);
    assert_eq!(p["interactable"], true);
    assert_eq!(p["labels"], json!(["A", "B", "C"]));
    assert_eq!(m.screens["S"]["captures"], 2);
}
