use super::*;

#[test]
fn graph_edges_from_effects() {
    let mut ids = Views {
        names: HashMap::from([
            (1301i64, "SingleModeResult".to_string()),
            (6301, "TrainingChallengeTop".to_string()),
        ]),
        controllers: HashMap::new(),
    };
    let view = json!({ "kind": "view", "label": "SceneManager.ChangeView", "view_id": 1301, "imms": [1301, 0], "types": [] });
    let t = effect_targets(&view, &ids);
    assert_eq!(t[0].0, "SingleModeResultViewController");
    assert!(t[0].2.contains("guessed name"));

    ids.controllers.insert(
        6301,
        "Gallop.TrainingChallengeHubViewController".to_string(),
    );
    let hub = json!({ "kind": "view", "label": "SceneManager.ChangeView", "view_id": 6301, "imms": [], "types": [] });
    let t = effect_targets(&hub, &ids);
    assert_eq!(t[0].0, "TrainingChallengeHubViewController");
    assert_eq!(t[0].2, "ViewId.TrainingChallengeTop (6301)");
    let goto =
        json!({ "kind": "view", "label": "UIManager.GotoHomeHub", "imms": [], "types": [] });
    assert_eq!(effect_targets(&goto, &ids)[0].0, "HomeHubViewController");
    let unknown = json!({ "kind": "view", "label": "SceneManager.ChangeView", "view_id": null, "imms": [1], "types": [] });
    assert_eq!(effect_targets(&unknown, &ids)[0].0, "");
    let seq = json!({ "kind": "sequence", "label": "SingleModeResultSequence.InitializeStepAction", "types": [] });
    assert_eq!(effect_targets(&seq, &ids)[0].0, "SingleModeResultSequence");
    let dialog = json!({
        "kind": "dialog_open", "label": "DialogManager.PushDialog", "imms": [],
        "types": ["DialogSingleModeResultUpdateRankScoreRanking", "DialogCommon"],
    });
    let t = effect_targets(&dialog, &ids);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].0, "DialogSingleModeResultUpdateRankScoreRanking");
    let open = json!({ "kind": "dialog_open", "label": "DialogSingleModeFinish.Open", "imms": [], "types": [] });
    assert_eq!(effect_targets(&open, &ids)[0].0, "DialogSingleModeFinish");
}

#[test]
fn atlas_picks_views_dialogs_sequences() {
    assert_eq!(
        atlas_kind("Gallop.HomeHubViewController", false),
        Some("view")
    );
    assert_eq!(
        atlas_kind("Gallop.DialogSingleModeResult", false),
        Some("dialog")
    );
    assert_eq!(
        atlas_kind("Gallop.SingleModeResultSequence", false),
        Some("sequence")
    );
    assert_eq!(atlas_kind("Gallop.DialogManager", false), None);
    assert_eq!(atlas_kind("Gallop.Dialog", false), None);
    assert_eq!(atlas_kind("Gallop.X.<Run>d__3", false), None);
    assert_eq!(atlas_kind("Gallop.ViewData`1", false), None);
    assert_eq!(atlas_kind("UnityEngine.DialogX", false), None);
    assert_eq!(atlas_kind("Gallop.FooterParts", false), None);
    assert_eq!(atlas_kind("Gallop.FooterParts", true), Some("parts"));
}

#[test]
fn class_lookup_by_full_gallop_or_short_name() {
    let mut names = vec![
        ("Gallop.HomeHubViewController".to_string(), 1),
        ("Gallop.SingleModeResultViewController".to_string(), 2),
        (
            "Gallop.SingleModeResultViewController.<PlayIn>d__4".to_string(),
            3,
        ),
        ("UnityEngine.UI.Button".to_string(), 4),
    ];
    names.sort();
    assert_eq!(find_class(&names, "Gallop.HomeHubViewController"), Some(1));
    assert_eq!(
        find_class(&names, "SingleModeResultViewController"),
        Some(2)
    );
    assert_eq!(find_class(&names, "UI.Button"), None);
    assert_eq!(find_class(&names, "UnityEngine.UI.Button"), Some(4));
    assert_eq!(find_class(&names, "Missing"), None);
}

#[test]
fn truncate_keeps_short_text() {
    assert_eq!(truncate("Close", 80), "Close");
    assert_eq!(truncate("abcdef", 3), "abc…");
}
