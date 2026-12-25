use super::*;

#[test]
fn ids_are_unique_and_defaults_are_valid() {
    for (i, knob) in KNOBS.iter().enumerate() {
        assert!(knob.accepts(knob.default), "default of {}", knob.id);
        assert!(
            KNOBS[i + 1..].iter().all(|other| other.id != knob.id),
            "duplicate id {}",
            knob.id
        );
    }
}

#[test]
fn lowest_values_are_valid_and_lightest() {
    for knob in KNOBS {
        assert!(knob.accepts(knob.lowest()), "lowest of {}", knob.id);
    }
    let low = |id: &str| by_id(id).unwrap().lowest();
    assert_eq!(low("urp_msaa"), Value::Int(1));
    assert_eq!(low("game_msaa"), Value::Bool(false));
    assert_eq!(low("resolution_3d"), Value::Float(0.3));
    assert_eq!(low("urp_render_scale"), Value::Float(0.3));
    assert_eq!(low("texture_quality"), Value::Int(3));
    assert_eq!(low("anisotropic"), Value::Int(0));
    assert_eq!(low("lod_bias"), Value::Float(0.1));
    assert_eq!(low("max_lod"), Value::Int(3));
    assert_eq!(low("skin_weights"), Value::Int(1));
    assert_eq!(low("main_shadows"), Value::Bool(false));
    assert_eq!(low("shadow_distance"), Value::Float(0.0));
    assert_eq!(low("shadow_resolution"), Value::Int(256));
    assert_eq!(low("shadow_cascades"), Value::Int(1));
    assert_eq!(low("additional_lights"), Value::Int(0));
    assert_eq!(low("hdr"), Value::Bool(false));
    assert_eq!(low("fx_bloom"), Value::Bool(false));
    assert_eq!(low("particle_raycast_budget"), Value::Int(0));
}

#[test]
fn every_group_has_knobs() {
    for group in Group::ALL {
        assert!(KNOBS.iter().any(|k| k.group == group), "{}", group.title());
    }
}

#[test]
fn parse_rejects_wrong_types_and_out_of_range_values() {
    let scale = by_id("resolution_3d").unwrap();
    assert_eq!(
        scale.parse(&serde_json::json!(0.5)),
        Some(Value::Float(0.5))
    );
    assert_eq!(scale.parse(&serde_json::json!(0.1)), None);
    assert_eq!(scale.parse(&serde_json::json!(true)), None);

    let msaa = by_id("urp_msaa").unwrap();
    assert_eq!(msaa.parse(&serde_json::json!(4)), Some(Value::Int(4)));
    assert_eq!(msaa.parse(&serde_json::json!(3)), None);

    let bloom = by_id("fx_bloom").unwrap();
    assert_eq!(
        bloom.parse(&serde_json::json!(false)),
        Some(Value::Bool(false))
    );
    assert_eq!(bloom.parse(&serde_json::json!(0)), None);
}

#[test]
fn values_round_trip_through_json() {
    for knob in KNOBS {
        assert_eq!(
            knob.parse(&knob.default.to_json()),
            Some(knob.default),
            "{}",
            knob.id
        );
    }
    assert_eq!(Value::Float(0.3 + 0.05).to_json(), serde_json::json!(0.35));
}

#[test]
fn display_uses_choice_labels() {
    let msaa = by_id("urp_msaa").unwrap();
    assert_eq!(msaa.display(Value::Int(1)), "Off");
    assert_eq!(msaa.display(Value::Int(16)), "16");
    assert_eq!(by_id("hdr").unwrap().display(Value::Bool(true)), "On");
}

#[test]
fn plan_writes_and_captures_the_game_value_once() {
    let game = Value::Float(1.0);
    let want = Value::Float(0.5);
    assert_eq!(
        plan(game, Some(want), None),
        Step::Write {
            value: want,
            capture: true
        }
    );

    assert_eq!(
        plan(game, Some(want), Some(game)),
        Step::Write {
            value: want,
            capture: false
        }
    );
    assert_eq!(plan(want, Some(want), Some(game)), Step::Nothing);
}

#[test]
fn plan_restores_only_when_something_was_changed() {
    let game = Value::Bool(true);
    assert_eq!(
        plan(Value::Bool(false), None, Some(game)),
        Step::Restore(game)
    );
    assert_eq!(plan(game, None, Some(game)), Step::Nothing);
    assert_eq!(plan(game, None, None), Step::Nothing);
}

#[test]
fn settings_without_android_code_are_hidden_there_only() {
    let hidden: Vec<&str> = KNOBS.iter().filter(|k| !k.exists_in(true)).map(|k| k.id).collect();
    assert_eq!(
        hidden,
        ["texture_quality", "anisotropic", "lod_bias", "max_lod", "skin_weights", "particle_raycast_budget"]
    );
    assert!(KNOBS.iter().all(|k| k.exists_in(false)));
}
