//! Installs the plugin's game hooks.

use std::ffi::{c_void, CString};
use std::sync::atomic::Ordering;

use super::*;

pub(crate) type ConnOpenFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void, i32) -> bool;
pub(crate) type ConnQueryFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
pub(crate) type ConnNoArgFn = unsafe extern "C" fn(*mut c_void);
pub(crate) type QueryStepFn = unsafe extern "C" fn(*mut c_void) -> bool;
pub(crate) type QueryGetIntFn = unsafe extern "C" fn(*mut c_void, i32) -> i32;
pub(crate) type QueryGetTextFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Col {
    Int,
    Text,
}

#[derive(Debug, PartialEq)]
pub(crate) enum MasterError {
    NotReady,
    Failed(String),
}

pub(crate) unsafe fn resolve_class(
    api: &Api,
    image_name: &str,
    ns: &str,
    class_name: &str,
) -> Option<*mut c_void> {
    let image = (api.il2cpp_get_assembly_image)(c_str(image_name));
    if image.is_null() {
        return None;
    }
    let klass = (api.il2cpp_get_class)(image, c_str(ns), c_str(class_name));
    if klass.is_null() {
        None
    } else {
        Some(klass)
    }
}

pub(crate) unsafe fn master_rows(
    api: &Api,
    sql: &str,
    cols: &[Col],
) -> Result<Vec<Vec<serde_json::Value>>, MasterError> {
    use serde_json::Value;
    let fail = |m: &str| MasterError::Failed(m.to_owned());
    let Some(conn_class) = resolve_class(
        api,
        "LibNative.Runtime.dll",
        "LibNative.Sqlite3",
        "Connection",
    ) else {
        return Err(MasterError::NotReady);
    };
    let Some(query_class) =
        resolve_class(api, "LibNative.Runtime.dll", "LibNative.Sqlite3", "Query")
    else {
        return Err(MasterError::NotReady);
    };
    let open_addr = (api.il2cpp_get_method_addr)(conn_class, c_str("Open"), 4);
    let query_addr = (api.il2cpp_get_method_addr)(conn_class, c_str("Query"), 1);
    let close_addr = (api.il2cpp_get_method_addr)(conn_class, c_str("CloseDB"), 0);
    let step_addr = (api.il2cpp_get_method_addr)(query_class, c_str("Step"), 0);
    let getint_addr = (api.il2cpp_get_method_addr)(query_class, c_str("GetInt"), 1);
    let gettext_addr = (api.il2cpp_get_method_addr)(query_class, c_str("GetText"), 1);
    let dispose_addr = (api.il2cpp_get_method_addr)(query_class, c_str("Dispose"), 0);
    if [
        open_addr,
        query_addr,
        close_addr,
        step_addr,
        getint_addr,
        gettext_addr,
        dispose_addr,
    ]
    .iter()
    .any(|a| a.is_null())
    {
        return Err(fail("sqlite method resolve failed"));
    }
    let base_ptr = (api.hachimi_get_data_path)();
    if base_ptr.is_null() {
        return Err(fail("hachimi_get_data_path returned null"));
    }
    let base = std::ffi::CStr::from_ptr(base_ptr).to_string_lossy();
    let db_path = format!("{}/master/master.mdb", base);
    let db_path_c = CString::new(db_path.clone()).map_err(|_| fail("invalid master.mdb path"))?;
    let sql_c = CString::new(sql).map_err(|_| fail("invalid SQL"))?;

    let conn = (api.il2cpp_object_new)(conn_class);
    if conn.is_null() {
        return Err(fail("il2cpp_object_new(Connection) returned null"));
    }
    (api.il2cpp_runtime_object_init)(conn);
    let file_str = (api.il2cpp_string_new)(db_path_c.as_ptr());
    let open: ConnOpenFn = std::mem::transmute(open_addr);
    let close: ConnNoArgFn = std::mem::transmute(close_addr);
    if !open(
        conn,
        file_str,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        0,
    ) {
        return Err(MasterError::Failed(format!(
            "sqlite Open failed ({db_path})"
        )));
    }
    let query: ConnQueryFn = std::mem::transmute(query_addr);
    let q = query(conn, (api.il2cpp_string_new)(sql_c.as_ptr()));
    if q.is_null() {
        close(conn);
        return Err(fail("sqlite Query returned null (bad SQL or table)"));
    }
    let step: QueryStepFn = std::mem::transmute(step_addr);
    let getint: QueryGetIntFn = std::mem::transmute(getint_addr);
    let gettext: QueryGetTextFn = std::mem::transmute(gettext_addr);
    let dispose: ConnNoArgFn = std::mem::transmute(dispose_addr);
    let mut rows = Vec::new();
    while step(q) {
        let row = cols
            .iter()
            .enumerate()
            .map(|(i, col)| match col {
                Col::Int => Value::from(getint(q, i as i32)),
                Col::Text => Value::from(read_il2cpp_string(gettext(q, i as i32))),
            })
            .collect();
        rows.push(row);
    }
    dispose(q);
    close(conn);
    Ok(rows)
}

pub(crate) unsafe fn load_skill_names(api: &Api) -> bool {
    let rows = match master_rows(
        api,
        "SELECT \"index\", text FROM text_data WHERE id = 47",
        &[Col::Int, Col::Text],
    ) {
        Ok(rows) => rows,
        Err(MasterError::NotReady) => return false,
        Err(MasterError::Failed(e)) => {
            debug_log(&format!("sqlite: {e}; skill names disabled"));
            return true;
        }
    };
    let names: std::collections::HashMap<i32, String> = rows
        .into_iter()
        .filter_map(|r| {
            let id = r.first()?.as_i64()? as i32;
            let name = r.get(1)?.as_str().unwrap_or("").to_owned();
            (id != 0).then_some((id, name))
        })
        .collect();
    debug_log(&format!("sqlite: loaded {} skill names", names.len()));
    if let Ok(mut guard) = SKILL_NAMES.lock() {
        *guard = Some(names);
    }
    true
}

/// Installs every game hook, retrying until the classes are loaded. Campaign master hooks go first
/// because master data loads early.
pub(crate) unsafe fn install_retry() {
    debug_log("install thread started");
    let api = match unsafe { API } {
        Some(a) => a,
        None => {
            debug_log("API not resolved, abort");
            return;
        }
    };

    log_msg(&api, "AgnesPlugin install thread started");
    unsafe {
        uma_api_test::install(&api);
    }

    unsafe {
        install_master_campaign_hooks(&api);
    }

    unsafe {
        crate::runtime::install_quit_hook(&api);
    }

    unsafe {
        install_dialog_hooks(&api);
    }

    #[cfg(feature = "debug-api")]
    unsafe {
        install_shader_hooks(&api);
    }

    for attempt in 0..120 {
        if let Some(speed_addr) = find_method_addr(
            &api,
            "umamusume",
            "Gallop",
            "WorkSingleModeCharaData",
            "get_Speed",
            0,
        ) {
            let mut getters = [0usize; 8];
            getters[0] = speed_addr;
            for (i, name) in [
                "get_Stamina",
                "get_Power",
                "get_Guts",
                "get_Wiz",
                "get_Hp",
                "get_MaxHp",
                "get_Motivation",
            ]
            .iter()
            .enumerate()
            {
                getters[i + 1] = find_method_addr(
                    &api,
                    "umamusume",
                    "Gallop",
                    "WorkSingleModeCharaData",
                    name,
                    0,
                )
                .unwrap_or(0);
            }

            let mut proper_getters = [0usize; 11];
            for (i, name) in [
                "get_ProperDistanceShort",
                "get_ProperDistanceMile",
                "get_ProperDistanceMiddle",
                "get_ProperDistanceLong",
                "get_ProperRunningStyleNige",
                "get_ProperRunningStyleSenko",
                "get_ProperRunningStyleSashi",
                "get_ProperRunningStyleOikomi",
                "get_ProperGroundTurf",
                "get_ProperGroundDirt",
                "get_RunningStyle",
            ]
            .iter()
            .enumerate()
            {
                proper_getters[i] = find_method_addr(
                    &api,
                    "umamusume",
                    "Gallop",
                    "WorkSingleModeCharaData",
                    name,
                    0,
                )
                .unwrap_or(0);
            }
            let card_data_getter = find_method_addr(
                &api,
                "umamusume",
                "Gallop",
                "WorkSingleModeCharaData",
                "get_CardData",
                0,
            )
            .unwrap_or(0);
            let skill_list_getter = find_method_addr(
                &api,
                "umamusume",
                "Gallop",
                "WorkSingleModeCharaData",
                "get_AcquiredSkillList",
                0,
            )
            .unwrap_or(0);
            let fan_count_getter = find_method_addr(
                &api,
                "umamusume",
                "Gallop",
                "WorkSingleModeCharaData",
                "get_FanCount",
                0,
            )
            .unwrap_or(0);
            if GET_DECRYPTED.load(Ordering::Relaxed) == 0 {
                if let Some(addr) = find_method_addr(
                    &api,
                    "Plugins",
                    "CodeStage.AntiCheat.ObscuredTypes",
                    "ObscuredInt",
                    "GetDecrypted",
                    0,
                ) {
                    GET_DECRYPTED.store(addr, Ordering::Relaxed);
                }
            }

            if getters.iter().all(|g| *g != 0)
                && proper_getters.iter().all(|g| *g != 0)
                && card_data_getter != 0
                && skill_list_getter != 0
                && fan_count_getter != 0
            {
                let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
                let hook_ret = (api.interceptor_hook)(
                    interceptor,
                    speed_addr as *mut c_void,
                    get_speed_hook as *mut c_void,
                );
                if hook_ret.is_null() {
                    log_msg(&api, "get_Speed hook failed");
                    debug_log("get_Speed hook FAILED (null)");
                } else {
                    ORIG_GET_SPEED.store(hook_ret as usize, Ordering::Relaxed);
                    log_msg(&api, "get_Speed hooked");
                    debug_log("get_Speed hooked");

                    let mut guard = STATE.lock().unwrap();
                    if guard.is_none() {
                        *guard = Some(State {
                            last_snapshot: Snapshot {
                                timestamp: now_millis(),
                                character: CharaSection {
                                    growth: TalentGrowth {
                                        speed: 0,
                                        stamina: 0,
                                        power: 0,
                                        guts: 0,
                                        wit: 0,
                                    },
                                    proper: ProperGrades {
                                        distance_short: 0,
                                        distance_mile: 0,
                                        distance_middle: 0,
                                        distance_long: 0,
                                        running_nige: 0,
                                        running_senko: 0,
                                        running_sashi: 0,
                                        running_oikomi: 0,
                                        ground_turf: 0,
                                        ground_dirt: 0,
                                    },
                                },
                                career: CareerSection {
                                    stats: StatsBlock {
                                        speed: 0,
                                        stamina: 0,
                                        power: 0,
                                        guts: 0,
                                        wit: 0,
                                    },
                                    energy: 0,
                                    remain_turn: 0,
                                    total_fan: 0,
                                    running_style: 0,
                                    skill: SkillInfo {
                                        skill_point: 0,
                                        learned: Vec::new(),
                                        skills_store: Vec::new(),
                                    },
                                    preview: None,
                                },
                            },
                            getters,
                            proper_getters,
                            card_data_getter,
                            skill_list_getter,
                            fan_count_getter,
                        });
                        debug_log("STATE initialized");
                    }
                }
                break;
            }
            debug_log(&format!(
                "getters incomplete: {:x?} (attempt {})",
                getters, attempt
            ));
            std::thread::sleep(std::time::Duration::from_millis(500));
            continue;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        if attempt % 20 == 0 {
            log_msg(&api, "waiting for career classes...");
            debug_log(&format!("waiting for career classes (attempt {})", attempt));
        }
    }

    for attempt in 0..120 {
        if let Some(addr) = find_method_addr(
            &api,
            "umamusume",
            "Gallop",
            "SingleModeSkillLearningViewController",
            "Setup",
            0,
        ) {
            let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
            let hook_ret = (api.interceptor_hook)(
                interceptor,
                addr as *mut c_void,
                skill_store_setup_hook as *mut c_void,
            );
            if hook_ret.is_null() {
                log_msg(&api, "skill store Setup hook failed");
                debug_log("skill store Setup hook FAILED (null)");
            } else {
                ORIG_SKILL_STORE_SETUP.store(hook_ret as usize, Ordering::Relaxed);
                log_msg(&api, "career skill store hook installed");
                debug_log("career skill store Setup hooked");
            }
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        if attempt % 20 == 0 {
            debug_log(&format!(
                "waiting for skill store controller (attempt {})",
                attempt
            ));
        }
    }

    for attempt in 0..120 {
        if let Some(addr) = find_method_addr(
            &api,
            "umamusume",
            "Gallop",
            "SingleModeMainViewTrainingStatusParameter",
            "OnSelectTraining",
            5,
        ) {
            let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
            let hook_ret = (api.interceptor_hook)(
                interceptor,
                addr as *mut c_void,
                on_select_training_hook as *mut c_void,
            );
            if hook_ret.is_null() {
                log_msg(&api, "OnSelectTraining hook failed");
                debug_log("OnSelectTraining hook FAILED (null)");
            } else {
                ORIG_ON_SELECT_TRAINING.store(hook_ret as usize, Ordering::Relaxed);
                log_msg(&api, "OnSelectTraining hooked");
                debug_log("OnSelectTraining hooked");
            }
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        if attempt % 20 == 0 {
            debug_log(&format!(
                "waiting for OnSelectTraining (attempt {})",
                attempt
            ));
        }
    }

    for attempt in 0..120 {
        if let Some(addr) = find_method_addr(
            &api,
            "umamusume",
            "Gallop",
            "WorkSingleModeData",
            "GetDisplayRemainTurnNum",
            0,
        ) {
            let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
            let hook_ret = (api.interceptor_hook)(
                interceptor,
                addr as *mut c_void,
                get_remain_turn_hook as *mut c_void,
            );
            if hook_ret.is_null() {
                log_msg(&api, "GetDisplayRemainTurnNum hook failed");
                debug_log("GetDisplayRemainTurnNum hook FAILED (null)");
            } else {
                ORIG_GET_REMAIN_TURN.store(hook_ret as usize, Ordering::Relaxed);
                log_msg(&api, "GetDisplayRemainTurnNum hooked");
                debug_log("GetDisplayRemainTurnNum hooked");
            }
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        if attempt % 20 == 0 {
            debug_log(&format!(
                "waiting for GetDisplayRemainTurnNum (attempt {})",
                attempt
            ));
        }
    }

    // SAFETY: Skill names are not loaded here: they load lazily from the main-thread speed hook,
    // because IL2CPP allocations on this unattached install thread are not GC-safe.
    install_vfs_hooks(&api);
    install_auto_exports(&api);
    install_agenda_hooks(&api);
    unsafe {
        uma_api_test::install(&api);
    }
}

/// Hooks the UI components that display resources, to capture their values when they refresh.
pub(crate) unsafe fn install_vfs_hooks(api: &Api) {
    ensure_training_file();
    if let Ok(vfs) = VFS_STATE.lock() {
        write_vfs(&vfs);
    }
    if GET_DECRYPTED.load(Ordering::Relaxed) == 0 {
        if let Some(addr) = find_method_addr(
            api,
            "Plugins",
            "CodeStage.AntiCheat.ObscuredTypes",
            "ObscuredInt",
            "GetDecrypted",
            0,
        ) {
            GET_DECRYPTED.store(addr, Ordering::Relaxed);
        }
    }
    TEXT_GETTER.store(
        find_method_addr(api, "umamusume", "Gallop", "TextCommon", "get_text", 0).unwrap_or(0),
        Ordering::Relaxed,
    );
    for (class_name, orig_slot, hook) in [
        (
            "TpDisplaySet",
            &ORIG_TP_DISPLAY_UPDATE,
            tp_display_update_hook as *mut c_void,
        ),
        (
            "RpDisplaySet",
            &ORIG_RP_DISPLAY_UPDATE,
            rp_display_update_hook as *mut c_void,
        ),
    ] {
        if let Some(addr) =
            find_method_addr(api, "umamusume", "Gallop", class_name, "UpdateValue", 0)
        {
            let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
            let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, hook);
            if !ret.is_null() {
                orig_slot.store(ret as usize, Ordering::Relaxed);
                debug_log(&format!("{} UI update hook installed", class_name));
            }
        }
    }

    for (method, slot, args) in [
        ("get_TitleText", &CAMPAIGN_TITLE, 0),
        ("GetTargetCategoryText", &CAMPAIGN_TARGET_TEXT, 0),
    ] {
        for class_name in [
            "CampaignData",
            "MasterCampaignData/CampaignData",
            "MasterCampaignData+CampaignData",
        ] {
            if let Some(addr) =
                find_method_addr(api, "umamusume", "Gallop", class_name, method, args)
            {
                slot.store(addr, Ordering::Relaxed);
                break;
            }
        }
    }
    if let Some(addr) = find_method_addr(
        api,
        "umamusume",
        "Gallop",
        "PartsCampaignIconList",
        "GetMasterCampaignDataList",
        3,
    ) {
        let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
        let ret = (api.interceptor_hook)(
            interceptor,
            addr as *mut c_void,
            campaign_list_hook as *mut c_void,
        );
        if !ret.is_null() {
            ORIG_CAMPAIGN_LIST.store(ret as usize, Ordering::Relaxed);
            debug_log("campaign list hook installed");
        }
    }
    if let Some(addr) = find_method_addr(
        api,
        "umamusume",
        "Gallop",
        "DialogCampaignListModel",
        "get_MasterCampaignDataList",
        0,
    ) {
        let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
        let ret = (api.interceptor_hook)(
            interceptor,
            addr as *mut c_void,
            dialog_campaign_list_hook as *mut c_void,
        );
        if !ret.is_null() {
            ORIG_DIALOG_CAMPAIGN_LIST.store(ret as usize, Ordering::Relaxed);
            debug_log("dialog campaign list hook installed");
        }
    }
}

pub(crate) unsafe fn find_method_addr(
    api: &Api,
    image_name: &str,
    ns: &str,
    class_name: &str,
    method: &str,
    args: i32,
) -> Option<usize> {
    let image = (api.il2cpp_get_assembly_image)(c_str(image_name));
    if image.is_null() {
        debug_log(&format!(
            "il2cpp_get_assembly_image('{}') -> NULL",
            image_name
        ));
        return None;
    }
    let klass = (api.il2cpp_get_class)(image, c_str(ns), c_str(class_name));
    if klass.is_null() {
        debug_log(&format!(
            "il2cpp_get_class('{}','{}') -> NULL",
            ns, class_name
        ));
        return None;
    }
    let addr = (api.il2cpp_get_method_addr)(klass, c_str(method), args);
    if addr.is_null() {
        debug_log(&format!(
            "il2cpp_get_method_addr('{}','{}',{}) -> NULL",
            class_name, method, args
        ));
        None
    } else {
        debug_log(&format!(
            "resolved {}.{} args={} -> {:#x}",
            class_name, method, args, addr as usize
        ));
        Some(addr as usize)
    }
}

/// Hooks the campaign master data loaders.
pub(crate) unsafe fn install_master_campaign_hooks(api: &Api) {
    for (method, slot) in [
        ("get_TitleText", &CAMPAIGN_TITLE),
        ("GetTargetCategoryText", &CAMPAIGN_TARGET_TEXT),
    ] {
        for class_name in [
            "CampaignData",
            "MasterCampaignData/CampaignData",
            "MasterCampaignData+CampaignData",
        ] {
            if let Some(addr) = find_method_addr(api, "umamusume", "Gallop", class_name, method, 0)
            {
                slot.store(addr, Ordering::Relaxed);
                break;
            }
        }
    }
    MASTER_CAMPAIGN_TARGET_LIST.store(
        find_method_addr(
            api,
            "umamusume",
            "Gallop",
            "MasterCampaignData",
            "GetListWithTargetTypeOrderByCampaignIdAsc",
            1,
        )
        .unwrap_or(0),
        Ordering::Relaxed,
    );
    MASTER_CAMPAIGN_ACTIVE_LIST.store(
        find_method_addr(
            api,
            "umamusume",
            "Gallop",
            "MasterCampaignData",
            "GetActiveList",
            5,
        )
        .unwrap_or(0),
        Ordering::Relaxed,
    );
    GAME_SERVER_TIME.store(
        find_method_addr(
            api,
            "umamusume",
            "Gallop",
            "TimeUtil",
            "GetServerTimeStamp",
            0,
        )
        .unwrap_or(0),
        Ordering::Relaxed,
    );
    MASTER_SCENARIO_GET.store(
        find_method_addr(
            api,
            "umamusume",
            "Gallop",
            "MasterSingleModeScenario",
            "Get",
            1,
        )
        .unwrap_or(0),
        Ordering::Relaxed,
    );
    SCENARIO_GET_NAME.store(
        find_method_addr(
            api,
            "umamusume",
            "Gallop",
            "MasterSingleModeScenario/SingleModeScenario",
            "GetName",
            1,
        )
        .unwrap_or(0),
        Ordering::Relaxed,
    );
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    if let Some(addr) = find_method_addr(
        api,
        "umamusume",
        "Gallop",
        "MasterDataManager",
        "get_masterSingleModeScenario",
        0,
    ) {
        let ret = (api.interceptor_hook)(
            interceptor,
            addr as *mut c_void,
            master_scenario_get_hook as *mut c_void,
        );
        if !ret.is_null() {
            ORIG_MASTER_SCENARIO_GET.store(ret as usize, Ordering::Relaxed);
            debug_log("MasterDataManager scenario getter hooked");
        }
    }
    if let Some(addr) = find_method_addr(
        api,
        "umamusume",
        "Gallop",
        "MasterDataManager",
        "set_masterSingleModeScenario",
        1,
    ) {
        let ret = (api.interceptor_hook)(
            interceptor,
            addr as *mut c_void,
            master_scenario_set_hook as *mut c_void,
        );
        if !ret.is_null() {
            ORIG_MASTER_SCENARIO_SET.store(ret as usize, Ordering::Relaxed);
            debug_log("MasterDataManager scenario setter hooked");
        }
    }
    if let Some(addr) = find_method_addr(
        api,
        "umamusume",
        "Gallop",
        "MasterDataManager",
        "get_masterCampaignData",
        0,
    ) {
        let ret = (api.interceptor_hook)(
            interceptor,
            addr as *mut c_void,
            master_campaign_get_hook as *mut c_void,
        );
        if !ret.is_null() {
            ORIG_MASTER_CAMPAIGN_GET.store(ret as usize, Ordering::Relaxed);
            debug_log("MasterDataManager campaign getter hooked");
        }
    }
    if let Some(addr) = find_method_addr(
        api,
        "umamusume",
        "Gallop",
        "MasterDataManager",
        "set_masterCampaignData",
        1,
    ) {
        let ret = (api.interceptor_hook)(
            interceptor,
            addr as *mut c_void,
            master_campaign_set_hook as *mut c_void,
        );
        if !ret.is_null() {
            ORIG_MASTER_CAMPAIGN_SET.store(ret as usize, Ordering::Relaxed);
            debug_log("MasterDataManager campaign setter hooked");
        }
    }
}
