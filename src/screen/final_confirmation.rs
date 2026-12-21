//! Career final confirmation screen: read and set strategy, skills, races and decks.

use std::{
    ffi::{c_char, c_void, CString},
    sync::{
        atomic::{AtomicI32, Ordering},
        Mutex, OnceLock,
    },
};

use serde::Serialize;
use serde_json::{json, Value};

use super::*;
use crate::telemetry::{read_bool, read_i32, read_ptr};

mod agenda;
pub(crate) use agenda::*;

mod skills;
pub(crate) use skills::*;

mod bindings;
use bindings::{GetObjectClassFn, GetFrontDialogFn, ClassGetTypeFn, TypeGetObjectFn, GetComponentInChildrenFn, SingletonFn, GetObjectFn, GetIdFn, GetLegacyFn, GetSkillFn, GetMainThreadFn, ScheduleOnThreadFn, ArrayNewFn, ObjectNewFn, ObjectInitFn, GcWriteBarrierSetFieldFn, read_object_array, write_i32, managed_string, get_class, get_assembly_image, get_method, load_api, load_api_with_symbol};

const FINAL_CONFIRMATION_STEP: i32 = 3;
const MAX_ARRAY_LENGTH: i32 = 4096;
const IDLE_RACE_SELECT_CONTEXT_OFFSET: usize = 0x90;
const IDLE_PARAM_RATE_TOGGLE_GROUP_OFFSET: usize = 0x30;
const NORMAL_TAB_OFFSET: usize = 0x40;
const IDLE_TAB_OFFSET: usize = 0x48;

const NORMAL_TAB_INIT_OFFSET: usize = 0xe8;
const IDLE_TAB_INIT_OFFSET: usize = 0xe9;
const IDLE_PARAM_RATE_OFFSET: usize = 0x14;

static QUERY_STATE: AtomicI32 = AtomicI32::new(0);
static QUERY_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static SNAPSHOT: OnceLock<Mutex<Option<FinalConfirmationSnapshot>>> = OnceLock::new();
static PENDING_ACTION: OnceLock<Mutex<Option<PendingAction>>> = OnceLock::new();
static ACTION_STATE: AtomicI32 = AtomicI32::new(0);
static ACTION_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();

#[derive(Clone, Default)]
pub(crate) struct FinalConfirmationSnapshot {
    pub trainee_card_id: i32,
    pub trainee_chara_id: i32,
    pub scenario_id: i32,
    pub running_style: i32,
    pub independent_available: bool,
    pub training_focus: i32,
    pub agendas: Vec<AgendaChoice>,
    pub selected_agenda_deck_num: i32,

    pub active_races: Vec<(i32, i32)>,
    pub prioritized_skills: Vec<PrioritizedSkillChoice>,
    pub support_cards: Vec<String>,
}

#[derive(Clone, Copy)]
enum PendingAction {
    SetStrategy(i32),
    SetFocus(i32),
    LoadAgenda(i32),

    SetAgendaRaces,
    AddSkill(i32),
    OpenSkillPicker,
}

struct RuntimeContext {
    entry: *mut c_void,
    entry_class: *mut c_void,
    get_api: GetApiFn,
    image: *const c_void,
    single_mode_temp: *mut c_void,
    single_mode_temp_class: *mut c_void,
    idle_start_info: *mut c_void,
    reserved_race_info: *mut c_void,
}

pub(crate) fn is_active() -> bool {
    unsafe {
        trainees::current_career_controller()
            .and_then(|(controller, class)| {
                let get_step: GetIdFn = get_method(class, "get_CurrentStep", 0)
                    .ok_or("Career Start step getter unavailable")?;
                if get_step(controller) == FINAL_CONFIRMATION_STEP {
                    Ok(())
                } else {
                    Err("Career Start is not on Support Formation")
                }
            })
            .is_ok()
    }
}

pub(crate) fn snapshot() -> Result<FinalConfirmationSnapshot, String> {
    match QUERY_STATE.load(Ordering::Acquire) {
        1 => Err("Loading Final Confirmation data on the game thread".to_owned()),
        2 => SNAPSHOT
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "Final Confirmation cache lock failed".to_owned())?
            .clone()
            .ok_or_else(|| "Final Confirmation data has not been loaded".to_owned()),
        -1 => Err(QUERY_ERROR
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "Final Confirmation query error lock failed".to_owned())?
            .clone()
            .unwrap_or_else(|| "Final Confirmation query failed; refresh to retry".to_owned())),
        _ => Err("Final Confirmation data has not been loaded".to_owned()),
    }
}

pub(crate) fn request_refresh_silent() -> Result<(), String> {
    if !is_active() {
        return Err("open Career Start Support Formation (EquipSelect) first".to_owned());
    }
    if QUERY_STATE.load(Ordering::Acquire) == 1 {
        return Ok(());
    }
    QUERY_STATE.store(1, Ordering::Release);
    if let Ok(mut error) = QUERY_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    unsafe { schedule_on_main_thread(run_query_on_main_thread) }.map_err(|error| {
        set_query_error(error.clone());
        error
    })
}

pub(crate) fn request_strategy_change(style: i32) -> Result<(), String> {
    ensure_ui_and_step()?;
    if !(1..=4).contains(&style) {
        return Err("running style ID must be between 1 and 4".to_owned());
    }
    queue_action(PendingAction::SetStrategy(style))
}

pub(crate) fn request_focus_change(focus: i32) -> Result<(), String> {
    ensure_ui_and_step()?;
    if !(0..=2).contains(&focus) {
        return Err("training focus must be Balanced, Stamina, or Sprint".to_owned());
    }
    queue_action(PendingAction::SetFocus(focus))
}

pub(crate) fn action_status() -> (i32, Option<String>) {
    let error = ACTION_ERROR
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|value| value.clone());
    (ACTION_STATE.load(Ordering::Acquire), error)
}

fn ensure_ui_and_step() -> Result<(), String> {
    if !is_active() {
        return Err("open Career Start Support Formation (EquipSelect) first".to_owned());
    }
    Ok(())
}

fn queue_action(action: PendingAction) -> Result<(), String> {
    let mut pending = PENDING_ACTION
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| "Final Confirmation action queue lock failed".to_owned())?;
    if pending.is_some() {
        return Err("a Final Confirmation action is already queued".to_owned());
    }
    *pending = Some(action);
    ACTION_STATE.store(1, Ordering::Release);
    if let Ok(mut error) = ACTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    drop(pending);
    if let Err(error) = unsafe { schedule_on_main_thread(run_pending_action) } {
        set_action_error(error.clone());
        return Err(error);
    }
    Ok(())
}

unsafe fn schedule_on_main_thread(callback: unsafe extern "C" fn()) -> Result<(), String> {
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let get_main_thread: GetMainThreadFn = load_api(get_api, "il2cpp_get_main_thread")
        .ok_or_else(|| "game main thread API unavailable".to_owned())?;
    let schedule: ScheduleOnThreadFn = load_api(get_api, "il2cpp_schedule_on_thread")
        .ok_or_else(|| "game main thread scheduler unavailable".to_owned())?;
    let thread = get_main_thread();
    if thread.is_null() {
        return Err("game main thread unavailable".to_owned());
    }
    schedule(thread, callback);
    Ok(())
}

unsafe extern "C" fn run_query_on_main_thread() {
    crate::telemetry::debug_log("[screen][final] refresh callback entered on game main thread");
    match query_and_export() {
        Ok(snapshot) => {
            if let Ok(mut cache) = SNAPSHOT.get_or_init(|| Mutex::new(None)).lock() {
                *cache = Some(snapshot);
                QUERY_STATE.store(2, Ordering::Release);
                crate::telemetry::debug_log(
                    "[screen][final] final_form.json and agendas.json exported",
                );
            } else {
                set_query_error("Final Confirmation cache lock failed".to_owned());
            }
        }
        Err(error) => set_query_error(error),
    }
}

unsafe extern "C" fn run_pending_action() {
    let action = match PENDING_ACTION.get_or_init(|| Mutex::new(None)).lock() {
        Ok(mut pending) => pending.take(),
        Err(_) => {
            set_action_error("Final Confirmation action queue lock failed".to_owned());
            return;
        }
    };
    let Some(action) = action else {
        set_action_error("queued Final Confirmation action was missing".to_owned());
        return;
    };
    if !is_active() {
        set_action_error(
            "Final Confirmation action cancelled because Career Start Support Formation is not active"
                .to_owned(),
        );
        return;
    }
    let result = match action {
        PendingAction::SetStrategy(style) => set_strategy_live(style),
        PendingAction::SetFocus(focus) => set_focus_live(focus),
        PendingAction::LoadAgenda(deck_num) => load_agenda_live(deck_num),
        PendingAction::SetAgendaRaces => set_agenda_races_live(),
        PendingAction::AddSkill(skill_id) => add_skill_live(skill_id),
        PendingAction::OpenSkillPicker => open_skill_picker_live(),
    };
    match result {
        Ok(()) => {
            ACTION_STATE.store(2, Ordering::Release);
            crate::telemetry::debug_log("[screen][final] queued action completed");
            if let Err(error) = query_and_export().and_then(|snapshot| {
                SNAPSHOT
                    .get_or_init(|| Mutex::new(None))
                    .lock()
                    .map_err(|_| "Final Confirmation cache lock failed".to_owned())
                    .map(|mut cache| *cache = Some(snapshot))
            }) {
                set_action_error(format!(
                    "action succeeded, but refreshing Final Confirmation data failed: {error}"
                ));
            }
        }
        Err(error) => set_action_error(error),
    }
}

unsafe fn query_and_export() -> Result<FinalConfirmationSnapshot, String> {
    crate::telemetry::debug_log("[screen][final] query: resolving current context");
    let context = current_context()?;
    crate::telemetry::debug_log("[screen][final] query: current context resolved");
    let independent_available = !context.idle_start_info.is_null();
    crate::telemetry::debug_log("[screen][final] query: resolving trainee getters");
    let get_card_id: GetIdFn = get_method(context.entry_class, "get_CardId", 0)
        .ok_or_else(|| "Career trainee card ID getter unavailable".to_owned())?;
    let get_scenario_id: GetIdFn = get_method(context.entry_class, "get_ScenarioId", 0)
        .ok_or_else(|| "Career scenario ID getter unavailable".to_owned())?;
    let get_chara_id: GetIdFn = get_method(context.entry_class, "GetCharaId", 0)
        .ok_or_else(|| "Career trainee character getter unavailable".to_owned())?;
    let get_running_style: GetIdFn = get_method(context.entry_class, "get_RunningStyle", 0)
        .ok_or_else(|| "Career running style getter unavailable".to_owned())?;
    let get_legacy: GetLegacyFn =
        get_method(context.entry_class, "GetSuccessionTrainedCharaData", 1)
            .ok_or_else(|| "Career legacy getter unavailable".to_owned())?;
    let get_master_card: GetObjectFn = get_method(context.entry_class, "GetMasterCardData", 0)
        .ok_or_else(|| "Career trainee master card getter unavailable".to_owned())?;
    crate::telemetry::debug_log("[screen][final] query: trainee getters resolved");
    let card_data_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "MasterCardData/CardData",
    )?;
    let get_trainee_name: GetObjectFn = get_method(card_data_class, "get_Charaname", 0)
        .ok_or_else(|| "trainee character name getter unavailable".to_owned())?;
    crate::telemetry::debug_log("[screen][final] query: reading trainee card");
    let trainee_master_card = get_master_card(context.entry);
    if trainee_master_card.is_null() {
        return Err("Career trainee master card data is unavailable".to_owned());
    }
    let trainee_name = managed_string(get_trainee_name(trainee_master_card), context.get_api)?;
    crate::telemetry::debug_log("[screen][final] query: trainee name resolved");
    if trainee_name.trim().is_empty() {
        return Err("Career trainee character name is empty".to_owned());
    }
    let trainee_card_id = get_card_id(context.entry);
    let trainee_chara_id = get_chara_id(context.entry);
    let scenario_id = get_scenario_id(context.entry);
    let running_style = get_running_style(context.entry);

    // SAFETY: Never serialize EntryInfo by reflection: it crashed the game (AV in GameAssembly) on
    // 2026-12-08.
    crate::telemetry::debug_log("[screen][final] query: skipping raw Career entry serialization");
    let entry_json = json!({
        "raw_serialization": "skipped",
        "reason": "EntryInfo reflection serialization can crash the game; required summary fields are exported separately."
    });
    crate::telemetry::debug_log("[screen][final] query: reading legacy selections");
    let legacy_first = get_legacy(context.entry, true);
    let legacy_second = get_legacy(context.entry, false);
    crate::telemetry::debug_log("[screen][final] query: serializing legacy selections");
    let legacy_json = crate::telemetry::serialize_game_objects(&[legacy_first, legacy_second])?;
    crate::telemetry::debug_log("[screen][final] query: summarizing legacy characters");
    let legacy_summary = vec![
        legacy_character_summary(legacy_first, context.get_api, context.image)?,
        legacy_character_summary(legacy_second, context.get_api, context.image)?,
    ];
    crate::telemetry::debug_log("[screen][final] query: trainee and legacy summary resolved");

    let (
        training_focus_index,
        training_focus_id,
        selected_agenda_deck_num,
        agendas,
        prioritized_skills,
        idle_json,
        reserved_json,
        agendas_file,
    ) = if independent_available {
        crate::telemetry::debug_log(
            "[screen][final] query: serializing Independent Training start information",
        );
        let idle_json = first_serialized(
            crate::telemetry::serialize_game_objects(&[context.idle_start_info])?,
            "Independent Training start information",
        )?;
        crate::telemetry::debug_log(
            "[screen][final] query: Independent Training start information serialized",
        );
        let (agendas, selected, agendas_file) =
            serialize_agendas(context.reserved_race_info, context.get_api)?;
        let focus_id = read_i32(context.idle_start_info, IDLE_PARAM_RATE_OFFSET);
        let focus_index = selected_training_focus_index(&context, focus_id)?;
        let skills = read_priority_skills(context.idle_start_info, context.get_api)?;
        let reserved_json = if context.reserved_race_info.is_null() {
            Value::Null
        } else {
            crate::telemetry::debug_log(
                "[screen][final] query: serializing agenda reservation information",
            );
            first_serialized(
                crate::telemetry::serialize_game_objects(&[context.reserved_race_info])?,
                "agenda reservation information",
            )?
        };
        (
            focus_index,
            focus_id,
            selected,
            agendas,
            skills,
            idle_json,
            reserved_json,
            agendas_file,
        )
    } else {
        (
            -1,
            -1,
            0,
            Vec::new(),
            Vec::new(),
            Value::Null,
            Value::Null,
            json!({
                "available": false,
                "source": "TempData.SingleModeData.IdleSingleModeReservedRaceInfoEditing",
                "reason": "Independent Training data is not initialized. Open its mode in the game's Final Confirmation dialog, then refresh."
            }),
        )
    };
    crate::telemetry::debug_log(&format!(
        "[screen][final] query: independent data available={independent_available}"
    ));
    let active_races = if independent_available {
        active_race_pairs(&context)?
    } else {
        Vec::new()
    };

    crate::telemetry::debug_log("[screen][final] query: starting Support Formation snapshot");
    let support_snapshot = super::support_formation::query_for_final_confirmation();
    crate::telemetry::debug_log("[screen][final] query: Support Formation snapshot returned");
    let support_json = match support_snapshot {
        Ok(support) => support_summary(&support),
        Err(error) => json!({ "available": false, "error": error }),
    };
    let support_cards = support_labels(&support_json);
    let event_bonus = json!({
        "status": "not_resolved",
        "characters": [],
        "reason": "The dump shows the final dialog calculating its story-event bonus display in SetupStoryEventBonusContent, but does not expose a stable per-character bonus snapshot through EntryInfo or IdleSingleModeStartInfo."
    });

    let final_form = json!({
        "career_start_step": FINAL_CONFIRMATION_STEP,
        "normal_career": {
            "trainee": {
                "card_id": trainee_card_id,
                "character_id": trainee_chara_id,
                "name": trainee_name.clone()
            },
            "trainee_card_id": trainee_card_id,
            "trainee_chara_id": trainee_chara_id,
            "scenario_id": scenario_id,
            "running_style_id": running_style,
            "legacy": legacy_summary.clone(),
            "legacy_data": legacy_json.clone(),
            "support_formation": support_json.clone(),
            "entry_info": entry_json.clone()
        },
        "independent_training": {
            "available": independent_available,
            "trainee": {
                "card_id": trainee_card_id,
                "character_id": trainee_chara_id,
                "name": trainee_name
            },
            "trainee_card_id": trainee_card_id,
            "trainee_chara_id": trainee_chara_id,
            "scenario_id": scenario_id,
            "running_style_id": running_style,
            "legacy": legacy_summary,
            "legacy_data": legacy_json,
            "support_formation": support_json,
            "training_focus_id": (independent_available).then_some(training_focus_id),
            "selected_agenda_deck_num": (independent_available && selected_agenda_deck_num > 0)
                .then_some(selected_agenda_deck_num),
            "agendas": agendas.iter().map(|agenda| json!({
                "deck_num": agenda.deck_num,
                "name": agenda.name,
                "race_count": agenda.race_count
            })).collect::<Vec<_>>(),
            "prioritized_skills": prioritized_skills.iter().map(|skill| json!({
                "skill_id": skill.skill_id,
                "priority": skill.priority,
                "name": skill.name
            })).collect::<Vec<_>>(),
            "idle_start_info": idle_json,
            "reserved_race_info": reserved_json,
            "entry_info": entry_json
        },
        "event_bonus": event_bonus
    });
    let final_path = crate::telemetry::output_path("final_form.json");
    let agendas_path = crate::telemetry::output_path("agendas.json");
    crate::telemetry::debug_log("[screen][final] query: writing final_form.json and agendas.json");
    if !crate::telemetry::write_json_file(&final_path, final_form, "final_form")
        || !crate::telemetry::write_json_file(&agendas_path, agendas_file, "agendas")
    {
        return Err(
            "failed to write Final Confirmation JSON exports; see AgnesPlugin.log".to_owned(),
        );
    }

    Ok(FinalConfirmationSnapshot {
        trainee_card_id,
        trainee_chara_id,
        scenario_id,
        running_style,
        independent_available,
        training_focus: training_focus_index,
        agendas,
        selected_agenda_deck_num,
        active_races,
        prioritized_skills,
        support_cards,
    })
}

unsafe fn legacy_character_summary(
    legacy: *mut c_void,
    get_api: GetApiFn,
    image: *const c_void,
) -> Result<Value, String> {
    if legacy.is_null() {
        return Ok(json!({ "available": false }));
    }
    let legacy_class = get_class(
        get_api,
        image,
        &CString::new("Gallop").unwrap(),
        "WorkTrainedCharaData/TrainedCharaData",
    )?;
    let get_master_chara: GetObjectFn = get_method(legacy_class, "get_MasterCharaData", 0)
        .ok_or_else(|| "legacy character master data getter unavailable".to_owned())?;
    let master_chara = get_master_chara(legacy);
    if master_chara.is_null() {
        return Ok(json!({ "available": false, "reason": "master character data unavailable" }));
    }
    let chara_class = get_class(
        get_api,
        image,
        &CString::new("Gallop").unwrap(),
        "MasterCharaData/CharaData",
    )?;
    let get_name: GetObjectFn = get_method(chara_class, "get_Name", 0)
        .ok_or_else(|| "legacy character name getter unavailable".to_owned())?;
    let name = managed_string(get_name(master_chara), get_api)?;
    if name.trim().is_empty() {
        return Ok(json!({
            "available": false,
            "character_id": read_i32(master_chara, 0x10),
            "reason": "master character name is empty"
        }));
    }
    Ok(json!({
        "available": true,
        "character_id": read_i32(master_chara, 0x10),
        "name": name
    }))
}

pub(crate) unsafe fn selected_scenario_id() -> Option<i32> {
    let (controller, controller_class) = trainees::current_career_controller().ok()?;
    let get_entry: GetObjectFn = get_method(controller_class, "get_Entry", 0)?;
    let entry = get_entry(controller);
    if entry.is_null() {
        return None;
    }
    let get_api = *GET_API.get()?;
    let image = trainees::get_game_image(get_api).ok()?;
    let namespace = CString::new("Gallop").unwrap();
    let entry_class = get_class(
        get_api,
        image,
        &namespace,
        "SingleModeStartViewController/EntryInfo",
    )
    .ok()?;
    let get_scenario_id: GetIdFn = get_method(entry_class, "get_ScenarioId", 0)?;
    let id = get_scenario_id(entry);
    (id > 0).then_some(id)
}

unsafe fn current_context() -> Result<RuntimeContext, String> {
    crate::telemetry::debug_log("[screen][final] context: resolving Career Start controller");
    let (controller, controller_class) =
        trainees::current_career_controller().map_err(str::to_owned)?;
    crate::telemetry::debug_log("[screen][final] context: Career Start controller resolved");
    let get_step: GetIdFn = get_method(controller_class, "get_CurrentStep", 0)
        .ok_or_else(|| "Career Start step getter unavailable".to_owned())?;
    let current_step = get_step(controller);
    crate::telemetry::debug_log(&format!(
        "[screen][final] context: Career Start step={current_step}"
    ));
    if current_step != FINAL_CONFIRMATION_STEP {
        return Err(
            "Final Confirmation controls require Career Start Support Formation (EquipSelect)"
                .to_owned(),
        );
    }
    let get_entry: GetObjectFn = get_method(controller_class, "get_Entry", 0)
        .ok_or_else(|| "Career Start Entry getter unavailable".to_owned())?;
    let entry = get_entry(controller);
    if entry.is_null() {
        return Err("Career Start entry data is unavailable".to_owned());
    }
    crate::telemetry::debug_log("[screen][final] context: Career Start entry resolved");
    let get_api = *GET_API
        .get()
        .ok_or_else(|| "Hachimi API is not initialized".to_owned())?;
    let image = trainees::get_game_image(get_api).map_err(str::to_owned)?;
    crate::telemetry::debug_log("[screen][final] context: game image resolved");
    let namespace = CString::new("Gallop").unwrap();
    let entry_class = get_class(
        get_api,
        image,
        &namespace,
        "SingleModeStartViewController/EntryInfo",
    )?;
    let temp_class = get_class(get_api, image, &namespace, "TempData")?;
    let single_mode_temp_class =
        get_class(get_api, image, &namespace, "TempData/SingleModeTempData")?;
    crate::telemetry::debug_log("[screen][final] context: required game classes resolved");
    let singleton: SingletonFn = load_api(get_api, "il2cpp_get_singleton_like_instance")
        .ok_or_else(|| "IL2CPP singleton API unavailable".to_owned())?;
    let temp_data = singleton(temp_class);
    let single_mode_temp = if temp_data.is_null() {
        std::ptr::null_mut()
    } else {
        read_ptr(temp_data, 0x108)
    };
    crate::telemetry::debug_log(&format!(
        "[screen][final] context: TempData null={}, SingleModeTempData null={}",
        temp_data.is_null(),
        single_mode_temp.is_null()
    ));
    let get_idle_start: GetObjectFn = get_method(
        single_mode_temp_class,
        "get_IdleSingleModeStartInfoEditing",
        0,
    )
    .ok_or_else(|| "Independent Training start data getter unavailable".to_owned())?;
    let get_reserved: GetObjectFn = get_method(
        single_mode_temp_class,
        "get_IdleSingleModeReservedRaceInfoEditing",
        0,
    )
    .ok_or_else(|| "agenda reservation data getter unavailable".to_owned())?;
    crate::telemetry::debug_log("[screen][final] context: data getters resolved");
    let idle_start_info = if single_mode_temp.is_null() {
        std::ptr::null_mut()
    } else {
        crate::telemetry::debug_log(
            "[screen][final] context: reading Independent Training start data",
        );
        get_idle_start(single_mode_temp)
    };
    let reserved_race_info = if single_mode_temp.is_null() {
        std::ptr::null_mut()
    } else {
        crate::telemetry::debug_log("[screen][final] context: reading reserved agenda data");
        get_reserved(single_mode_temp)
    };
    crate::telemetry::debug_log(&format!(
        "[screen][final] context: start info null={}, reserved agenda null={}",
        idle_start_info.is_null(),
        reserved_race_info.is_null()
    ));
    Ok(RuntimeContext {
        entry,
        entry_class,
        get_api,
        image,
        single_mode_temp,
        single_mode_temp_class,
        idle_start_info,
        reserved_race_info,
    })
}

unsafe fn selected_training_focus_index(
    context: &RuntimeContext,
    fallback_focus_id: i32,
) -> Result<i32, String> {
    let Some((dialog, _)) = active_select_mode_dialog(context)? else {
        return Ok(fallback_focus_id.clamp(0, 2));
    };
    let idle_tab = read_ptr(dialog, IDLE_TAB_OFFSET);
    if idle_tab.is_null() {
        return Err("Independent Training confirmation tab is unavailable".to_owned());
    }
    let toggle_group = read_ptr(idle_tab, IDLE_PARAM_RATE_TOGGLE_GROUP_OFFSET);
    if toggle_group.is_null() {
        return Err("Training Focus radio group is unavailable".to_owned());
    }
    let class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "ToggleGroupCommon",
    )?;
    let get_selected: unsafe extern "C" fn(*mut c_void) -> i32 = get_method(class, "GetOnIndex", 0)
        .ok_or_else(|| "Training Focus radio selection getter unavailable".to_owned())?;
    let index = get_selected(toggle_group);
    if (0..=2).contains(&index) {
        return Ok(index);
    }
    crate::telemetry::debug_log(&format!(
        "[screen][final] Training Focus radio index unavailable ({index}); using stored ID {fallback_focus_id} for the Hachimi menu"
    ));
    Ok(fallback_focus_id.clamp(0, 2))
}

unsafe fn set_strategy_live(style: i32) -> Result<(), String> {
    let context = current_context()?;
    let set_style = get_method::<unsafe extern "C" fn(*mut c_void, i32)>(
        context.entry_class,
        "set_RunningStyle",
        1,
    )
    .ok_or_else(|| "Career running style setter unavailable".to_owned())?;
    set_style(context.entry, style);
    if let Some((dialog, _)) = active_select_mode_dialog(&context)? {
        let normal_tab = read_ptr(dialog, NORMAL_TAB_OFFSET);
        if !normal_tab.is_null() && read_bool(dialog, NORMAL_TAB_INIT_OFFSET) {
            let normal_tab_class = get_class(
                context.get_api,
                context.image,
                &CString::new("Gallop").unwrap(),
                "PartsSingleModeStartConfirmEntryNormalTabItem",
            )?;
            let update: unsafe extern "C" fn(*mut c_void) =
                get_method(normal_tab_class, "UpdateOnShow", 0).ok_or_else(|| {
                    "Normal Career confirmation refresh method unavailable".to_owned()
                })?;
            update(normal_tab);
            crate::telemetry::debug_log("[screen][final] refreshed Normal Career Strategy display");
        } else {
            crate::telemetry::debug_log(
                "[screen][final] Normal Career tab not set up: display refresh skipped",
            );
        }

        let idle_tab = read_ptr(dialog, IDLE_TAB_OFFSET);
        if !idle_tab.is_null() && read_bool(dialog, IDLE_TAB_INIT_OFFSET) {
            let idle_tab_class = get_class(
                context.get_api,
                context.image,
                &CString::new("Gallop").unwrap(),
                "PartsSingleModeStartConfirmEntryIdleTabItem",
            )?;
            let update: unsafe extern "C" fn(*mut c_void) =
                get_method(idle_tab_class, "UpdateOnShow", 0).ok_or_else(|| {
                    "Independent Training confirmation refresh method unavailable".to_owned()
                })?;
            update(idle_tab);
            crate::telemetry::debug_log(
                "[screen][final] refreshed Independent Training Strategy display",
            );
        }
    }
    crate::telemetry::debug_log(&format!(
        "[screen][final] running style changed to ID {style}"
    ));
    Ok(())
}

unsafe fn set_focus_live(focus: i32) -> Result<(), String> {
    if !(0..=2).contains(&focus) {
        return Err(format!("invalid Training Focus index: {focus}"));
    }
    let context = current_context()?;
    let (dialog, _view_model) = active_select_mode_dialog(&context)?.ok_or_else(|| {
        "open the game's Independent Training confirmation dialog before changing training focus"
            .to_owned()
    })?;
    let idle_tab = read_ptr(dialog, IDLE_TAB_OFFSET);
    if idle_tab.is_null() {
        return Err("Independent Training confirmation tab is unavailable".to_owned());
    }
    if context.idle_start_info.is_null() {
        return Err("Independent Training data is not initialized".to_owned());
    }
    if !read_bool(dialog, IDLE_TAB_INIT_OFFSET) {
        return Err(
            "Independent Training tab is not shown yet: select it in Final Confirmation first"
                .to_owned(),
        );
    }
    let toggle_group = read_ptr(idle_tab, IDLE_PARAM_RATE_TOGGLE_GROUP_OFFSET);
    if toggle_group.is_null() {
        return Err("Training Focus radio group is unavailable".to_owned());
    }
    let toggle_group_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "ToggleGroupCommon",
    )?;
    let select: unsafe extern "C" fn(*mut c_void, i32) =
        get_method(toggle_group_class, "SetToggleOnFromNumber", 1)
            .ok_or_else(|| "Training Focus radio selection method unavailable".to_owned())?;
    let get_selected: unsafe extern "C" fn(*mut c_void) -> i32 =
        get_method(toggle_group_class, "GetOnIndex", 0)
            .ok_or_else(|| "Training Focus radio selection getter unavailable".to_owned())?;
    let previous_radio_index = get_selected(toggle_group);
    crate::telemetry::debug_log(&format!(
        "[screen][final] Training Focus radio change requested: previous={previous_radio_index}, target={focus}"
    ));
    select(toggle_group, focus);
    let selected_radio_index = get_selected(toggle_group);
    crate::telemetry::debug_log(&format!(
        "[screen][final] Training Focus radio index after selection: {selected_radio_index}"
    ));

    let idle_tab_class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "PartsSingleModeStartConfirmEntryIdleTabItem",
    )?;

    let on_radio: unsafe extern "C" fn(*mut c_void, i32) =
        get_method(idle_tab_class, "<SetupParamRate>b__35_0", 1).ok_or_else(|| {
            "Training Focus radio callback unavailable (game update?): focus not changed".to_owned()
        })?;
    let update: unsafe extern "C" fn(*mut c_void) = get_method(idle_tab_class, "UpdateOnShow", 0)
        .ok_or_else(|| {
        "Independent Training confirmation refresh method unavailable".to_owned()
    })?;
    let id_before = read_i32(context.idle_start_info, IDLE_PARAM_RATE_OFFSET);
    on_radio(idle_tab, focus);
    update(idle_tab);
    crate::telemetry::debug_log(&format!(
        "[screen][final] Training Focus param rate set ID {id_before} -> {}",
        read_i32(context.idle_start_info, IDLE_PARAM_RATE_OFFSET)
    ));
    crate::telemetry::debug_log("[screen][final] refreshed Independent Training tab display");
    let displayed_index = get_selected(toggle_group);
    let stored_focus_id = read_i32(context.idle_start_info, IDLE_PARAM_RATE_OFFSET);
    if displayed_index != focus {
        return Err(format!(
            "Training Focus radio did not stay selected after refresh: radio={displayed_index}, expected={focus}"
        ));
    }
    crate::telemetry::debug_log(&format!(
        "[screen][final] Training Focus radio selected index {focus}; IdleSingleModeStartInfo id={stored_focus_id}"
    ));
    Ok(())
}

unsafe fn read_i32_list(list: *mut c_void) -> Result<Vec<i32>, String> {
    if list.is_null() {
        return Ok(Vec::new());
    }
    let count = read_i32(list, 0x18);
    if !(0..=MAX_PRIORITY_SKILLS as i32).contains(&count) {
        return Err(format!("managed skill list has invalid size: {count}"));
    }
    let items = read_ptr(list, 0x10);
    if count > 0 && items.is_null() {
        return Err("managed skill list has a null backing array".to_owned());
    }
    Ok((0..count as usize)
        .map(|index| {
            ((items as *const u8)
                .add(0x20 + index * std::mem::size_of::<i32>())
                .cast::<i32>())
            .read_unaligned()
        })
        .collect())
}

unsafe fn context_class(context: &RuntimeContext) -> Result<*mut c_void, String> {
    get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "DialogSingleModeStartConfirmEntrySelectModeViewModel",
    )
}

unsafe fn refresh_idle_tab(context: &RuntimeContext) -> Result<(), String> {
    let Some((dialog, _)) = active_select_mode_dialog(context)? else {
        return Ok(());
    };
    let idle_tab = read_ptr(dialog, IDLE_TAB_OFFSET);
    if idle_tab.is_null() {
        return Err("Independent Training confirmation tab is unavailable".to_owned());
    }
    if !read_bool(dialog, IDLE_TAB_INIT_OFFSET) {
        return Err(
            "Independent Training tab is not shown yet: select it in Final Confirmation first"
                .to_owned(),
        );
    }
    let class = get_class(
        context.get_api,
        context.image,
        &CString::new("Gallop").unwrap(),
        "PartsSingleModeStartConfirmEntryIdleTabItem",
    )?;
    let update: unsafe extern "C" fn(*mut c_void) = get_method(class, "UpdateOnShow", 0)
        .ok_or_else(|| "Independent Training confirmation refresh method unavailable".to_owned())?;
    update(idle_tab);
    crate::telemetry::debug_log("[screen][final] refreshed Independent Training tab display");
    Ok(())
}

fn first_serialized(mut values: Vec<Value>, label: &str) -> Result<Value, String> {
    if values.len() != 1 {
        return Err(format!(
            "could not serialize {label}: expected one value, got {}",
            values.len()
        ));
    }
    Ok(values.remove(0))
}

fn support_summary(snapshot: &SupportFormationSnapshot) -> Value {
    let deck = snapshot
        .decks
        .iter()
        .find(|deck| deck.id == snapshot.selected_deck_id);
    let slots = deck
        .map(|deck| {
            deck.slots
                .iter()
                .enumerate()
                .map(|(slot, card_id)| {
                    snapshot
                        .cards
                        .iter()
                        .find(|card| card.id == *card_id)
                        .map(|card| {
                            json!({
                                "slot": slot + 1,
                                "support_card_id": card.id,
                                "character_id": card.chara_id,
                                "character_name": card.name,
                                "card_title": card.title_name,
                                "support_name": card.support_name,
                                "level": card.level,
                                "max_level": card.max_level,
                                "limit_break_count": card.limit_break_count
                            })
                        })
                        .unwrap_or_else(|| json!({ "slot": slot + 1, "support_card_id": card_id }))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let friend = snapshot.selected_friend.as_ref().map(|friend| {
        json!({
            "support_card_id": friend.support_card_id,
            "character_id": friend.chara_id,
            "character_name": friend.name,
            "owner_name": friend.user_name,
            "level": friend.level,
            "limit_break_count": friend.limit_break_count
        })
    });
    json!({
        "available": true,
        "selected_deck_id": snapshot.selected_deck_id,
        "training_character_id": snapshot.training_chara_id,
        "support_cards": slots,
        "friend_card": friend
    })
}

fn support_labels(value: &Value) -> Vec<String> {
    let Some(cards) = value.get("support_cards").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut labels = cards
        .iter()
        .filter_map(|card| {
            let slot = card.get("slot")?.as_u64()?;
            let name = card.get("character_name")?.as_str()?;
            let level = card.get("level").and_then(Value::as_i64);
            Some(match level {
                Some(level) => format!("Slot {slot}: {name} (Lv {level})"),
                None => format!("Slot {slot}: {name}"),
            })
        })
        .collect::<Vec<_>>();
    if let Some(friend) = value.get("friend_card").filter(|friend| !friend.is_null()) {
        if let Some(name) = friend.get("character_name").and_then(Value::as_str) {
            labels.push(format!("Friend: {name}"));
        }
    }
    labels
}

fn set_query_error(error: String) {
    if let Ok(mut stored) = QUERY_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored = Some(error.clone());
    }
    QUERY_STATE.store(-1, Ordering::Release);
    crate::telemetry::debug_log(&format!("[screen][final] query failed: {error}"));
}

fn set_action_error(error: String) {
    ACTION_STATE.store(-1, Ordering::Release);
    if let Ok(mut stored) = ACTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored = Some(error.clone());
    }
    crate::telemetry::debug_log(&format!("[screen][final] action failed: {error}"));
}
