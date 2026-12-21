use super::*;

#[test]
fn only_visual_components_are_turned_off() {
    for name in ["EyeBlinkController", "RaceRealtimeShadowController", "LipSync", "TearController"] {
        assert!(is_visual_component(name), "{name}");
    }
    for name in [
        "CharaAudio",
        "CharaAudioAisacController",
        "CutInMotionSeController",
        "MiniMotionSetController",
        "FacialUpdater",
        "CySpringUpdater",
        "RendererHolder",
        "CharaPartsHolder",
        "TransformProcess",
        "LiveIK",
        "TurnController",
    ] {
        assert!(!is_visual_component(name), "{name}");
    }
}
