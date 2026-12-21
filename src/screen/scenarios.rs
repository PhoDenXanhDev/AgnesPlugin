//! Career scenario list and scenario switching.

use std::ffi::CString;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

use super::*;

static SCENARIOS: OnceLock<Mutex<Vec<ScenarioChoice>>> = OnceLock::new();
static SCENARIOS_LOADED: AtomicI32 = AtomicI32::new(0);
static PENDING_SCENARIO_ID: AtomicScenarioId = AtomicI32::new(0);

type GetMasterScenarioFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetScenarioFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type IsInTermFn = unsafe extern "C" fn(*mut c_void) -> bool;
type GetScenarioNameFn = unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void;
type StringCharsFn = unsafe extern "C" fn(*mut c_void) -> *const u16;
type StringLengthFn = unsafe extern "C" fn(*mut c_void) -> i32;
type GetChildControllerFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GetStepUiFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
type CreateListItemDataFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type OnSelectScenarioFn = unsafe extern "C" fn(*mut c_void, i32, *mut c_void);
type AtomicScenarioId = AtomicI32;

#[derive(Clone)]
pub(crate) struct ScenarioChoice {
    pub id: i32,
    pub sort_id: i32,
    pub name: String,
}

pub(crate) fn active_scenarios() -> Result<Vec<ScenarioChoice>, &'static str> {
    let cache = SCENARIOS.get_or_init(|| Mutex::new(Vec::new()));
    match SCENARIOS_LOADED.load(Ordering::Acquire) {
        1 => cache
            .lock()
            .map(|items| items.clone())
            .map_err(|_| "scenario cache lock failed"),
        2 => Err("scenario list is loading on the game thread"),
        -1 => Err("scenario query failed; press Refresh scenarios to retry"),
        _ => Err("scenario list has not been loaded"),
    }
}

pub(crate) fn request_scenario_refresh() -> Result<(), &'static str> {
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
    let current = SCENARIOS_LOADED.load(Ordering::Acquire);
    if current == 2 {
        return Ok(());
    }
    SCENARIOS_LOADED.store(2, Ordering::Release);
    crate::telemetry::debug_log(
        "[screen][scenario] active scenario query queued on game main thread",
    );
    unsafe {
        schedule(thread, query_scenarios_on_main_thread);
    }
    Ok(())
}

unsafe extern "C" fn query_scenarios_on_main_thread() {
    crate::telemetry::debug_log("[screen][scenario] query callback entered on game main thread");
    match query_active_scenarios() {
        Ok(items) if !items.is_empty() => {
            let count = items.len();
            match SCENARIOS.get_or_init(|| Mutex::new(Vec::new())).lock() {
                Ok(mut cache) => {
                    *cache = items;
                    SCENARIOS_LOADED.store(1, Ordering::Release);
                    crate::telemetry::debug_log(&format!(
                        "[screen][scenario] query completed: {count} active scenarios"
                    ));
                }
                Err(_) => {
                    SCENARIOS_LOADED.store(-1, Ordering::Release);
                    crate::telemetry::debug_log("[screen][scenario] cache lock failed after query");
                }
            }
        }
        Ok(_) => {
            SCENARIOS_LOADED.store(-1, Ordering::Release);
            crate::telemetry::debug_log(
                "[screen][scenario] query completed with zero active scenarios",
            );
        }
        Err(error) => {
            SCENARIOS_LOADED.store(-1, Ordering::Release);
            crate::telemetry::debug_log(&format!("[screen][scenario] query failed: {error}"));
        }
    }
}

/// Lists the scenarios that can be selected now.
pub(super) unsafe fn query_active_scenarios() -> Result<Vec<ScenarioChoice>, &'static str> {
    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    crate::telemetry::debug_log("[screen][scenario] resolving IL2CPP APIs");
    let image_fn: GetImageFn =
        load_api(get_api, "il2cpp_get_assembly_image").ok_or("assembly API unavailable")?;
    let class_fn: GetClassFn =
        load_api(get_api, "il2cpp_get_class").ok_or("class API unavailable")?;
    let singleton_fn: GetSingletonFn = load_api(get_api, "il2cpp_get_singleton_like_instance")
        .ok_or("singleton API unavailable")?;
    let image_name = CString::new("umamusume").unwrap();
    let namespace = CString::new("Gallop").unwrap();
    let manager_name = CString::new("MasterDataManager").unwrap();
    let master_name = CString::new("MasterSingleModeScenario").unwrap();
    let record_name = CString::new("MasterSingleModeScenario/SingleModeScenario").unwrap();
    let image = image_fn(image_name.as_ptr());
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] assembly image: {:#x}",
        image as usize
    ));
    if image.is_null() {
        return Err("umamusume assembly image unavailable");
    }
    let manager_class = class_fn(image, namespace.as_ptr(), manager_name.as_ptr());
    let master_class = class_fn(image, namespace.as_ptr(), master_name.as_ptr());
    let record_class = class_fn(image, namespace.as_ptr(), record_name.as_ptr());
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] classes manager={:#x}, master={:#x}, record={:#x}",
        manager_class as usize, master_class as usize, record_class as usize
    ));
    if manager_class.is_null() || master_class.is_null() || record_class.is_null() {
        return Err("scenario master classes unavailable");
    }
    let manager = singleton_fn(manager_class);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] MasterDataManager instance: {:#x}",
        manager as usize
    ));
    if manager.is_null() {
        return Err("MasterDataManager instance unavailable");
    }
    let get_master: GetMasterScenarioFn =
        get_method(manager_class, "get_masterSingleModeScenario", 0)
            .ok_or("MasterDataManager scenario getter unavailable")?;
    crate::telemetry::debug_log(
        "[screen][scenario] calling MasterDataManager.get_masterSingleModeScenario",
    );
    let master = get_master(manager);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] scenario master: {:#x}",
        master as usize
    ));
    if master.is_null() {
        return Err("MasterSingleModeScenario is not loaded");
    }
    let get_scenario: GetScenarioFn =
        get_method(master_class, "Get", 1).ok_or("scenario Get method unavailable")?;
    let is_in_term: IsInTermFn =
        get_method(record_class, "IsInTerm", 0).ok_or("scenario IsInTerm method unavailable")?;
    let get_name: GetScenarioNameFn =
        get_method(record_class, "GetName", 1).ok_or("scenario GetName method unavailable")?;
    let string_chars: StringCharsFn =
        load_api(get_api, "il2cpp_string_chars").ok_or("string chars API unavailable")?;
    let string_length: StringLengthFn =
        load_api(get_api, "il2cpp_string_length").ok_or("string length API unavailable")?;

    let mut found = Vec::new();
    for id in 1..=64 {
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] calling MasterSingleModeScenario.Get({id})"
        ));
        let scenario = get_scenario(master, id);
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] Get({id}) returned {:#x}",
            scenario as usize
        ));
        if scenario.is_null() {
            continue;
        }
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] calling scenario[{id}].IsInTerm"
        ));
        let active = is_in_term(scenario);
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] scenario[{id}].IsInTerm returned {active}"
        ));
        if !active {
            continue;
        }
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] calling scenario[{id}].GetName(false)"
        ));
        let managed_name = get_name(scenario, false);
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] scenario[{id}].GetName returned {:#x}",
            managed_name as usize
        ));
        if managed_name.is_null() {
            continue;
        }
        let length = string_length(managed_name).clamp(0, 512) as usize;
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] scenario[{id}] name length: {length}"
        ));
        let chars = string_chars(managed_name);
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] scenario[{id}] name buffer: {:#x}",
            chars as usize
        ));
        if chars.is_null() {
            continue;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(chars, length));
        if name.trim().is_empty() {
            continue;
        }
        let sort_id = (scenario as *const u8)
            .add(0x14)
            .cast::<i32>()
            .read_unaligned();
        found.push(ScenarioChoice { id, sort_id, name });
    }
    found.sort_by_key(|scenario| scenario.sort_id);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] active career scenarios queried: {}",
        found.len()
    ));
    Ok(found)
}

pub(crate) fn request_switch(id: i32) -> Result<(), &'static str> {
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] preparing switch request for scenario {id}"
    ));
    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    unsafe {
        let get_main_thread: GetMainThreadFn =
            load_api(get_api, "il2cpp_get_main_thread").ok_or("main thread API unavailable")?;
        let schedule: ScheduleOnThreadFn =
            load_api(get_api, "il2cpp_schedule_on_thread").ok_or("thread scheduler unavailable")?;
        let thread = get_main_thread();
        if thread.is_null() {
            return Err("game main thread unavailable");
        }
        PENDING_SCENARIO_ID.store(id, Ordering::Release);
        schedule(thread, switch_scenario_on_main_thread);
    }
    Ok(())
}

unsafe extern "C" fn switch_scenario_on_main_thread() {
    let id = PENDING_SCENARIO_ID.load(Ordering::Acquire);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] main-thread switch callback entered for scenario {id}"
    ));
    match switch_scenario(id) {
        Ok(()) => crate::telemetry::debug_log(
            "[screen] scenario selection dispatched through route selector",
        ),
        Err(error) => {
            crate::telemetry::debug_log(&format!("[screen] scenario switch failed: {error}"))
        }
    }
}

/// Switches the career scenario through the game's scenario selection UI.
unsafe fn switch_scenario(id: i32) -> Result<(), &'static str> {
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] resolving selected scenario {id}"
    ));
    let scenarios = active_scenarios()?;
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] cached active scenario count: {}",
        scenarios.len()
    ));
    let index = scenarios
        .iter()
        .position(|scenario| scenario.id == id)
        .ok_or("scenario is no longer active")?;
    let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
    let scene = scene_api().ok_or("SceneManager is not ready")?;
    let manager = (scene.get_singleton)(scene.manager_class as *mut c_void);
    if manager.is_null() {
        return Err("SceneManager instance unavailable");
    }
    let scene_id = (scene.get_scene_id)(manager);
    let view_id = (scene.get_view_id)(manager);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] current scene={scene_id}, view={view_id}"
    ));
    let mut controller = (scene.get_view_controller)(manager);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] root controller: {:#x}",
        controller as usize
    ));
    if controller.is_null() {
        return Err("view controller unavailable");
    }
    if scene_id == 2 && view_id == 101 {
        let nested_id = scene
            .get_recursive_view_id
            .map(|get_nested| get_nested(controller))
            .unwrap_or(-1);
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] current nested view: {nested_id}"
        ));
        if nested_id != 1000 {
            return Err("open Career Start before switching scenario");
        }
        let get_api = get_api;
        let image_fn: GetImageFn =
            load_api(get_api, "il2cpp_get_assembly_image").ok_or("assembly API unavailable")?;
        let class_fn: GetClassFn =
            load_api(get_api, "il2cpp_get_class").ok_or("class API unavailable")?;
        let image_name = CString::new("umamusume").unwrap();
        let namespace = CString::new("Gallop").unwrap();
        let hub_name = CString::new("HubViewControllerBase").unwrap();
        let image = image_fn(image_name.as_ptr());
        let hub_class = class_fn(image, namespace.as_ptr(), hub_name.as_ptr());
        if hub_class.is_null() {
            return Err("HubViewControllerBase unavailable");
        }
        let get_child: GetChildControllerFn =
            get_method(hub_class, "get_ChildCurrentController", 0)
                .ok_or("HubViewControllerBase child controller getter unavailable")?;
        crate::telemetry::debug_log(
            "[screen][scenario] calling HubViewControllerBase.get_ChildCurrentController",
        );
        controller = get_child(controller);
        crate::telemetry::debug_log(&format!(
            "[screen][scenario] child controller: {:#x}",
            controller as usize
        ));
    } else if !(scene_id == 8 && view_id == 1000) {
        return Err("open Career Start before switching scenario");
    }
    if controller.is_null() {
        return Err("Career Start controller unavailable");
    }

    let image_fn: GetImageFn =
        load_api(get_api, "il2cpp_get_assembly_image").ok_or("assembly API unavailable")?;
    let class_fn: GetClassFn =
        load_api(get_api, "il2cpp_get_class").ok_or("class API unavailable")?;
    let image_name = CString::new("umamusume").unwrap();
    let namespace = CString::new("Gallop").unwrap();
    let controller_name = CString::new("SingleModeStartViewController").unwrap();
    let step_name = CString::new("SingleModeStartStepRouteSelect").unwrap();
    let record_name = CString::new("MasterSingleModeScenario/SingleModeScenario").unwrap();
    let item_name = CString::new("PartsSingleModeRouteSelectListItem/ItemData").unwrap();
    let image = image_fn(image_name.as_ptr());
    let controller_class = class_fn(image, namespace.as_ptr(), controller_name.as_ptr());
    let step_class = class_fn(image, namespace.as_ptr(), step_name.as_ptr());
    let record_class = class_fn(image, namespace.as_ptr(), record_name.as_ptr());
    let item_class = class_fn(image, namespace.as_ptr(), item_name.as_ptr());
    if controller_class.is_null()
        || step_class.is_null()
        || record_class.is_null()
        || item_class.is_null()
    {
        return Err("Career route selector classes unavailable");
    }
    let get_step: GetIdFn = get_method(controller_class, "get_CurrentStep", 0)
        .ok_or("Career step getter unavailable")?;
    crate::telemetry::debug_log(
        "[screen][scenario] calling SingleModeStartViewController.get_CurrentStep",
    );
    let current_step = get_step(controller);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] CurrentStep returned {current_step}"
    ));
    if current_step != 0 {
        return Err("Career Start is not on Scenario Select step");
    }
    let get_step_ui: GetStepUiFn = get_method(controller_class, "GetStepUI", 1)
        .ok_or("Career route step getter unavailable")?;
    let route_step = get_step_ui(controller, 0);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] route selector step: {:#x}",
        route_step as usize
    ));
    if route_step.is_null() {
        return Err("Career route selector is not initialized");
    }
    let scenario_obj = get_scenario_object(get_api, id)?;
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] selected scenario object: {:#x}",
        scenario_obj as usize
    ));
    let create_item: CreateListItemDataFn = get_method(step_class, "CreateListItemData", 1)
        .ok_or("route list item factory unavailable")?;
    crate::telemetry::debug_log(
        "[screen][scenario] calling SingleModeStartStepRouteSelect.CreateListItemData",
    );
    let item = create_item(route_step, scenario_obj);
    crate::telemetry::debug_log(&format!(
        "[screen][scenario] CreateListItemData returned {:#x}",
        item as usize
    ));
    if item.is_null() {
        return Err("route list item could not be created");
    }
    let on_select: OnSelectScenarioFn =
        get_method(step_class, "OnSelect", 2).ok_or("route selector OnSelect unavailable")?;
    crate::telemetry::debug_log(&format!("[screen][scenario] calling SingleModeStartStepRouteSelect.OnSelect(index={index}, item={:#x})", item as usize));
    on_select(route_step, index as i32, item);
    crate::telemetry::debug_log(
        "[screen][scenario] SingleModeStartStepRouteSelect.OnSelect returned",
    );
    let _ = record_class;
    let _ = item_class;
    Ok(())
}

unsafe fn get_scenario_object(get_api: GetApiFn, id: i32) -> Result<*mut c_void, &'static str> {
    let image_fn: GetImageFn =
        load_api(get_api, "il2cpp_get_assembly_image").ok_or("assembly API unavailable")?;
    let class_fn: GetClassFn =
        load_api(get_api, "il2cpp_get_class").ok_or("class API unavailable")?;
    let singleton_fn: GetSingletonFn = load_api(get_api, "il2cpp_get_singleton_like_instance")
        .ok_or("singleton API unavailable")?;
    let image_name = CString::new("umamusume").unwrap();
    let namespace = CString::new("Gallop").unwrap();
    let manager_name = CString::new("MasterDataManager").unwrap();
    let master_name = CString::new("MasterSingleModeScenario").unwrap();
    let image = image_fn(image_name.as_ptr());
    let manager_class = class_fn(image, namespace.as_ptr(), manager_name.as_ptr());
    let master_class = class_fn(image, namespace.as_ptr(), master_name.as_ptr());
    if image.is_null() || manager_class.is_null() || master_class.is_null() {
        return Err("scenario database classes unavailable");
    }
    let manager = singleton_fn(manager_class);
    let get_master: GetMasterScenarioFn =
        get_method(manager_class, "get_masterSingleModeScenario", 0)
            .ok_or("scenario master getter unavailable")?;
    let get_scenario: GetScenarioFn =
        get_method(master_class, "Get", 1).ok_or("scenario Get method unavailable")?;
    let master = get_master(manager);
    if master.is_null() {
        return Err("scenario database is not loaded");
    }
    let scenario = get_scenario(master, id);
    if scenario.is_null() {
        return Err("scenario record no longer exists");
    }
    Ok(scenario)
}
