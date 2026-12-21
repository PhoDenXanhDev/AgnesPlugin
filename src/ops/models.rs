//! Request and response models for `ops`.

use serde::Deserialize;
#[cfg(feature = "debug-api")]
use serde::Serialize;

#[derive(Serialize)]
#[cfg(feature = "debug-api")]
pub struct ErrorResponse {
    pub error: String,
    pub code: u16,
}

#[derive(Deserialize)]
pub struct SelectTraineeRequest {
    pub card_id: i32,
}

#[derive(Deserialize)]
pub struct SwitchScenarioRequest {
    pub id: i32,
}

#[derive(Deserialize)]
pub struct SelectVeteranRequest {
    pub source: String,
    pub trained_chara_id: i32,
    pub viewer_id: i64,
    pub slot: usize,
}

#[derive(Deserialize)]
pub struct SwitchDeckRequest {
    pub deck_id: i32,
}

#[derive(Deserialize)]
pub struct SelectCardRequest {
    pub slot: usize,
    pub card_id: i32,
}

#[derive(Deserialize)]
pub struct SelectDeckCardsRequest {
    pub card_ids: [i32; 5],
}

#[derive(Deserialize)]
pub struct SelectFriendRequest {
    #[serde(default)]
    pub viewer_id: Option<i64>,
    pub card_id: i32,
    #[serde(default)]
    pub limit_break: Option<i32>,
    #[serde(default)]
    pub level: Option<i32>,
}

#[derive(Deserialize)]
pub struct FinalStrategyRequest {
    pub style: i32,
}

#[derive(Deserialize)]
pub struct FinalFocusRequest {
    pub focus: i32,
}

#[derive(Deserialize)]
pub struct FinalAgendaLoadRequest {
    pub deck_num: i32,
}

#[derive(Deserialize)]
pub struct FinalAgendaRace {
    pub year: i32,
    pub program_id: i32,
}

#[derive(Deserialize)]
pub struct FinalAgendaSetRequest {
    pub races: Vec<FinalAgendaRace>,
}

#[derive(Deserialize)]
pub struct FinalSkillAddRequest {
    pub skill_id: i32,
}
