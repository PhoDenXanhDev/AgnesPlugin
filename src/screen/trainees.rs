//! Trainee list and trainee selection.

use std::ffi::CString;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::telemetry::{read_bool, read_i32, read_ptr};

use super::*;

const CARD_SELECT_STEP: i32 = 1;
const CARD_ID_TYPE: i32 = 1;
const MAX_TRAINEE_COUNT: i32 = 2048;

static TRAINEES: OnceLock<Mutex<Vec<TraineeChoice>>> = OnceLock::new();
static TRAINEES_STATE: AtomicI32 = AtomicI32::new(0);
static TRAINEES_ERROR: OnceLock<Mutex<Option<&'static str>>> = OnceLock::new();
static PENDING_CARD_ID: AtomicI32 = AtomicI32::new(0);
static SELECTED_CARD_ID: AtomicI32 = AtomicI32::new(0);
static SELECTION_STATUS: AtomicI32 = AtomicI32::new(0);
static SELECTION_ERROR: OnceLock<Mutex<Option<&'static str>>> = OnceLock::new();

type GetStepUiFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type GetButtonFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type OnTapCharaListButtonFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type StringCharsFn = unsafe extern "C" fn(*mut c_void) -> *const u16;
type StringLengthFn = unsafe extern "C" fn(*mut c_void) -> i32;

#[derive(Clone)]
pub(crate) struct TraineeChoice {
    pub card_id: i32,
    pub name: String,
}

pub(crate) fn active_trainees() -> Result<Vec<TraineeChoice>, &'static str> {
    match TRAINEES_STATE.load(Ordering::Acquire) {
        1 => TRAINEES
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .map(|items| items.clone())
            .map_err(|_| "trainee list cache lock failed"),
        2 => Err("trainee list is loading on the game thread"),
        -1 => Err(TRAINEES_ERROR
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "trainee list error lock failed")?
            .unwrap_or("trainee list query failed; press Refresh trainees to retry")),
        _ => Err("trainee list has not been loaded"),
    }
}

pub(crate) fn request_refresh() -> Result<(), &'static str> {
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
    if TRAINEES_STATE.load(Ordering::Acquire) == 2 {
        return Ok(());
    }
    TRAINEES_STATE.store(2, Ordering::Release);
    if let Ok(mut error) = TRAINEES_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    crate::telemetry::debug_log("[screen][trainee] trainee list query queued on game main thread");
    unsafe { schedule(thread, query_trainees_on_main_thread) };
    Ok(())
}

pub(crate) fn request_select(card_id: i32) -> Result<(), &'static str> {
    let available = active_trainees()?;
    if !available.iter().any(|trainee| trainee.card_id == card_id) {
        return Err("selected trainee is not in the current trainee list; refresh the list");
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
    PENDING_CARD_ID.store(card_id, Ordering::Release);
    SELECTION_STATUS.store(1, Ordering::Release);
    if let Ok(mut error) = SELECTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *error = None;
    }
    crate::telemetry::debug_log(&format!(
        "[screen][trainee] card selection queued: card_id={card_id}",
    ));
    unsafe { schedule(thread, select_trainee_on_main_thread) };
    Ok(())
}

pub(crate) fn selected_card_id() -> i32 {
    SELECTED_CARD_ID.load(Ordering::Acquire)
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

unsafe extern "C" fn query_trainees_on_main_thread() {
    crate::telemetry::debug_log("[screen][trainee] query callback entered on game main thread");
    match query_trainees() {
        Ok((items, selected_card_id)) if !items.is_empty() => {
            let count = items.len();
            match TRAINEES.get_or_init(|| Mutex::new(Vec::new())).lock() {
                Ok(mut cache) => {
                    *cache = items;
                    SELECTED_CARD_ID.store(selected_card_id, Ordering::Release);
                    TRAINEES_STATE.store(1, Ordering::Release);
                    crate::telemetry::debug_log(&format!(
                        "[screen][trainee] loaded {count} selectable trainees; current card_id={selected_card_id}",
                    ));
                }
                Err(_) => {
                    set_trainee_query_error("trainee list cache lock failed");
                }
            }
        }
        Ok(_) => {
            set_trainee_query_error("no selectable trainees are present in the current card list")
        }
        Err(error) => set_trainee_query_error(error),
    }
}

unsafe extern "C" fn select_trainee_on_main_thread() {
    let card_id = PENDING_CARD_ID.load(Ordering::Acquire);
    crate::telemetry::debug_log(&format!(
        "[screen][trainee] selection callback entered: card_id={card_id}",
    ));
    match select_trainee(card_id) {
        Ok(()) => {
            SELECTED_CARD_ID.store(card_id, Ordering::Release);
            SELECTION_STATUS.store(2, Ordering::Release);
            crate::telemetry::debug_log(&format!(
                "[screen][trainee] game selection handler returned: card_id={card_id}",
            ));
        }
        Err(error) => {
            set_selection_error(error);
        }
    }
}

/// Reads the trainee list of the open selection screen.
unsafe fn query_trainees() -> Result<(Vec<TraineeChoice>, i32), &'static str> {
    let (controller, controller_class) = current_career_controller()?;
    let get_step: GetIdFn = get_method(controller_class, "get_CurrentStep", 0)
        .ok_or("Career Start step getter unavailable")?;
    if get_step(controller) != CARD_SELECT_STEP {
        return Err("open Career Start Trainee Select (CardSelect) before loading trainees");
    }

    let get_step_ui: GetStepUiFn =
        get_method(controller_class, "GetStepUI", 1).ok_or("Career step UI getter unavailable")?;
    let step = get_step_ui(controller, CARD_SELECT_STEP);
    if step.is_null() {
        return Err("Career Start Trainee Select UI is not initialized");
    }

    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let image = get_game_image(get_api)?;
    let namespace = CString::new("Gallop").unwrap();
    let step_name = CString::new("SingleModeStartStepCardSelect").unwrap();
    let card_list_name = CString::new("PartsCardListVertical").unwrap();
    let character_info_name = CString::new("CharacterButtonInfo").unwrap();
    let master_card_data_name = CString::new("MasterCardData/CardData").unwrap();
    let step_class = get_class_by_name(get_api, image, &namespace, &step_name)?;
    let card_list_class = get_class_by_name(get_api, image, &namespace, &card_list_name)?;
    let info_class = get_class_by_name(get_api, image, &namespace, &character_info_name)?;
    let master_card_data_class =
        get_class_by_name(get_api, image, &namespace, &master_card_data_name)?;

    let get_card_list: GetObjectFn = get_method(step_class, "get__memberCardList", 0)
        .ok_or("Career trainee list getter unavailable")?;
    let member_card_list = get_card_list(step);
    if member_card_list.is_null() {
        return Err("Career trainee list is not initialized");
    }

    let card_list = read_ptr(step, 0x60);
    if card_list.is_null() {
        return Err("Career card list UI is unavailable");
    }
    let get_current_list: GetObjectFn = get_method(card_list_class, "get_CurrentButtonInfoList", 0)
        .ok_or("current Career card list getter unavailable")?;
    let current_list = get_current_list(card_list);
    if current_list.is_null() {
        return Err("current Career card list is not initialized");
    }

    let get_master_card: GetObjectFn = get_method(info_class, "get_MasterCardData", 0)
        .ok_or("trainee card data getter unavailable")?;
    let get_chara_name: GetObjectFn = get_method(master_card_data_class, "get_Charaname", 0)
        .ok_or("trainee name getter unavailable")?;
    let string_chars: StringCharsFn =
        load_api(get_api, "il2cpp_string_chars").ok_or("string chars API unavailable")?;
    let string_length: StringLengthFn =
        load_api(get_api, "il2cpp_string_length").ok_or("string length API unavailable")?;

    let entries = read_list_items(current_list)?;
    let mut trainees = Vec::new();
    for info in entries {
        if info.is_null() || read_i32(info, 0x20) != CARD_ID_TYPE || !read_bool(info, 0x2b) {
            continue;
        }
        let card_id = read_i32(info, 0x10);
        if card_id <= 0 {
            continue;
        }
        let mut name = String::new();
        let master_card = get_master_card(info);
        if !master_card.is_null() {
            let managed_name = get_chara_name(master_card);
            if !managed_name.is_null() {
                let length = string_length(managed_name).clamp(0, 256) as usize;
                let chars = string_chars(managed_name);
                if !chars.is_null() && length > 0 {
                    name = String::from_utf16_lossy(std::slice::from_raw_parts(chars, length));
                }
            }
        }
        if name.trim().is_empty() {
            name = format!("Trainee {card_id}");
            crate::telemetry::debug_log(&format!(
                "[screen][trainee] name unavailable for card_id={card_id}; using ID label",
            ));
        }
        trainees.push(TraineeChoice { card_id, name });
    }

    if trainees.is_empty() {
        return Ok((trainees, 0));
    }
    let get_entry: GetObjectFn =
        get_method(controller_class, "get_Entry", 0).ok_or("Career entry getter unavailable")?;
    let entry = get_entry(controller);
    let selected_card_id = if entry.is_null() {
        0
    } else {
        let entry_class_name = CString::new("SingleModeStartViewController/EntryInfo").unwrap();
        let entry_class = get_class_by_name(get_api, image, &namespace, &entry_class_name)?;
        let get_card_id: GetIdFn = get_method(entry_class, "get_CardId", 0)
            .ok_or("selected trainee ID getter unavailable")?;
        get_card_id(entry)
    };

    Ok((trainees, selected_card_id))
}

unsafe fn select_trainee(card_id: i32) -> Result<(), &'static str> {
    let (controller, controller_class) = current_career_controller()?;
    let get_step: GetIdFn = get_method(controller_class, "get_CurrentStep", 0)
        .ok_or("Career Start step getter unavailable")?;
    if get_step(controller) != CARD_SELECT_STEP {
        return Err("Career Start is no longer on Trainee Select (CardSelect)");
    }
    let get_step_ui: GetStepUiFn =
        get_method(controller_class, "GetStepUI", 1).ok_or("Career step UI getter unavailable")?;
    let step = get_step_ui(controller, CARD_SELECT_STEP);
    if step.is_null() {
        return Err("Career Start Trainee Select UI is not initialized");
    }

    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let image = get_game_image(get_api)?;
    let namespace = CString::new("Gallop").unwrap();
    let step_name = CString::new("SingleModeStartStepCardSelect").unwrap();
    let card_list_name = CString::new("PartsCardListVertical").unwrap();
    let step_class = get_class_by_name(get_api, image, &namespace, &step_name)?;
    let card_list_class = get_class_by_name(get_api, image, &namespace, &card_list_name)?;

    let get_member_list: GetObjectFn = get_method(step_class, "get__memberCardList", 0)
        .ok_or("Career trainee list getter unavailable")?;
    let member_list = get_member_list(step);
    let card_list = read_ptr(step, 0x60);
    if member_list.is_null() || card_list.is_null() {
        return Err("Career trainee list UI is not initialized");
    }
    let get_current_list: GetObjectFn = get_method(card_list_class, "get_CurrentButtonInfoList", 0)
        .ok_or("current Career card list getter unavailable")?;
    let current_list = get_current_list(card_list);
    let entries = read_list_items(current_list)?;
    let info = entries
        .into_iter()
        .find(|info| {
            !info.is_null()
                && read_i32(*info, 0x10) == card_id
                && read_i32(*info, 0x20) == CARD_ID_TYPE
                && read_bool(*info, 0x2b)
        })
        .ok_or("selected trainee is no longer in the current selectable card list")?;

    let get_button: GetButtonFn = get_method(card_list_class, "GetButton", 1)
        .ok_or("Career card button getter unavailable")?;
    let button = get_button(card_list, info);
    if !button.is_null() {
        let on_tap: OnTapCharaListButtonFn = get_method(step_class, "OnTapCharaListButton", 1)
            .ok_or("Career trainee tap handler unavailable")?;
        crate::telemetry::debug_log(&format!(
            "[screen][trainee] invoking game tap handler: card_id={card_id}, button={:#x}",
            button as usize,
        ));
        on_tap(step, button);
    } else {
        crate::telemetry::debug_log(&format!(
            "[screen][trainee] card button is virtualized; applying selection through game step model: card_id={card_id}"
        ));
        let get_entry: GetObjectFn = get_method(controller_class, "get_Entry", 0)
            .ok_or("Career entry getter unavailable")?;
        let entry = get_entry(controller);
        if entry.is_null() {
            return Err("Career entry data is unavailable");
        }
        let entry_class_name = CString::new("SingleModeStartViewController/EntryInfo").unwrap();
        let entry_class = get_class_by_name(get_api, image, &namespace, &entry_class_name)?;
        let get_selected_card: GetIdFn = get_method(entry_class, "get_CardId", 0)
            .ok_or("selected trainee ID getter unavailable")?;
        let update_entry: unsafe extern "C" fn(*mut c_void, *mut c_void, i32) =
            get_method(step_class, "UpdateEntryInfo", 2)
                .ok_or("Career trainee entry update method unavailable")?;
        let load_member: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
            get_method(step_class, "LoadMemberInfo", 2)
                .ok_or("Career trainee display update method unavailable")?;
        let current_card_id = get_selected_card(entry);
        crate::telemetry::debug_log(&format!(
            "[screen][trainee] direct game model update: before_card_id={current_card_id}, requested_card_id={card_id}"
        ));
        update_entry(step, entry, card_id);
        load_member(step, entry, true);
        let selected_after = get_selected_card(entry);
        crate::telemetry::debug_log(&format!(
            "[screen][trainee] direct game model update returned: selected_card_id={selected_after}"
        ));
        if selected_after != card_id {
            return Err("game trainee entry did not accept the requested card ID");
        }
    }
    crate::telemetry::debug_log(&format!(
        "[screen][trainee] selection handler completed: card_id={card_id}"
    ));
    Ok(())
}

pub(super) unsafe fn current_career_controller() -> Result<(*mut c_void, *mut c_void), &'static str>
{
    let scene = scene_api().ok_or("SceneManager API unavailable")?;
    let manager = (scene.get_singleton)(scene.manager_class as *mut c_void);
    if manager.is_null() {
        return Err("SceneManager instance unavailable");
    }
    let scene_id = (scene.get_scene_id)(manager);
    let view_id = (scene.get_view_id)(manager);
    let mut controller = (scene.get_view_controller)(manager);
    if scene_id == 2 && view_id == 101 {
        if controller.is_null() {
            return Err("Home hub controller unavailable");
        }
        let nested_view_id =
            scene
                .get_recursive_view_id
                .ok_or("Home hub nested view getter unavailable")?(controller);
        if nested_view_id != 1000 {
            return Err("Career Start is not the active Home hub view");
        }
        let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
        let image = get_game_image(get_api)?;
        let namespace = CString::new("Gallop").unwrap();
        let hub_name = CString::new("HubViewControllerBase").unwrap();
        let hub_class = get_class_by_name(get_api, image, &namespace, &hub_name)?;
        let get_child: GetObjectFn = get_method(hub_class, "get_ChildCurrentController", 0)
            .ok_or("Home hub child controller getter unavailable")?;
        controller = get_child(controller);
    } else if !(scene_id == 8 && view_id == 1000) {
        return Err("Career Start is not the active view");
    }
    if controller.is_null() {
        return Err("Career Start controller unavailable");
    }

    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let image = get_game_image(get_api)?;
    let namespace = CString::new("Gallop").unwrap();
    let controller_name = CString::new("SingleModeStartViewController").unwrap();
    let controller_class = get_class_by_name(get_api, image, &namespace, &controller_name)?;
    Ok((controller, controller_class))
}

pub(super) unsafe fn get_game_image(get_api: GetApiFn) -> Result<*const c_void, &'static str> {
    let get_image: GetImageFn =
        load_api(get_api, "il2cpp_get_assembly_image").ok_or("assembly API unavailable")?;
    let image_name = CString::new("umamusume").unwrap();
    let image = get_image(image_name.as_ptr());
    if image.is_null() {
        Err("umamusume assembly image unavailable")
    } else {
        Ok(image)
    }
}

pub(super) unsafe fn get_class_by_name(
    get_api: GetApiFn,
    image: *const c_void,
    namespace: &CString,
    class_name: &CString,
) -> Result<*mut c_void, &'static str> {
    let get_class: GetClassFn =
        load_api(get_api, "il2cpp_get_class").ok_or("class API unavailable")?;
    let class = get_class(image, namespace.as_ptr(), class_name.as_ptr());
    if class.is_null() {
        Err("required game class unavailable")
    } else {
        Ok(class)
    }
}

unsafe fn read_list_items(list: *mut c_void) -> Result<Vec<*mut c_void>, &'static str> {
    if list.is_null() {
        return Err("Career trainee list is unavailable");
    }

    let count = read_i32(list, 0x18);
    if count < 0 || count > MAX_TRAINEE_COUNT {
        return Err("Career trainee list has an invalid size");
    }
    let items = read_ptr(list, 0x10);
    if count > 0 && items.is_null() {
        return Err("Career trainee list storage is unavailable");
    }
    let mut entries = Vec::with_capacity(count as usize);
    for index in 0..count {
        entries.push(read_ptr(items, 0x20 + index as usize * 8));
    }
    Ok(entries)
}

fn set_trainee_query_error(error: &'static str) {
    if let Ok(mut stored_error) = TRAINEES_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored_error = Some(error);
    }
    TRAINEES_STATE.store(-1, Ordering::Release);
    crate::telemetry::debug_log(&format!("[screen][trainee] query failed: {error}"));
}

fn set_selection_error(error: &'static str) {
    SELECTION_STATUS.store(-1, Ordering::Release);
    if let Ok(mut stored_error) = SELECTION_ERROR.get_or_init(|| Mutex::new(None)).lock() {
        *stored_error = Some(error);
    }
    crate::telemetry::debug_log(&format!("[screen][trainee] selection failed: {error}"));
}
