//! Veteran (legacy parent) lists and selection.

use std::{
    collections::{HashMap, VecDeque},
    ffi::{c_char, CString},
    sync::{
        atomic::{AtomicI32, Ordering},
        Mutex, OnceLock,
    },
};

use super::*;
use crate::telemetry::{read_i32, read_ptr};

const LEGACY_SELECT_STEP: i32 = 2;
const MAX_RECORD_COUNT: i32 = 4096;
const ENTRY_RENTAL_USER_INFO_OFFSET: usize = 0xa0;
const ENTRY_RENTAL_TRAINED_CHARA_OFFSET: usize = 0xa8;
const ENTRY_EVENT_RENTAL_USER_INFO_OFFSET: usize = 0xb0;
const ENTRY_EVENT_RENTAL_TRAINED_CHARA_OFFSET: usize = 0xb8;

static VETERAN_LISTS: OnceLock<Mutex<VeteranLists>> = OnceLock::new();
static VETERAN_LISTS_STATE: AtomicI32 = AtomicI32::new(0);
static VETERAN_LISTS_ERROR: OnceLock<Mutex<Option<&'static str>>> = OnceLock::new();
static SELECTION_STATE: OnceLock<Mutex<SelectionState>> = OnceLock::new();
static PENDING_SELECTIONS: OnceLock<Mutex<VecDeque<PendingSelection>>> = OnceLock::new();
static SELECTION_STATUS: AtomicI32 = AtomicI32::new(0);
static SELECTION_ERROR: OnceLock<Mutex<Option<&'static str>>> = OnceLock::new();

type GetStepUiFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type GetRecordIdFn = unsafe extern "C" fn(*mut c_void) -> i32;
type GetRecordViewerIdFn = unsafe extern "C" fn(*mut c_void) -> i64;
type GetRecordNameFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type OnDecideSuccessionFn = unsafe extern "C" fn(*mut c_void, bool, *mut c_void, bool);
type GetSuccessionDataFn = unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void;
type ArrayLengthFn = unsafe extern "C" fn(*mut c_void) -> u32;
type ResolveSymbolFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type StringCharsFn = unsafe extern "C" fn(*mut c_void) -> *const u16;
type StringLengthFn = unsafe extern "C" fn(*mut c_void) -> i32;
type IntArgIntFn = unsafe extern "C" fn(*mut c_void, i32) -> i32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VeteranSource {
    Trainer,
    Friend,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct VeteranChoiceKey {
    pub trained_chara_id: i32,
    pub viewer_id: i64,
    pub is_event_rental: bool,
}

#[derive(Clone)]
pub(crate) struct VeteranChoice {
    pub key: VeteranChoiceKey,
    pub label: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RentalInfo {
    pub scenario_id: i32,

    pub remain: i32,

    pub max: i32,
}

#[derive(Clone, Default)]
pub(crate) struct VeteranLists {
    pub trainer: Vec<VeteranChoice>,
    pub friend: Vec<VeteranChoice>,
    pub rental: Option<RentalInfo>,

    pub rental_error: Option<String>,
}

struct LiveChoice {
    choice: VeteranChoice,
    data: *mut c_void,
}

struct LiveLists {
    trainer: Vec<LiveChoice>,
    friend: Vec<LiveChoice>,
    rental: Result<RentalInfo, String>,
}

#[derive(Default)]
struct SelectionState {
    slots: [Option<VeteranSource>; 2],
    trainer: Option<VeteranChoiceKey>,
    friend: Option<VeteranChoiceKey>,
}

struct PendingSelection {
    source: VeteranSource,
    key: VeteranChoiceKey,
    slot: usize,
}

pub(crate) fn active_lists() -> Result<VeteranLists, &'static str> {
    match VETERAN_LISTS_STATE.load(Ordering::Acquire) {
        1 => VETERAN_LISTS
            .get_or_init(|| Mutex::new(VeteranLists::default()))
            .lock()
            .map(|lists| lists.clone())
            .map_err(|_| "veteran list cache lock failed"),
        2 => Err("veteran lists are loading on the game thread"),
        -1 => Err(VETERAN_LISTS_ERROR
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "veteran list error lock failed")?
            .unwrap_or("veteran list query failed; press Refresh veterans to retry")),
        _ => Err("veteran lists have not been loaded"),
    }
}

pub(crate) fn request_refresh() -> Result<(), &'static str> {
    if !legacy_select_step_is_active() {
        return Err("open Career Start Legacy Select before loading veterans");
    }
    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let get_main_thread: GetMainThreadFn = unsafe {
        load_api(get_api, "il2cpp_get_main_thread").ok_or("main thread API unavailable")?
    };
    let schedule: ScheduleOnThreadFn = unsafe {
        load_api(get_api, "il2cpp_schedule_on_thread").ok_or("thread scheduler unavailable")?
    };
    let thread = unsafe { get_main_thread() };
    if thread.is_null() {
        return Err("game main thread unavailable");
    }
    if VETERAN_LISTS_STATE.load(Ordering::Acquire) == 2 {
        return Ok(());
    }
    VETERAN_LISTS_STATE.store(2, Ordering::Release);
    if let Ok(mut error) = VETERAN_LISTS_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    crate::telemetry::debug_log(
        "[screen][veteran] Career Start Legacy Select query queued on game main thread",
    );
    unsafe { schedule(thread, query_veterans_on_main_thread) };
    Ok(())
}

pub(crate) fn request_select(
    source: VeteranSource,
    key: VeteranChoiceKey,
    slot: usize,
) -> Result<(), &'static str> {
    if slot >= 2 {
        return Err("Legacy slot must be 1 or 2");
    }
    if !legacy_select_step_is_active() {
        return Err("veteran selection requires Career Start Legacy Select");
    }
    let lists = active_lists()?;
    let available = match source {
        VeteranSource::Trainer => lists.trainer,
        VeteranSource::Friend => lists.friend,
    };
    if !available.iter().any(|choice| choice.key == key) {
        return Err("selected veteran is not in the current Legacy Select list; refresh veterans");
    }

    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let get_main_thread: GetMainThreadFn = unsafe {
        load_api(get_api, "il2cpp_get_main_thread").ok_or("main thread API unavailable")?
    };
    let schedule: ScheduleOnThreadFn = unsafe {
        load_api(get_api, "il2cpp_schedule_on_thread").ok_or("thread scheduler unavailable")?
    };
    let thread = unsafe { get_main_thread() };
    if thread.is_null() {
        return Err("game main thread unavailable");
    }
    let mut pending = PENDING_SELECTIONS
        .get_or_init(|| Mutex::new(VecDeque::new()))
        .lock()
        .map_err(|_| "veteran selection queue lock failed")?;
    pending.push_back(PendingSelection { source, key, slot });
    drop(pending);
    SELECTION_STATUS.store(1, Ordering::Release);
    if let Ok(mut error) = SELECTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] selection queued: source={source:?}, trained_chara_id={}, viewer_id={}, event_rental={}, slot={}",
        key.trained_chara_id, key.viewer_id, key.is_event_rental, slot + 1,
    ));
    unsafe { schedule(thread, process_pending_selections) };
    Ok(())
}

pub(crate) fn legacy_select_step_is_active() -> bool {
    unsafe {
        let Ok((controller, controller_class)) = trainees::current_career_controller() else {
            return false;
        };
        let Some(get_step) = get_method::<GetIdFn>(controller_class, "get_CurrentStep", 0) else {
            return false;
        };
        get_step(controller) == LEGACY_SELECT_STEP
    }
}

pub(crate) fn selection_status() -> i32 {
    SELECTION_STATUS.load(Ordering::Acquire)
}

pub(crate) fn selection_error() -> Option<&'static str> {
    SELECTION_ERROR
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|error| *error)
}

pub(crate) fn selected_trainer() -> Option<VeteranChoiceKey> {
    SELECTION_STATE
        .get_or_init(|| Mutex::new(SelectionState::default()))
        .lock()
        .ok()
        .and_then(|state| state.trainer)
}

pub(crate) fn selected_friend() -> Option<VeteranChoiceKey> {
    SELECTION_STATE
        .get_or_init(|| Mutex::new(SelectionState::default()))
        .lock()
        .ok()
        .and_then(|state| state.friend)
}

unsafe extern "C" fn query_veterans_on_main_thread() {
    crate::telemetry::debug_log("[screen][veteran] query callback entered on game main thread");
    match query_live_lists() {
        Ok(live) => {
            let (rental, rental_error) = match live.rental {
                Ok(info) => (Some(info), None),
                Err(error) => (None, Some(error)),
            };
            let lists = VeteranLists {
                trainer: live.trainer.into_iter().map(|entry| entry.choice).collect(),
                friend: live.friend.into_iter().map(|entry| entry.choice).collect(),
                rental,
                rental_error,
            };
            let trainer_count = lists.trainer.len();
            let friend_count = lists.friend.len();
            match VETERAN_LISTS
                .get_or_init(|| Mutex::new(VeteranLists::default()))
                .lock()
            {
                Ok(mut cache) => {
                    *cache = lists;
                    VETERAN_LISTS_STATE.store(1, Ordering::Release);
                    crate::telemetry::debug_log(&format!(
                        "[screen][veteran] loaded {trainer_count} trainer and {friend_count} friend veteran(s)",
                    ));
                }
                Err(_) => set_list_error("veteran list cache lock failed"),
            }
        }
        Err(error) => set_list_error(error),
    }
}

unsafe extern "C" fn process_pending_selections() {
    loop {
        let pending = match PENDING_SELECTIONS
            .get_or_init(|| Mutex::new(VecDeque::new()))
            .lock()
        {
            Ok(mut queue) => queue.pop_front(),
            Err(_) => {
                set_selection_error("veteran selection queue lock failed");
                return;
            }
        };
        let Some(pending) = pending else {
            return;
        };
        if !legacy_select_step_is_active() {
            set_selection_error("veteran selection cancelled: Legacy Select is no longer active");
            continue;
        }
        match select_veteran(pending) {
            Ok(()) => {
                SELECTION_STATUS.store(2, Ordering::Release);
            }
            Err(error) => set_selection_error(error),
        }
    }
}

/// Reads the veteran lists of the open selection screen.
unsafe fn query_live_lists() -> Result<LiveLists, &'static str> {
    crate::telemetry::debug_log("[screen][veteran] query: resolving Career Start controller");
    let (controller, controller_class) = trainees::current_career_controller()?;
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] query: controller={:#x}, class={:#x}",
        controller as usize, controller_class as usize,
    ));
    let get_step: GetIdFn = get_method(controller_class, "get_CurrentStep", 0)
        .ok_or("Career Start step getter unavailable")?;
    let current_step = get_step(controller);
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] query: Career Start step={current_step}",
    ));
    if current_step != LEGACY_SELECT_STEP {
        return Err("Career Start is no longer on Legacy Select");
    }

    let get_step_ui: GetStepUiFn =
        get_method(controller_class, "GetStepUI", 1).ok_or("Career step UI getter unavailable")?;
    let step = get_step_ui(controller, LEGACY_SELECT_STEP);
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] query: Legacy Select step UI={:#x}",
        step as usize,
    ));
    if step.is_null() {
        return Err("Career Start Legacy Select UI is not initialized");
    }

    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let image = trainees::get_game_image(get_api)?;
    let namespace = CString::new("Gallop").unwrap();
    let work_manager_class_name = CString::new("WorkDataManager").unwrap();
    let work_trained_data_class_name = CString::new("WorkTrainedCharaData").unwrap();
    let trained_chara_class_name = CString::new("WorkTrainedCharaData/TrainedCharaData").unwrap();
    let work_manager_class =
        trainees::get_class_by_name(get_api, image, &namespace, &work_manager_class_name)?;
    let work_trained_data_class =
        trainees::get_class_by_name(get_api, image, &namespace, &work_trained_data_class_name)?;
    let trained_chara_class =
        trainees::get_class_by_name(get_api, image, &namespace, &trained_chara_class_name)?;
    crate::telemetry::debug_log(
        "[screen][veteran] query: veteran data classes resolved; skipping direct IsEnableSelectSuccession calls",
    );
    let get_id: GetRecordIdFn =
        get_method(trained_chara_class, "get_Id", 0).ok_or("veteran ID getter unavailable")?;
    let get_viewer_id: GetRecordViewerIdFn = get_method(trained_chara_class, "get_ViewerId", 0)
        .ok_or("veteran viewer ID getter unavailable")?;
    let get_name: GetRecordNameFn =
        get_method(trained_chara_class, "get_Name", 0).ok_or("veteran name getter unavailable")?;
    let string_chars: StringCharsFn =
        load_api(get_api, "il2cpp_string_chars").ok_or("IL2CPP string chars unavailable")?;
    let string_length: StringLengthFn =
        load_api(get_api, "il2cpp_string_length").ok_or("IL2CPP string length unavailable")?;

    let get_singleton: GetSingletonFn = load_api(get_api, "il2cpp_get_singleton_like_instance")
        .ok_or("IL2CPP singleton API unavailable")?;
    let work_manager = get_singleton(work_manager_class);
    if work_manager.is_null() {
        return Err("WorkDataManager instance unavailable");
    }
    let get_trained_data: GetObjectFn = get_method(work_manager_class, "get_TrainedCharaData", 0)
        .ok_or("WorkDataManager trained data getter unavailable")?;
    let trained_data = get_trained_data(work_manager);
    if trained_data.is_null() {
        return Err("player veteran data is unavailable");
    }
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] query: WorkTrainedCharaData={:#x}",
        trained_data as usize,
    ));
    let get_list: GetObjectFn = get_method(work_trained_data_class, "get_List", 0)
        .ok_or("player veteran list getter unavailable")?;
    let trainer_list = get_list(trained_data);
    let trainer_items = read_list_items(trainer_list)?;
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] query: player veteran list={:#x}, records={}",
        trainer_list as usize,
        trainer_items.len(),
    ));
    let mut trainer = Vec::new();
    for (index, data) in trainer_items.into_iter().enumerate() {
        if data.is_null() {
            continue;
        }
        crate::telemetry::debug_log(&format!(
            "[screen][veteran] query: reading player veteran index={index}",
        ));
        let id = get_id(data);
        if id <= 0 {
            continue;
        }
        let viewer_id = get_viewer_id(data);
        let name = read_string(get_name(data), string_chars, string_length)
            .unwrap_or_else(|| format!("Veteran {id}"));
        trainer.push(LiveChoice {
            choice: VeteranChoice {
                key: VeteranChoiceKey {
                    trained_chara_id: id,
                    viewer_id,
                    is_event_rental: false,
                },
                label: format!("{name} (ID {id})"),
            },
            data,
        });
    }

    let get_entry: GetObjectFn =
        get_method(controller_class, "get_Entry", 0).ok_or("Career entry getter unavailable")?;
    let entry = get_entry(controller);
    if entry.is_null() {
        return Err("Career Start entry data is unavailable");
    }
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] query: EntryInfo={:#x}",
        entry as usize,
    ));
    let get_array_length: ArrayLengthFn = load_il2cpp_api(get_api, "il2cpp_array_length")
        .ok_or("IL2CPP array length API unavailable")?;
    crate::telemetry::debug_log("[screen][veteran] query: reading friend and rental arrays");
    let rental_names = read_friend_names(
        read_ptr(entry, ENTRY_RENTAL_USER_INFO_OFFSET),
        get_array_length,
        string_chars,
        string_length,
    )?;
    let event_rental_names = read_friend_names(
        read_ptr(entry, ENTRY_EVENT_RENTAL_USER_INFO_OFFSET),
        get_array_length,
        string_chars,
        string_length,
    )?;
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] query: mapped {} rental and {} event-rental user(s)",
        rental_names.len(),
        event_rental_names.len(),
    ));

    let mut friend = Vec::new();
    collect_friend_veterans(
        read_ptr(entry, ENTRY_RENTAL_TRAINED_CHARA_OFFSET),
        &rental_names,
        false,
        get_array_length,
        get_id,
        get_viewer_id,
        get_name,
        string_chars,
        string_length,
        &mut friend,
    )?;
    collect_friend_veterans(
        read_ptr(entry, ENTRY_EVENT_RENTAL_TRAINED_CHARA_OFFSET),
        &event_rental_names,
        true,
        get_array_length,
        get_id,
        get_viewer_id,
        get_name,
        string_chars,
        string_length,
        &mut friend,
    )?;

    let rental = read_rental(controller, entry);
    crate::telemetry::debug_log(&format!("[screen][veteran] query: rental={rental:?}"));
    Ok(LiveLists { trainer, friend, rental })
}

unsafe fn read_rental(controller: *mut c_void, entry: *mut c_void) -> Result<RentalInfo, String> {
    let rt = super::account::Rt::new()?;
    let scenario_id = rt.int(entry, "get_ScenarioId")?;
    let model = rt.ptr(controller, "get_SingleModeStartModel")?;
    if model.is_null() {
        return Err("SingleModeStartViewModel unavailable".into());
    }
    let remain: IntArgIntFn = rt.method(model, "GetRemainRentalCount", 1)?;
    let max: IntArgIntFn = rt.method(model, "GetMaxRentalCount", 1)?;
    Ok(RentalInfo {
        scenario_id,
        remain: remain(model, scenario_id),
        max: max(model, scenario_id),
    })
}

unsafe fn collect_friend_veterans(
    array: *mut c_void,
    player_names: &HashMap<i64, String>,
    is_event_rental: bool,
    array_length: ArrayLengthFn,
    get_id: GetRecordIdFn,
    get_viewer_id: GetRecordViewerIdFn,
    get_name: GetRecordNameFn,
    string_chars: StringCharsFn,
    string_length: StringLengthFn,
    output: &mut Vec<LiveChoice>,
) -> Result<(), &'static str> {
    if array.is_null() {
        return Ok(());
    }
    let count = array_length(array) as usize;
    if count > MAX_RECORD_COUNT as usize {
        return Err("friend veteran array has an invalid size");
    }
    for index in 0..count {
        let data = read_ptr(array, 0x20 + index * std::mem::size_of::<usize>());
        if data.is_null() {
            continue;
        }
        crate::telemetry::debug_log(&format!(
            "[screen][veteran] query: reading friend veteran index={index}, data={:#x}, event_rental={is_event_rental}",
            data as usize,
        ));
        let id = get_id(data);
        let viewer_id = get_viewer_id(data);
        if id <= 0 {
            continue;
        }
        let player_name = player_names
            .get(&viewer_id)
            .cloned()
            .unwrap_or_else(|| format!("Friend {viewer_id}"));
        if !player_names.contains_key(&viewer_id) {
            crate::telemetry::debug_log(&format!(
                "[screen][veteran] friend name unavailable for viewer_id={viewer_id}",
            ));
        }
        let veteran_name = read_string(get_name(data), string_chars, string_length)
            .unwrap_or_else(|| format!("Veteran {id}"));
        let rental_label = if is_event_rental { "Event" } else { "Friend" };
        output.push(LiveChoice {
            choice: VeteranChoice {
                key: VeteranChoiceKey {
                    trained_chara_id: id,
                    viewer_id,
                    is_event_rental,
                },
                label: format!("{player_name} - {veteran_name} ({rental_label}, ID {id})"),
            },
            data,
        });
    }
    Ok(())
}

unsafe fn read_friend_names(
    array: *mut c_void,
    array_length: ArrayLengthFn,
    string_chars: StringCharsFn,
    string_length: StringLengthFn,
) -> Result<HashMap<i64, String>, &'static str> {
    let mut result = HashMap::new();
    if array.is_null() {
        return Ok(result);
    }
    let count = array_length(array) as usize;
    if count > MAX_RECORD_COUNT as usize {
        return Err("friend info array has an invalid size");
    }
    for index in 0..count {
        let user = read_ptr(array, 0x20 + index * std::mem::size_of::<usize>());
        if user.is_null() {
            continue;
        }
        let viewer_id = *((user as *const u8).add(0x10) as *const i64);
        let name = read_string(read_ptr(user, 0x18), string_chars, string_length);
        if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
            result.insert(viewer_id, name);
        }
    }
    Ok(result)
}

unsafe fn read_string(
    string: *mut c_void,
    string_chars: StringCharsFn,
    string_length: StringLengthFn,
) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let length = string_length(string);
    if !(0..=1024).contains(&length) {
        return None;
    }
    let chars = string_chars(string);
    if chars.is_null() || length == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(
        chars,
        length as usize,
    )))
}

unsafe fn load_il2cpp_api<T: Copy>(get_api: GetApiFn, name: &str) -> Option<T> {
    if let Some(api) = load_api(get_api, name) {
        return Some(api);
    }

    let resolver: ResolveSymbolFn = load_api(get_api, "il2cpp_resolve_symbol")?;
    let symbol_name = CString::new(name).ok()?;
    let symbol = resolver(symbol_name.as_ptr());
    if symbol.is_null() {
        crate::telemetry::debug_log(&format!(
            "[screen][veteran] IL2CPP API unavailable through symbol resolver: {name}",
        ));
        return None;
    }

    crate::telemetry::debug_log(&format!(
        "[screen][veteran] resolved IL2CPP API through symbol resolver: {name}",
    ));
    Some(std::mem::transmute_copy(&symbol))
}

unsafe fn read_list_items(list: *mut c_void) -> Result<Vec<*mut c_void>, &'static str> {
    if list.is_null() {
        return Err("player veteran list is unavailable");
    }
    let count = read_i32(list, 0x18);
    if !(0..=MAX_RECORD_COUNT).contains(&count) {
        return Err("player veteran list has an invalid size");
    }
    let items = read_ptr(list, 0x10);
    if count > 0 && items.is_null() {
        return Err("player veteran list storage is unavailable");
    }
    Ok((0..count)
        .map(|index| read_ptr(items, 0x20 + index as usize * std::mem::size_of::<usize>()))
        .collect())
}

unsafe fn select_veteran(pending: PendingSelection) -> Result<(), &'static str> {
    let live = query_live_lists()?;
    let candidate = match pending.source {
        VeteranSource::Trainer => live
            .trainer
            .into_iter()
            .find(|candidate| candidate.choice.key == pending.key),
        VeteranSource::Friend => live
            .friend
            .into_iter()
            .find(|candidate| candidate.choice.key == pending.key),
    }
    .ok_or("selected veteran is no longer selectable in the current Career")?;

    let (controller, controller_class) = trainees::current_career_controller()?;
    let get_step_ui: GetStepUiFn =
        get_method(controller_class, "GetStepUI", 1).ok_or("Career step UI getter unavailable")?;
    let step = get_step_ui(controller, LEGACY_SELECT_STEP);
    if step.is_null() {
        return Err("Career Start Legacy Select UI is no longer available");
    }
    let get_entry: GetObjectFn =
        get_method(controller_class, "get_Entry", 0).ok_or("Career entry getter unavailable")?;
    let entry = get_entry(controller);
    if entry.is_null() {
        return Err("Career Start entry data is unavailable");
    }
    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let image = trainees::get_game_image(get_api)?;
    let namespace = CString::new("Gallop").unwrap();
    let step_class_name = CString::new("SingleModeStartStepSuccessionSelect").unwrap();
    let trained_data_class_name = CString::new("WorkTrainedCharaData/TrainedCharaData").unwrap();
    let step_class = trainees::get_class_by_name(get_api, image, &namespace, &step_class_name)?;
    let trained_data_class =
        trainees::get_class_by_name(get_api, image, &namespace, &trained_data_class_name)?;
    let get_id: GetRecordIdFn =
        get_method(trained_data_class, "get_Id", 0).ok_or("veteran ID getter unavailable")?;
    let get_viewer_id: GetRecordViewerIdFn = get_method(trained_data_class, "get_ViewerId", 0)
        .ok_or("veteran viewer ID getter unavailable")?;
    let get_selected: GetSuccessionDataFn = get_method(
        entry_class(get_api, image, &namespace)?,
        "GetSuccessionTrainedCharaData",
        1,
    )
    .ok_or("selected Legacy getter unavailable")?;
    let slot = pending.slot;
    let is_first = slot == 0;
    let current = get_selected(entry, is_first);
    if !matches_choice(current, pending.key, get_id, get_viewer_id) {
        let decide: OnDecideSuccessionFn = get_method(step_class, "OnDecideSuccession", 3)
            .ok_or("Legacy selection handler unavailable")?;
        decide(step, is_first, candidate.data, pending.key.is_event_rental);
    }

    let selected = get_selected(entry, is_first);
    if !matches_choice(selected, pending.key, get_id, get_viewer_id) {
        return Err("game did not accept the requested Legacy veteran");
    }
    commit_selection(pending.source, pending.key, slot)?;
    crate::telemetry::debug_log(&format!(
        "[screen][veteran] game Legacy selection accepted: source={:?}, trained_chara_id={}, viewer_id={}, slot={}",
        pending.source,
        pending.key.trained_chara_id,
        pending.key.viewer_id,
        if is_first { 1 } else { 2 },
    ));
    Ok(())
}

unsafe fn entry_class(
    get_api: GetApiFn,
    image: *const c_void,
    namespace: &CString,
) -> Result<*mut c_void, &'static str> {
    let name = CString::new("SingleModeStartViewController/EntryInfo").unwrap();
    trainees::get_class_by_name(get_api, image, namespace, &name)
}

unsafe fn matches_choice(
    data: *mut c_void,
    key: VeteranChoiceKey,
    get_id: GetRecordIdFn,
    get_viewer_id: GetRecordViewerIdFn,
) -> bool {
    !data.is_null()
        && get_id(data) == key.trained_chara_id
        && (key.viewer_id == 0 || get_viewer_id(data) == key.viewer_id)
}

fn commit_selection(
    source: VeteranSource,
    key: VeteranChoiceKey,
    slot: usize,
) -> Result<(), &'static str> {
    let mut state = SELECTION_STATE
        .get_or_init(|| Mutex::new(SelectionState::default()))
        .lock()
        .map_err(|_| "veteran selection state lock failed")?;
    apply_selection(&mut state, source, key, slot)
}

fn apply_selection(
    state: &mut SelectionState,
    source: VeteranSource,
    key: VeteranChoiceKey,
    slot: usize,
) -> Result<(), &'static str> {
    if slot >= state.slots.len() {
        return Err("Legacy slot must be 1 or 2");
    }
    if let Some(replaced_source) = state.slots[slot].filter(|assigned| *assigned != source) {
        match replaced_source {
            VeteranSource::Trainer => state.trainer = None,
            VeteranSource::Friend => state.friend = None,
        }
    }
    for assigned in &mut state.slots {
        if *assigned == Some(source) {
            *assigned = None;
        }
    }
    state.slots[slot] = Some(source);
    match source {
        VeteranSource::Trainer => state.trainer = Some(key),
        VeteranSource::Friend => state.friend = Some(key),
    }
    Ok(())
}

fn set_list_error(error: &'static str) {
    if let Ok(mut stored) = VETERAN_LISTS_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored = Some(error);
    }
    VETERAN_LISTS_STATE.store(-1, Ordering::Release);
    crate::telemetry::debug_log(&format!("[screen][veteran] query failed: {error}"));
}

fn set_selection_error(error: &'static str) {
    SELECTION_STATUS.store(-1, Ordering::Release);
    if let Ok(mut stored) = SELECTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored = Some(error);
    }
    crate::telemetry::debug_log(&format!("[screen][veteran] selection failed: {error}"));
}

#[cfg(test)]
mod tests;
