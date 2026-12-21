//! Screen detection and career setup screen actions.

use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::telemetry::GetApiFn;

mod account;
mod catalog;
mod daily;
mod final_confirmation;
mod scenarios;
mod support_formation;
mod trainees;
mod trainer_profile;
mod veterans;
pub(crate) use account::{account_json, career_state_json, current_viewer_id};
pub(crate) use catalog::{
    add_card_looks, card_looks_loaded, load_card_looks, load_skills,
    scenarios_json as catalog_scenarios_json, search_skills, skills_loaded,
    support_cards_json as catalog_support_cards_json,
    support_decks_json as catalog_support_decks_json, trainees_json as catalog_trainees_json,
};
pub(crate) use daily::{
    daily_legend_master, daily_master_missions, daily_status_json, day_change_relogin, missions_daily_json,
    LEGEND_RACE_TICKET_ITEM,
};
pub(crate) use final_confirmation::request_refresh_silent as request_final_confirmation_refresh_silent;
pub(crate) use final_confirmation::FinalConfirmationSnapshot;
pub(crate) use final_confirmation::selected_scenario_id as career_start_scenario_id;
pub(crate) use scenarios::ScenarioChoice;
pub(crate) use support_formation::{request_friend_select_matching, FriendWant};
pub(crate) use support_formation::request_refresh_silent as request_support_formation_refresh_silent;
pub(crate) use support_formation::SupportFormationSnapshot;
pub(crate) use trainees::TraineeChoice;
pub(crate) use trainer_profile::TrainerProfileSnapshot;
pub(crate) use veterans::{VeteranChoice, VeteranChoiceKey, VeteranLists, VeteranSource};

const HOME_TAB_MY_PAGE: i32 = 1;

const FOOTER_MY_PAGE: i32 = 3;

static GET_API: OnceLock<GetApiFn> = OnceLock::new();
static SCENE_API: OnceLock<SceneApi> = OnceLock::new();
static CAREER_START_METHOD: AtomicUsize = AtomicUsize::new(0);

type GetImageFn = unsafe extern "C" fn(*const c_char) -> *const c_void;
type GetClassFn = unsafe extern "C" fn(*const c_void, *const c_char, *const c_char) -> *mut c_void;
type GetMethodFn = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> *mut c_void;
type GetSingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetIdFn = unsafe extern "C" fn(*mut c_void) -> i32;
type GetControllerFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ClassGetMethodsFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type ObjectGetClassFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ClassIsAssignableFromFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> bool;
type StaticVoidFn = unsafe extern "C" fn();
type GetObjectFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetHomeTopUiFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type InstanceVoidFn = unsafe extern "C" fn(*mut c_void);
type ChangeViewFn =
    unsafe extern "C" fn(*mut c_void, i32, *mut c_void, *mut c_void, *mut c_void, bool);
type ClassGetNameFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type StaticObjectFn = unsafe extern "C" fn() -> *mut c_void;
type FooterClickFn = unsafe extern "C" fn(*mut c_void, i32);
type GetMainThreadFn = unsafe extern "C" fn() -> *mut c_void;
type ScheduleOnThreadFn = unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn());

#[repr(C)]
struct MethodInfoLayout {
    method_pointer: *const c_void,
    _virtual_method_pointer: *const c_void,
    _invoker_method: *const c_void,
    name: *const c_char,
    _klass: *mut c_void,
    _return_type: *const c_void,
    _parameters: *mut *const c_void,
    _rgctx_data: usize,
    _generic_method: usize,
    _token: u32,
    _flags: u16,
    _iflags: u16,
    _slot: u16,
    _parameters_count: u8,
    generic_flags: u8,
    _padding: u32,
}

#[derive(Clone, Copy)]
struct SceneApi {
    manager_class: usize,
    get_singleton: GetSingletonFn,
    get_scene_id: GetIdFn,
    get_view_id: GetIdFn,
    get_view_controller: GetControllerFn,
    hub_base_class: usize,
    object_get_class: Option<ObjectGetClassFn>,
    class_is_assignable_from: Option<ClassIsAssignableFromFn>,
    get_recursive_view_id: Option<GetIdFn>,
    get_start_step: Option<GetIdFn>,
}

enum ForceHomeOutcome {
    Returned,
    SkippedTitle,
    AlreadyHome,

    SwitchedTab,
}

pub(crate) fn initialize(get_api: GetApiFn) {
    let _ = GET_API.set(get_api);
}

pub(crate) fn active_scenarios() -> Result<Vec<ScenarioChoice>, &'static str> {
    scenarios::active_scenarios()
}

pub(crate) fn request_scenario_refresh() -> Result<(), &'static str> {
    scenarios::request_scenario_refresh()
}

pub(crate) fn request_scenario_switch(id: i32) -> Result<(), &'static str> {
    scenarios::request_switch(id)
}

pub(crate) fn active_trainees() -> Result<Vec<TraineeChoice>, &'static str> {
    trainees::active_trainees()
}

pub(crate) fn request_trainee_refresh() -> Result<(), &'static str> {
    trainees::request_refresh()
}

pub(crate) fn request_trainee_select(card_id: i32) -> Result<(), &'static str> {
    trainees::request_select(card_id)
}

pub(crate) fn selected_trainee_card_id() -> i32 {
    trainees::selected_card_id()
}

pub(crate) fn trainee_selection_status() -> i32 {
    trainees::selection_status()
}

pub(crate) fn trainee_selection_error() -> Option<&'static str> {
    trainees::selection_error()
}

pub(crate) fn active_veteran_lists() -> Result<VeteranLists, &'static str> {
    veterans::active_lists()
}

pub(crate) fn request_veteran_refresh() -> Result<(), &'static str> {
    veterans::request_refresh()
}

pub(crate) fn request_veteran_select(
    source: VeteranSource,
    key: VeteranChoiceKey,
    slot: usize,
) -> Result<(), &'static str> {
    veterans::request_select(source, key, slot)
}

pub(crate) fn veteran_selection_status() -> i32 {
    veterans::selection_status()
}

pub(crate) fn veteran_selection_error() -> Option<&'static str> {
    veterans::selection_error()
}

pub(crate) fn selected_trainer_veteran() -> Option<VeteranChoiceKey> {
    veterans::selected_trainer()
}

pub(crate) fn selected_friend_veteran() -> Option<VeteranChoiceKey> {
    veterans::selected_friend()
}

pub(crate) fn support_formation_snapshot() -> Result<SupportFormationSnapshot, String> {
    support_formation::snapshot()
}

pub(crate) fn final_confirmation_snapshot() -> Result<FinalConfirmationSnapshot, String> {
    final_confirmation::snapshot()
}

pub(crate) fn request_final_strategy_change(style: i32) -> Result<(), String> {
    final_confirmation::request_strategy_change(style)
}

pub(crate) fn request_final_focus_change(focus: i32) -> Result<(), String> {
    final_confirmation::request_focus_change(focus)
}

pub(crate) fn request_final_agenda_load(deck_num: i32) -> Result<(), String> {
    final_confirmation::request_agenda_load(deck_num)
}

pub(crate) fn request_final_agenda_races(races: Vec<(i32, i32)>) -> Result<(), String> {
    final_confirmation::request_agenda_races(races)
}

pub(crate) fn request_final_skill_add(skill_id: i32) -> Result<(), String> {
    final_confirmation::request_skill_add(skill_id)
}

pub(crate) fn request_final_skill_picker() -> Result<(), String> {
    final_confirmation::request_skill_picker()
}

pub(crate) fn final_confirmation_action_status() -> (i32, Option<String>) {
    final_confirmation::action_status()
}

pub(crate) fn request_support_formation_refresh() -> Result<(), String> {
    support_formation::request_refresh()
}

pub(crate) fn request_support_deck_switch(deck_id: i32) -> Result<(), String> {
    support_formation::request_deck_switch(deck_id)
}

pub(crate) fn request_support_card_select(slot: usize, card_id: i32) -> Result<(), String> {
    support_formation::request_card_select(slot, card_id)
}

pub(crate) fn request_support_deck_cards_select(card_ids: [i32; 5]) -> Result<(), String> {
    support_formation::request_deck_cards_select(card_ids)
}

pub(crate) fn request_friend_card_refresh() -> Result<(), String> {
    support_formation::request_friend_refresh()
}

pub(crate) fn support_action_status() -> (i32, Option<String>) {
    support_formation::action_status()
}

pub(crate) fn trainer_profile_snapshot() -> Result<TrainerProfileSnapshot, String> {
    trainer_profile::snapshot()
}

pub(crate) fn request_trainer_profile_refresh() -> Result<(), String> {
    trainer_profile::request_refresh_silent()
}

pub(crate) fn career_start_step() -> Option<i32> {
    unsafe {
        trainees::current_career_controller()
            .and_then(|(controller, class)| {
                let get_step: GetIdFn = get_method(class, "get_CurrentStep", 0)
                    .ok_or("Career Start step getter unavailable")?;
                Ok(get_step(controller))
            })
            .ok()
    }
}

pub(crate) fn career_start_is_open() -> bool {
    current_screen_lines().iter().any(|line| {
        (line.starts_with("Nested view:") || line.starts_with("View:")) && line.ends_with("(1000)")
    })
}

pub(crate) fn goto_career_start() -> Result<(), &'static str> {
    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    unsafe {
        let get_image: GetImageFn = load_api(get_api, "il2cpp_get_assembly_image")
            .ok_or("il2cpp_get_assembly_image is unavailable")?;
        let get_class: GetClassFn =
            load_api(get_api, "il2cpp_get_class").ok_or("il2cpp_get_class is unavailable")?;
        let image_name = CString::new("umamusume").map_err(|_| "invalid assembly name")?;
        let namespace = CString::new("Gallop").map_err(|_| "invalid namespace")?;
        let class_name = CString::new("HomeTrainingButton").map_err(|_| "invalid class name")?;
        let image = get_image(image_name.as_ptr());
        if image.is_null() {
            return Err("umamusume assembly image is unavailable");
        }
        let class = get_class(image, namespace.as_ptr(), class_name.as_ptr());
        if class.is_null() {
            return Err("Gallop.HomeTrainingButton class is unavailable");
        }
        let method: StaticVoidFn = get_method(class, "ChangeSingleModeView", 0)
            .ok_or("HomeTrainingButton.ChangeSingleModeView was not found")?;
        let get_main_thread: GetMainThreadFn = load_api(get_api, "il2cpp_get_main_thread")
            .ok_or("il2cpp_get_main_thread is unavailable")?;
        let schedule_on_thread: ScheduleOnThreadFn = load_api(get_api, "il2cpp_schedule_on_thread")
            .ok_or("il2cpp_schedule_on_thread is unavailable")?;
        let main_thread = get_main_thread();
        if main_thread.is_null() {
            return Err("IL2CPP main thread is unavailable");
        }
        CAREER_START_METHOD.store(method as usize, Ordering::Release);
        schedule_on_thread(main_thread, run_career_start_on_main_thread);
        Ok(())
    }
}

unsafe extern "C" fn run_career_start_on_main_thread() {
    let method = CAREER_START_METHOD.load(Ordering::Acquire);
    if method == 0 {
        return;
    }
    crate::telemetry::debug_log(
        "[screen] calling HomeTrainingButton.ChangeSingleModeView on main thread",
    );
    let method: StaticVoidFn = std::mem::transmute(method);
    method();
    crate::telemetry::debug_log(
        "[screen] HomeTrainingButton.ChangeSingleModeView returned on main thread",
    );
}

pub(crate) fn request_home_career_button_click() -> Result<(), &'static str> {
    let result: Result<(), &'static str> = (|| {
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

        crate::telemetry::debug_log(
            "[screen][career-click] scheduling HomeTrainingButton.OnClick on game main thread",
        );
        unsafe {
            schedule(thread, run_home_career_button_click_on_main_thread);
        }
        Ok(())
    })();
    result
}

unsafe extern "C" fn run_home_career_button_click_on_main_thread() {
    crate::telemetry::debug_log("[screen][career-click] main-thread callback entered");
    match click_home_career_button() {
        Ok(()) => {
            crate::telemetry::debug_log(
                "[screen][career-click] HomeTrainingButton.OnClick returned successfully",
            );
        }
        Err(error) => {
            crate::telemetry::debug_log(&format!(
                "[screen][career-click] failed before OnClick: {error}",
            ));
        }
    }
}

/// Presses the Career button on Home through the game UI.
unsafe fn click_home_career_button() -> Result<(), &'static str> {
    let scene = scene_api().ok_or("SceneManager API unavailable")?;
    let manager = (scene.get_singleton)(scene.manager_class as *mut c_void);
    if manager.is_null() {
        return Err("SceneManager instance unavailable");
    }

    let scene_id = (scene.get_scene_id)(manager);
    let view_id = (scene.get_view_id)(manager);
    crate::telemetry::debug_log(&format!(
        "[screen][career-click] current scene={scene_id}, view={view_id}",
    ));
    if scene_id != 2 || view_id != 101 {
        return Err("Home Career button requires Home hub (scene=2, view=101)");
    }
    let get_nested_view_id = scene
        .get_recursive_view_id
        .ok_or("HubViewControllerBase nested view getter unavailable")?;
    let nested_view_id = get_nested_view_id((scene.get_view_controller)(manager));
    crate::telemetry::debug_log(&format!(
        "[screen][career-click] current nested view={nested_view_id}",
    ));
    if nested_view_id != 100 {
        return Err("Home Career button requires the Home view (nested view=100)");
    }

    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let get_image: GetImageFn =
        load_api(get_api, "il2cpp_get_assembly_image").ok_or("assembly API unavailable")?;
    let get_class: GetClassFn =
        load_api(get_api, "il2cpp_get_class").ok_or("class API unavailable")?;
    let image_name = CString::new("umamusume").map_err(|_| "invalid assembly name")?;
    let namespace = CString::new("Gallop").map_err(|_| "invalid namespace")?;
    let image = get_image(image_name.as_ptr());
    if image.is_null() {
        return Err("umamusume assembly image unavailable");
    }

    let hub_name = CString::new("HubViewControllerBase").map_err(|_| "invalid hub class name")?;
    let home_name = CString::new("HomeViewController").map_err(|_| "invalid home class name")?;
    let my_page_name = CString::new("MyPageHomeTopUI").map_err(|_| "invalid MyPage class name")?;
    let training_button_name =
        CString::new("HomeTrainingButton").map_err(|_| "invalid training button class name")?;
    let hub_class = get_class(image, namespace.as_ptr(), hub_name.as_ptr());
    let home_class = get_class(image, namespace.as_ptr(), home_name.as_ptr());
    let my_page_class = get_class(image, namespace.as_ptr(), my_page_name.as_ptr());
    let training_button_class = get_class(image, namespace.as_ptr(), training_button_name.as_ptr());
    if hub_class.is_null() {
        return Err("HubViewControllerBase class unavailable");
    }
    if home_class.is_null() {
        return Err("HomeViewController class unavailable");
    }
    if my_page_class.is_null() {
        return Err("MyPageHomeTopUI class unavailable");
    }
    if training_button_class.is_null() {
        return Err("HomeTrainingButton class unavailable");
    }

    let mut controller = (scene.get_view_controller)(manager);
    if controller.is_null() {
        return Err("Home hub controller unavailable");
    }

    let get_child: GetObjectFn = get_method(hub_class, "get_ChildCurrentController", 0)
        .ok_or("HubViewControllerBase child controller getter unavailable")?;
    crate::telemetry::debug_log(
        "[screen][career-click] resolving HomeViewController from current hub",
    );
    controller = get_child(controller);
    if controller.is_null() {
        return Err("Home child view controller unavailable");
    }

    let get_current_top_ui: GetObjectFn = get_method(home_class, "get_CurrentTopUI", 0)
        .ok_or("HomeViewController current top UI getter unavailable")?;
    let get_top_ui: GetHomeTopUiFn =
        get_method(home_class, "GetTopUI", 1).ok_or("HomeViewController.GetTopUI was not found")?;
    let my_page_ui = get_top_ui(controller, 1);
    if my_page_ui.is_null() {
        return Err("Home MyPage top UI unavailable");
    }
    let current_top_ui = get_current_top_ui(controller);
    if current_top_ui.is_null() || current_top_ui != my_page_ui {
        return Err("current Home top UI is not MyPageHomeTopUI");
    }

    let get_button: GetObjectFn = get_method(my_page_class, "get_ButtonTraining", 0)
        .ok_or("MyPageHomeTopUI training button getter unavailable")?;
    let button = get_button(my_page_ui);
    if button.is_null() {
        return Err("HomeTrainingButton instance unavailable");
    }
    crate::telemetry::debug_log(&format!(
        "[screen][career-click] HomeTrainingButton instance={:#x}",
        button as usize,
    ));

    let on_click: InstanceVoidFn = get_method(training_button_class, "OnClick", 0)
        .ok_or("HomeTrainingButton.OnClick was not found")?;
    crate::telemetry::debug_log(
        "[screen][career-click] invoking actual HomeTrainingButton.OnClick instance handler",
    );
    on_click(button);
    Ok(())
}

pub(crate) fn request_force_home_hub() -> Result<(), &'static str> {
    let result: Result<(), &'static str> = (|| {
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

        crate::telemetry::debug_log(
            "[screen][force-home] scheduling forced HomeHub navigation on game main thread",
        );
        unsafe {
            schedule(thread, run_force_home_hub_on_main_thread);
        }
        Ok(())
    })();
    result
}

fn home_tab_of_class(class: &str) -> Option<(&'static str, i32)> {
    Some(match class {
        "MyPageHomeTopUI" => ("MyPage", HOME_TAB_MY_PAGE),
        "CharacterHomeTopUI" => ("Character", 2),
        "StoryHomeTopUI" => ("Story", 3),
        "RaceHomeTopUI" => ("Race", 4),
        "GachaHomeTopUI" => ("Gacha", 5),
        "LoginBonusHomeTopUI" => ("LoginBonus", 7),
        "TalkModeHomeTopUI" => ("TalkMode", 8),
        "PosterHomeTopUI" => ("Poster", 9),
        "JukeboxHomeTopUI" => ("Jukebox", 10),
        "ValentineHomeTopUI" => ("Valentine", 11),
        _ => return None,
    })
}

unsafe fn gallop_class(name: &str) -> Option<*mut c_void> {
    let get_api = *GET_API.get()?;
    let get_image: GetImageFn = load_api(get_api, "il2cpp_get_assembly_image")?;
    let get_class: GetClassFn = load_api(get_api, "il2cpp_get_class")?;
    let image_name = CString::new("umamusume").ok()?;
    let namespace = CString::new("Gallop").ok()?;
    let class_name = CString::new(name).ok()?;
    let image = get_image(image_name.as_ptr());
    if image.is_null() {
        return None;
    }
    let class = get_class(image, namespace.as_ptr(), class_name.as_ptr());
    (!class.is_null()).then_some(class)
}

unsafe fn current_home_tab(
    api: &SceneApi,
    hub: *mut c_void,
) -> Result<(String, i32), &'static str> {
    if hub.is_null() {
        return Err("Home hub controller unavailable");
    }
    let get_child: GetObjectFn = get_method(
        api.hub_base_class as *mut c_void,
        "get_ChildCurrentController",
        0,
    )
    .ok_or("HubViewControllerBase child controller getter unavailable")?;
    let home_class =
        gallop_class("HomeViewController").ok_or("HomeViewController class unavailable")?;
    let child = get_child(hub);
    if child.is_null() {
        return Err("Home child view controller unavailable");
    }

    let class_of = |obj: *mut c_void| std::ptr::read_unaligned(obj as *const *mut c_void);
    if class_of(child) != home_class {
        return Err("Home child controller is not HomeViewController");
    }
    let get_current_top_ui: GetObjectFn = get_method(home_class, "get_CurrentTopUI", 0)
        .ok_or("HomeViewController current top UI getter unavailable")?;
    let top_ui = get_current_top_ui(child);
    if top_ui.is_null() {
        return Err("Home top UI not ready");
    }
    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let class_get_name: ClassGetNameFn = load_api_or_resolve(get_api, "il2cpp_class_get_name")
        .ok_or("il2cpp_class_get_name unavailable")?;
    let top_class = class_of(top_ui);
    if top_class.is_null() {
        return Err("Home top UI class unavailable");
    }
    let raw = class_get_name(top_class);
    if raw.is_null() {
        return Err("Home top UI class name unavailable");
    }
    let class = std::ffi::CStr::from_ptr(raw).to_string_lossy();
    Ok(match home_tab_of_class(&class) {
        Some((name, state)) => (name.to_owned(), state),
        None => (class.into_owned(), 0),
    })
}

unsafe fn press_footer_home() -> Result<(), &'static str> {
    let ui_manager = gallop_class("UIManager").ok_or("UIManager class unavailable")?;
    let footer_class = gallop_class("Footer").ok_or("Footer class unavailable")?;
    let get_footer: StaticObjectFn =
        get_method(ui_manager, "get_Footer", 0).ok_or("UIManager.get_Footer was not found")?;
    let footer = get_footer();
    if footer.is_null() {
        return Err("Footer instance unavailable");
    }
    let click: FooterClickFn = get_method(footer_class, "SimulateButtonClick", 1)
        .ok_or("Footer.SimulateButtonClick was not found")?;
    click(footer, FOOTER_MY_PAGE);
    Ok(())
}

unsafe extern "C" fn run_force_home_hub_on_main_thread() {
    crate::telemetry::debug_log("[screen][force-home] main-thread callback entered");
    match force_home_hub() {
        Ok(ForceHomeOutcome::Returned) => {
            crate::telemetry::debug_log(
                "[screen][force-home] SceneManager.ChangeView(HomeHub, force=true) returned",
            );
        }
        Ok(ForceHomeOutcome::SkippedTitle) => {
            crate::telemetry::debug_log("[screen][force-home] skipped: current scene is Title");
        }
        Ok(ForceHomeOutcome::AlreadyHome) => {
            crate::telemetry::debug_log(
                "[screen][force-home] skipped: already at Home view inside HomeHub",
            );
        }
        Ok(ForceHomeOutcome::SwitchedTab) => {
            crate::telemetry::debug_log(
                "[screen][force-home] Footer.SimulateButtonClick(MyPage) returned",
            );
        }
        Err(error) => {
            crate::telemetry::debug_log(&format!(
                "[screen][force-home] navigation failed: {error}",
            ));
        }
    }
}

unsafe fn force_home_hub() -> Result<ForceHomeOutcome, &'static str> {
    let scene = scene_api().ok_or("SceneManager API unavailable")?;
    let manager = (scene.get_singleton)(scene.manager_class as *mut c_void);
    if manager.is_null() {
        return Err("SceneManager instance unavailable");
    }

    let scene_id = (scene.get_scene_id)(manager);
    let view_id = (scene.get_view_id)(manager);
    crate::telemetry::debug_log(&format!(
        "[screen][force-home] current scene={scene_id}, view={view_id}",
    ));
    if scene_id == 1 {
        return Ok(ForceHomeOutcome::SkippedTitle);
    }
    if scene_id == 2 && view_id == 101 {
        let controller = (scene.get_view_controller)(manager);
        if controller.is_null() {
            return Err("Home hub controller unavailable");
        }
        let nested_view_id =
            scene
                .get_recursive_view_id
                .ok_or("Home hub nested view getter unavailable")?(controller);
        crate::telemetry::debug_log(&format!(
            "[screen][force-home] current nested view={nested_view_id}",
        ));
        if nested_view_id == 100 {
            match current_home_tab(scene, controller) {
                Ok((_, HOME_TAB_MY_PAGE)) => return Ok(ForceHomeOutcome::AlreadyHome),
                Ok((tab, _)) => {
                    crate::telemetry::debug_log(&format!(
                        "[screen][force-home] Home is on tab {tab}: pressing the footer Home button",
                    ));
                    press_footer_home()?;
                    return Ok(ForceHomeOutcome::SwitchedTab);
                }
                Err(error) => {
                    crate::telemetry::debug_log(&format!(
                        "[screen][force-home] Home tab unknown ({error}): leaving it as is",
                    ));
                    return Ok(ForceHomeOutcome::AlreadyHome);
                }
            }
        }
    }

    let change_view: ChangeViewFn = get_method(scene.manager_class as *mut c_void, "ChangeView", 5)
        .ok_or("SceneManager.ChangeView with 5 arguments was not found")?;
    crate::telemetry::debug_log(
        "[screen][force-home] calling SceneManager.ChangeView(view=101, force=true)",
    );
    change_view(
        manager,
        101,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        true,
    );
    Ok(ForceHomeOutcome::Returned)
}

pub(crate) unsafe fn scene_view_ids() -> Option<(i32, i32)> {
    let api = scene_api()?;
    let manager = (api.get_singleton)(api.manager_class as *mut c_void);
    if manager.is_null() {
        return None;
    }
    Some(((api.get_scene_id)(manager), (api.get_view_id)(manager)))
}

/// Describes the current scene, view and open dialogs as text lines.
pub(crate) fn current_screen_lines() -> Vec<String> {
    let Some(api) = scene_api() else {
        return vec!["SceneManager API not ready".to_owned()];
    };

    unsafe {
        let manager = (api.get_singleton)(api.manager_class as *mut c_void);
        if manager.is_null() {
            return vec!["Waiting for SceneManager instance".to_owned()];
        }

        let scene_id = (api.get_scene_id)(manager);
        let view_id = (api.get_view_id)(manager);
        let mut lines = vec![
            format!("Scene: {} ({scene_id})", scene_name(scene_id)),
            format!("View: {} ({view_id})", view_name(view_id)),
        ];
        let controller = (api.get_view_controller)(manager);
        if !controller.is_null() {
            let is_hub_controller = match (api.object_get_class, api.class_is_assignable_from) {
                (Some(object_get_class), Some(class_is_assignable_from)) => {
                    let controller_class = object_get_class(controller);
                    !controller_class.is_null()
                        && class_is_assignable_from(
                            api.hub_base_class as *mut c_void,
                            controller_class,
                        )
                }

                _ => scene_id == 2 && view_id == 101,
            };
            if is_hub_controller {
                if let Some(get_recursive_view_id) = api.get_recursive_view_id {
                    let nested_id = get_recursive_view_id(controller);
                    lines.push(format!(
                        "Nested view: {} ({nested_id})",
                        view_name(nested_id)
                    ));
                    if nested_id == 100 {
                        if let Ok((tab, state)) = current_home_tab(api, controller) {
                            lines.push(format!("Home tab: {tab} ({state})"));
                        }
                    }
                }
            }
            if scene_id == 8 && view_id == 1000 {
                if let Some(get_start_step) = api.get_start_step {
                    let step = get_start_step(controller);
                    lines.push(format!(
                        "Career setup step: {} ({step})",
                        start_step_name(step)
                    ));
                }
            }
        }
        lines
    }
}

pub(crate) fn is_title_screen() -> bool {
    current_screen_lines()
        .iter()
        .any(|line| line == "Scene: Title (1)")
}

fn scene_api() -> Option<&'static SceneApi> {
    if let Some(api) = SCENE_API.get() {
        return Some(api);
    }
    let api = match resolve_scene_api() {
        Some(api) => api,
        None => {
            return None;
        }
    };
    let _ = SCENE_API.set(api);
    SCENE_API.get()
}

fn resolve_scene_api() -> Option<SceneApi> {
    let get_api = *GET_API.get()?;
    unsafe {
        let get_image: GetImageFn = load_api(get_api, "il2cpp_get_assembly_image")?;
        let get_class: GetClassFn = load_api(get_api, "il2cpp_get_class")?;
        let get_singleton: GetSingletonFn =
            load_api(get_api, "il2cpp_get_singleton_like_instance")?;
        let object_get_class = load_api(get_api, "il2cpp_object_get_class");
        let class_is_assignable_from = load_api(get_api, "il2cpp_class_is_assignable_from");

        let image_name = CString::new("umamusume").ok()?;
        let namespace = CString::new("Gallop").ok()?;
        let scene_manager_name = CString::new("SceneManager").ok()?;
        let image = get_image(image_name.as_ptr());
        if image.is_null() {
            return None;
        }
        let manager_class = get_class(image, namespace.as_ptr(), scene_manager_name.as_ptr());
        if manager_class.is_null() {
            return None;
        }

        let get_scene_id: GetIdFn = get_method(manager_class, "GetCurrentSceneId", 0)?;
        let get_view_id: GetIdFn = get_method(manager_class, "GetCurrentViewId", 0)?;
        let get_view_controller =
            find_non_generic_controller_method(get_api, manager_class, "GetCurrentViewController")?;
        let hub_class_name = CString::new("HubViewControllerBase").ok()?;
        let hub_class = get_class(image, namespace.as_ptr(), hub_class_name.as_ptr());
        if hub_class.is_null() {
            return None;
        }
        let get_recursive_view_id = if hub_class.is_null() {
            None
        } else {
            get_method(hub_class, "GetCurrentViewIdRecursive", 0)
        };
        let start_controller_name = CString::new("SingleModeStartViewController").ok()?;
        let start_class = get_class(image, namespace.as_ptr(), start_controller_name.as_ptr());
        let get_start_step = if start_class.is_null() {
            None
        } else {
            get_method(start_class, "get_CurrentStep", 0)
        };

        Some(SceneApi {
            manager_class: manager_class as usize,
            get_singleton,
            get_scene_id,
            get_view_id,
            get_view_controller,
            hub_base_class: hub_class as usize,
            object_get_class,
            class_is_assignable_from,
            get_recursive_view_id,
            get_start_step,
        })
    }
}

unsafe fn find_non_generic_controller_method(
    get_api: GetApiFn,
    class: *mut c_void,
    wanted_name: &str,
) -> Option<GetControllerFn> {
    let get_methods: ClassGetMethodsFn = load_api(get_api, "il2cpp_class_get_methods")?;
    let mut iterator: *mut c_void = std::ptr::null_mut();
    for _ in 0..2048 {
        let method = get_methods(class, &mut iterator);
        if method.is_null() {
            break;
        }
        let info = &*(method as *const MethodInfoLayout);
        if info.name.is_null() || info.method_pointer.is_null() {
            continue;
        }
        let name = std::ffi::CStr::from_ptr(info.name).to_string_lossy();
        if name == wanted_name && info.generic_flags & 1 == 0 {
            return Some(std::mem::transmute_copy(&info.method_pointer));
        }
    }
    None
}

unsafe fn load_api<T: Copy>(get_api: GetApiFn, name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let ptr = get_api(name.as_ptr());
    if ptr.is_null() {
        return None;
    }
    Some(std::mem::transmute_copy(&ptr))
}

unsafe fn load_api_or_resolve<T: Copy>(get_api: GetApiFn, name: &str) -> Option<T> {
    if let Some(found) = load_api(get_api, name) {
        return Some(found);
    }
    type ResolveFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    let resolve: ResolveFn = load_api(get_api, "il2cpp_resolve_symbol")?;
    let name_c = CString::new(name).ok()?;
    let ptr = resolve(name_c.as_ptr());
    if ptr.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&ptr))
    }
}

unsafe fn get_method<T: Copy>(class: *mut c_void, name: &str, args: i32) -> Option<T> {
    let get_api = *GET_API.get()?;
    let get_method: GetMethodFn = load_api(get_api, "il2cpp_get_method_addr")?;
    let name_c = CString::new(name).ok()?;
    let method = get_method(class, name_c.as_ptr(), args);
    if method.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&method))
    }
}

fn scene_name(id: i32) -> String {
    match id {
        0 => "None".to_owned(),
        1 => "Title".to_owned(),
        2 => "Home".to_owned(),
        3 => "Race".to_owned(),
        4 => "Live".to_owned(),
        5 => "Story".to_owned(),
        6 => "Gacha".to_owned(),
        7 => "Episode".to_owned(),
        8 => "Career".to_owned(),
        9 => "Out Game".to_owned(),
        10 => "Live Theater".to_owned(),
        11 => "Circle".to_owned(),
        12 => "Daily Race".to_owned(),
        13 => "Legend Race".to_owned(),
        14 => "Team Stadium".to_owned(),
        15 => "Crane Game".to_owned(),
        16 => "Champions".to_owned(),
        17 => "Champions Lobby".to_owned(),
        18 => "Tutorial".to_owned(),
        19 => "Story Event".to_owned(),
        20 => "Challenge Match".to_owned(),
        21 => "Room Match".to_owned(),
        22 => "Practice Race".to_owned(),
        23 => "Training Challenge".to_owned(),
        24 => "Team Building".to_owned(),
        25 => "Fan Raid".to_owned(),
        26 => "Campaign Raffle".to_owned(),
        27 => "Story Movie".to_owned(),
        28 => "Collect Event Map".to_owned(),
        29 => "Collect Raid".to_owned(),
        30 => "Map Event".to_owned(),
        31 => "Factor Research".to_owned(),
        32 => "Heroes".to_owned(),
        33 => "Max".to_owned(),
        _ => "Other".to_owned(),
    }
}

fn view_name(id: i32) -> String {
    match id {
        0 => "None".to_owned(),
        1 => "Splash".to_owned(),
        2 => "Title".to_owned(),
        3 => "Download".to_owned(),
        4 => "Day Change Hub".to_owned(),
        5 => "Special Login Bonus".to_owned(),
        6 => "Tutorial Op Movie".to_owned(),
        7 => "Tutorial Gacha Top".to_owned(),
        8 => "Tutorial Cut In Play".to_owned(),
        9 => "Att".to_owned(),
        20 => "Announce".to_owned(),
        100 => "Home".to_owned(),
        101 => "Home Hub".to_owned(),
        200 => "Live".to_owned(),
        300 => "Gacha Main".to_owned(),
        301 => "Gacha Result".to_owned(),
        400 => "Race Main".to_owned(),
        1000 => "Career Start".to_owned(),
        1100 => "Career Month Start".to_owned(),
        1101 => "Career Main".to_owned(),
        1200 => "Career Paddock".to_owned(),
        1210 => "Career Race Entry".to_owned(),
        1300 => "Career Confirm Complete".to_owned(),
        1301 => "Career Result".to_owned(),
        1400 => "Career Skill Learning".to_owned(),
        1500 => "Career Succession Cut".to_owned(),
        1501 => "Career Succession Event".to_owned(),
        1600 => "Career Scenario Team Race Top".to_owned(),
        1601 => "Career Scenario Team Race Deck".to_owned(),
        1602 => "Career Scenario Team Race Character Select".to_owned(),
        1603 => "Career Scenario Team Race Opponent Select".to_owned(),
        1605 => "Career Scenario Team Race Race List".to_owned(),
        1606 => "Career Scenario Team Race Paddock".to_owned(),
        1607 => "Career Scenario Team Race Grand Result".to_owned(),
        1610 => "Career Scenario Free Shop".to_owned(),
        1620 => "Career Scenario Live Select".to_owned(),
        1621 => "Career Scenario Live Top".to_owned(),
        1630 => "Career Scenario Venus Scenario Race Top".to_owned(),
        1631 => "Career Scenario Venus Scenario Race Paddock".to_owned(),
        3000 => "Story".to_owned(),
        3100 => "Episode Main".to_owned(),
        3101 => "Episode Main Charactercter Select".to_owned(),
        3102 => "Episode Main Unlock Race Cutin".to_owned(),
        3200 => "Episode Charactercter".to_owned(),
        3310 => "Main Story Paddock".to_owned(),
        3400 => "Episode Extra".to_owned(),
        3500 => "Story Movie".to_owned(),
        4000 => "Team Stadium".to_owned(),
        4010 => "Team Stadium Deck Hub".to_owned(),
        4020 => "Team Stadium Deck".to_owned(),
        4030 => "Team Stadium Charactercter Select".to_owned(),
        4040 => "Team Stadium Opponent Select".to_owned(),
        4050 => "Team Stadium Decide".to_owned(),
        4060 => "Team Stadium Race List".to_owned(),
        4070 => "Team Stadium Paddock".to_owned(),
        4080 => "Team Stadium Grand Result".to_owned(),
        4090 => "Team Stadium Race Hub".to_owned(),
        5000 => "Out Game".to_owned(),
        5100 => "Trained Character List".to_owned(),
        5200 => "Friend".to_owned(),
        5210 => "Charactercter Note Top".to_owned(),
        5211 => "Charactercter Note Select".to_owned(),
        5212 => "Charactercter Note Main".to_owned(),
        5213 => "Charactercter Card Limit Break Cut".to_owned(),
        5214 => "Charactercter Note Hub".to_owned(),
        5220 => "Tips Comic".to_owned(),
        5221 => "Tips Character".to_owned(),
        5222 => "Profile Top".to_owned(),
        5223 => "Honor".to_owned(),
        5224 => "Directory".to_owned(),
        5225 => "Gallery".to_owned(),
        5226 => "Talk Gallery".to_owned(),
        5227 => "Dress Change".to_owned(),
        5310 => "Profile Card".to_owned(),
        5312 => "Profile Card Honor".to_owned(),
        5315 => "Photo Library".to_owned(),
        5320 => "Photo Studio".to_owned(),
        5321 => "Photo Studio Play Cut".to_owned(),
        5322 => "Photo Studio View Top".to_owned(),
        5323 => "Photo Studio Character Viewer".to_owned(),
        5400 => "Mission".to_owned(),
        5500 => "Charactercter Card Have List".to_owned(),
        5510 => "Support Card List".to_owned(),
        5520 => "Support Card Have List".to_owned(),
        5530 => "Support Card Waiting Room".to_owned(),
        5540 => "Support Card Deck Edit".to_owned(),
        5550 => "Charactercter Card Catalog".to_owned(),
        5560 => "Charactercter Piece Exchange".to_owned(),
        5600 => "Daily Race".to_owned(),
        5610 => "Daily Race Paddock".to_owned(),
        5620 => "Legend Race".to_owned(),
        5630 => "Legend Race Paddock".to_owned(),
        5650 => "Daily Legend Race Top".to_owned(),
        5700 => "Menu Item".to_owned(),
        5710 => "Live Theater".to_owned(),
        5720 => "Menu Trophy Room".to_owned(),
        5730 => "Menu Shop".to_owned(),
        5800 => "Circle".to_owned(),
        5810 => "Circle Profile Card".to_owned(),
        5900 => "Champions".to_owned(),
        5901 => "Champions Lobby".to_owned(),
        5902 => "Champions Paddock".to_owned(),
        6000 => "Crane Game".to_owned(),
        6100 => "Room Match Hub".to_owned(),
        6101 => "Room Match Top".to_owned(),
        6102 => "Room Match Lobby".to_owned(),
        6103 => "Room Match Charactercter Select".to_owned(),
        6104 => "Room Match Host Entry".to_owned(),
        6105 => "Room Match Guest Entry".to_owned(),
        6106 => "Room Match Paddock".to_owned(),
        6107 => "Room Match Charactercter Entry".to_owned(),
        6108 => "Room Match Race Result".to_owned(),
        6109 => "Room Match Deck Edit".to_owned(),
        6200 => "Practice Race Hub".to_owned(),
        6201 => "Practice Race Top".to_owned(),
        6202 => "Practice Race Select Race".to_owned(),
        6203 => "Practice Race Charactercter Entry".to_owned(),
        6204 => "Practice Race Charactercter Select".to_owned(),
        6205 => "Practice Race Paddock".to_owned(),
        6206 => "Practice Race Result".to_owned(),
        6207 => "Practice Race Deck Edit".to_owned(),
        6300 => "Training Challenge Hub".to_owned(),
        6301 => "Training Challenge Top".to_owned(),
        6302 => "Training Challenge Leading".to_owned(),
        6303 => "Support Card Ranking".to_owned(),
        6600 => "Idle Career Play Cut".to_owned(),
        8100 => "Story Event Hub".to_owned(),
        8101 => "Story Event Top".to_owned(),
        8102 => "Story Event Mission".to_owned(),
        8103 => "Roulette Derby".to_owned(),
        8150 => "Challenge Match Hub".to_owned(),
        8151 => "Challenge Match Top".to_owned(),
        8153 => "Challenge Match Character Select".to_owned(),
        8160 => "Challenge Match Paddock".to_owned(),
        8200 => "Transfer Event".to_owned(),
        8250 => "Team Building Hub".to_owned(),
        8251 => "Team Building Top".to_owned(),
        8252 => "Team Building Opponent Select".to_owned(),
        8253 => "Team Building My Team Info".to_owned(),
        8254 => "Team Building Captain Select".to_owned(),
        8255 => "Team Building Scout".to_owned(),
        8256 => "Team Building Vs Cutin".to_owned(),
        8257 => "Team Building Collection".to_owned(),
        8258 => "Team Building First Transition".to_owned(),
        8260 => "Team Building Paddock".to_owned(),
        8261 => "Team Building Scout Ranking".to_owned(),
        8262 => "Team Building Special Race Opponent Select".to_owned(),
        8263 => "Team Building Ending".to_owned(),
        8270 => "Heroes Hub".to_owned(),
        8271 => "Heroes Opening".to_owned(),
        8272 => "Heroes Top".to_owned(),
        8275 => "Heroes Team Edit".to_owned(),
        8276 => "Heroes Team Member Select".to_owned(),
        8277 => "Heroes Get Skill Event".to_owned(),
        8280 => "Heroes Stage1 Matching Result".to_owned(),
        8281 => "Heroes Stage1 Racing Base".to_owned(),
        8282 => "Heroes Stage1 Grand Result".to_owned(),
        8290 => "Heroes Final Race List".to_owned(),
        8295 => "Heroes Paddock".to_owned(),
        8300 => "Fan Raid".to_owned(),
        8310 => "Collect Event Map Hub".to_owned(),
        8311 => "Collect Event Map".to_owned(),
        8312 => "Collect Event Login Bonus Gallery".to_owned(),
        8320 => "Collect Raid Hub".to_owned(),
        8321 => "Collect Raid Top".to_owned(),
        8322 => "Collect Raid Mission".to_owned(),
        8350 => "Factor Research Hub".to_owned(),
        8351 => "Factor Research Top".to_owned(),
        8352 => "Factor Research Character Select".to_owned(),
        8400 => "Campaign Raffle".to_owned(),
        8401 => "Campaigns Valentine Sp Story".to_owned(),
        8500 => "Map Event".to_owned(),
        9999 => "Max".to_owned(),
        _ => "Other".to_owned(),
    }
}

fn start_step_name(step: i32) -> &'static str {
    match step {
        0 => "Scenario Select",
        1 => "Trainee Select",
        2 => "Succession Select",
        3 => "Support Card Select",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests;
