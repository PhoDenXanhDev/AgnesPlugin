//! Telemetry data models.

use serde::Serialize;
use std::ffi::{c_char, c_void};

pub(crate) static mut API: Option<Api> = None;

pub(crate) type GetApiFn = extern "C" fn(name: *const c_char) -> *mut c_void;

pub(crate) type FnHook =
    unsafe extern "C" fn(*const c_void, *mut c_void, *mut c_void) -> *mut c_void;
pub(crate) type FnGetImage = unsafe extern "C" fn(*const c_char) -> *const c_void;
pub(crate) type FnGetClass =
    unsafe extern "C" fn(*const c_void, *const c_char, *const c_char) -> *mut c_void;
pub(crate) type FnGetMethodAddr =
    unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *mut c_void;
pub(crate) type FnGetInterceptor = unsafe extern "C" fn(*const c_void) -> *const c_void;
pub(crate) type FnHachimiInstance = unsafe extern "C" fn() -> *const c_void;
pub(crate) type FnLog = unsafe extern "C" fn(i32, *const c_char, *const c_char);
pub(crate) type FnObjectNew = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
pub(crate) type FnObjectInit = unsafe extern "C" fn(*mut c_void);
pub(crate) type FnStringNew = unsafe extern "C" fn(*const c_char) -> *mut c_void;
pub(crate) type FnGetDataPath = unsafe extern "C" fn() -> *const c_char;

#[repr(i32)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum InitResult {
    Error,
    Ok,
}

#[derive(Clone, Copy)]
pub(crate) struct Api {
    pub(crate) get_api: GetApiFn,
    pub(crate) hachimi_instance: FnHachimiInstance,
    pub(crate) hachimi_get_interceptor: FnGetInterceptor,
    pub(crate) interceptor_hook: FnHook,
    pub(crate) il2cpp_get_assembly_image: FnGetImage,
    pub(crate) il2cpp_get_class: FnGetClass,
    pub(crate) il2cpp_get_method_addr: FnGetMethodAddr,
    pub(crate) log: FnLog,
    pub(crate) il2cpp_object_new: FnObjectNew,
    pub(crate) il2cpp_runtime_object_init: FnObjectInit,
    pub(crate) il2cpp_string_new: FnStringNew,
    pub(crate) hachimi_get_data_path: FnGetDataPath,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub(crate) struct ProperGrades {
    pub(crate) distance_short: i32,
    pub(crate) distance_mile: i32,
    pub(crate) distance_middle: i32,
    pub(crate) distance_long: i32,
    pub(crate) running_nige: i32,
    pub(crate) running_senko: i32,
    pub(crate) running_sashi: i32,
    pub(crate) running_oikomi: i32,
    pub(crate) ground_turf: i32,
    pub(crate) ground_dirt: i32,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub(crate) struct TalentGrowth {
    pub(crate) speed: i32,
    pub(crate) stamina: i32,
    pub(crate) power: i32,
    pub(crate) guts: i32,
    pub(crate) wit: i32,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct SkillEntry {
    pub(crate) id: i32,
    pub(crate) level: i32,
    pub(crate) name: String,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct SkillStoreEntry {
    pub(crate) id: i32,
    pub(crate) level: i32,
    pub(crate) name: String,
    pub(crate) is_acquired: bool,
    pub(crate) is_get: bool,
    pub(crate) is_lock: bool,
    pub(crate) need_point: i32,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct StatsBlock {
    pub(crate) speed: i32,
    pub(crate) stamina: i32,
    pub(crate) power: i32,
    pub(crate) guts: i32,
    pub(crate) wit: i32,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct SkillInfo {
    pub(crate) skill_point: i32,
    pub(crate) learned: Vec<SkillEntry>,
    pub(crate) skills_store: Vec<SkillStoreEntry>,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct CharaSection {
    pub(crate) growth: TalentGrowth,
    pub(crate) proper: ProperGrades,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct CareerSection {
    pub(crate) stats: StatsBlock,
    pub(crate) energy: i32,
    pub(crate) remain_turn: i32,
    pub(crate) total_fan: i32,
    pub(crate) running_style: i32,
    pub(crate) skill: SkillInfo,
    pub(crate) preview: Option<Preview>,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct PreviewParam {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stat_name: Option<&'static str>,
    pub(crate) value: i32,
    pub(crate) bonus_value: i32,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct Preview {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) training_stat: Option<&'static str>,
    pub(crate) command_id: i32,
    pub(crate) level: i32,
    pub(crate) params: Vec<PreviewParam>,
}

#[derive(Serialize, Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) timestamp: u64,
    pub(crate) character: CharaSection,
    pub(crate) career: CareerSection,
}

#[derive(Serialize, Clone, Default)]
pub(crate) struct VfsPoint {
    pub(crate) point: i32,

    pub(crate) time: String,
}

#[derive(Serialize, Clone, Default)]
pub(crate) struct UmamusumeVfs {
    pub(crate) tp: VfsPoint,
    pub(crate) rp: VfsPoint,
    pub(crate) campaign: Vec<CampaignEntry>,
}

#[derive(Serialize, Clone, Default, PartialEq)]
pub(crate) struct CampaignEntry {
    pub(crate) campaign_id: i32,
    pub(crate) name: String,
    pub(crate) applies_to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) scenario: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) scenario_id: Option<i32>,
    pub(crate) days_remaining: i32,
    pub(crate) target_category: i32,
    pub(crate) target_id: i32,
    pub(crate) effect_type: i32,
    pub(crate) effect_value: i32,
}
