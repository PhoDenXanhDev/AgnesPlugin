use super::{apply_selection, SelectionState, VeteranChoiceKey, VeteranSource};

#[test]
fn friend_selection_overwrites_trainer_in_the_same_legacy_slot() {
    let mut state = SelectionState::default();
    let trainer = VeteranChoiceKey {
        trained_chara_id: 1,
        viewer_id: 0,
        is_event_rental: false,
    };
    let friend = VeteranChoiceKey {
        trained_chara_id: 2,
        viewer_id: 99,
        is_event_rental: false,
    };

    apply_selection(&mut state, VeteranSource::Trainer, trainer, 0).unwrap();
    apply_selection(&mut state, VeteranSource::Friend, friend, 0).unwrap();

    assert_eq!(state.slots, [Some(VeteranSource::Friend), None]);
    assert_eq!(state.trainer, None);
    assert_eq!(state.friend, Some(friend));
}
