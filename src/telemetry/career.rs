//! Career telemetry from game hooks.

use std::ffi::{c_void, CString};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;

const GET_SPEED_READ_EVERY_MS: u64 = 200;

pub(crate) static STATE: Mutex<Option<State>> = Mutex::new(None);

static LAST_READ_MS: AtomicU64 = AtomicU64::new(0);
pub(crate) static GET_DECRYPTED: AtomicUsize = AtomicUsize::new(0);

pub(crate) static SKILL_NAMES: Mutex<Option<std::collections::HashMap<i32, String>>> =
    Mutex::new(None);

pub(crate) static SQLITE_DONE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) static ORIG_SKILL_STORE_SETUP: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_GET_REMAIN_TURN: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_TP_DISPLAY_UPDATE: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_RP_DISPLAY_UPDATE: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_GET_SPEED: AtomicUsize = AtomicUsize::new(0);
static GET_SPEED_THROTTLE: super::perf::Throttle = super::perf::Throttle::new();
pub(crate) static ORIG_ON_SELECT_TRAINING: AtomicUsize = AtomicUsize::new(0);

pub(crate) static HOOK_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static HOOK_LOG2: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static HOOK_LOG3: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static HOOK_LOG4: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static HOOK_LOG5: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static HOOK_LOG8: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) type GetterFn = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PtrGetterFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
pub(crate) type VoidThisFn = unsafe extern "C" fn(*mut c_void);

pub(crate) type OnSelectTrainingFn = unsafe extern "C" fn(
    *mut c_void,
    i32,
    i32,
    i32,
    i32,
    i32,
);

pub(crate) struct State {
    pub(crate) last_snapshot: Snapshot,

    pub(crate) getters: [usize; 8],

    pub(crate) proper_getters: [usize; 11],

    pub(crate) card_data_getter: usize,

    pub(crate) skill_list_getter: usize,

    pub(crate) fan_count_getter: usize,
}

pub(crate) fn career_fans_json() -> serde_json::Value {
    let read_ms = LAST_READ_MS.load(Ordering::Relaxed);
    let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(st) if read_ms != 0 => serde_json::json!({
            "fans": st.last_snapshot.career.total_fan,
            "remain_turn": st.last_snapshot.career.remain_turn,
            "read_ms": read_ms,
            "now_ms": now_millis(),
        }),
        _ => serde_json::json!({ "fans": null, "read_ms": 0, "now_ms": now_millis() }),
    }
}

pub(crate) unsafe fn read_i32(ptr: *mut c_void, offset: usize) -> i32 {
    if ptr.is_null() {
        return 0;
    }
    let p = (ptr as *const u8).add(offset) as *const i32;
    *p
}

pub(crate) unsafe fn read_bool(ptr: *mut c_void, offset: usize) -> bool {
    if ptr.is_null() {
        return false;
    }
    *((ptr as *const u8).add(offset)) != 0
}

pub(crate) unsafe fn read_ptr(ptr: *mut c_void, offset: usize) -> *mut c_void {
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    let p = (ptr as *const u8).add(offset) as *const *mut c_void;
    *p
}

pub(crate) unsafe fn read_obscured_i32(ptr: *mut c_void, offset: usize) -> i32 {
    let addr = GET_DECRYPTED.load(Ordering::Relaxed);
    if addr == 0 || ptr.is_null() {
        return 0;
    }
    let field = (ptr as *const u8).add(offset) as *mut c_void;
    let get_decrypted: GetterFn = std::mem::transmute(addr);
    get_decrypted(field)
}

pub(crate) unsafe fn read_growth(state: &State, this: *mut c_void) -> TalentGrowth {
    if state.card_data_getter == 0 {
        return TalentGrowth {
            speed: 0,
            stamina: 0,
            power: 0,
            guts: 0,
            wit: 0,
        };
    }
    let get_card: PtrGetterFn = std::mem::transmute(state.card_data_getter);
    let card = get_card(this);
    TalentGrowth {
        speed: read_i32(card, 0x24),
        stamina: read_i32(card, 0x28),
        power: read_i32(card, 0x2c),
        guts: read_i32(card, 0x30),
        wit: read_i32(card, 0x34),
    }
}

pub(crate) unsafe fn read_skills(state: &State, this: *mut c_void) -> Vec<SkillEntry> {
    let mut out = Vec::new();
    if state.skill_list_getter == 0 {
        return out;
    }
    let get_list: PtrGetterFn = std::mem::transmute(state.skill_list_getter);
    let list = get_list(this);
    let size = read_i32(list, 0x18);
    if size <= 0 || size > 512 {
        return out;
    }
    let items = read_ptr(list, 0x10);
    for i in 0..size {
        let item = read_ptr(items, 0x20 + i as usize * 8);
        let id = read_obscured_i32(item, 0x10);
        if id == 0 {
            continue;
        }
        let name = SKILL_NAMES
            .lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|m| m.get(&id).cloned()))
            .unwrap_or_default();
        out.push(SkillEntry {
            id,
            level: read_obscured_i32(item, 0x24),
            name,
        });
    }
    out
}

pub(crate) unsafe fn read_skills_store(controller: *mut c_void) -> Vec<SkillStoreEntry> {
    let mut out = Vec::new();
    let groups = read_ptr(controller, 0x40);
    let group_count = read_i32(groups, 0x18);
    if group_count <= 0 || group_count > 512 {
        return out;
    }
    let group_items = read_ptr(groups, 0x10);
    for group_index in 0..group_count {
        let skill_info = read_ptr(group_items, 0x20 + group_index as usize * 8);
        let info_list = read_ptr(skill_info, 0x10);
        let info_count = read_i32(info_list, 0x18);
        if info_count <= 0 || info_count > 512 {
            continue;
        }
        let info_items = read_ptr(info_list, 0x10);
        for info_index in 0..info_count {
            let info = read_ptr(info_items, 0x20 + info_index as usize * 8);
            let id = read_i32(info, 0x10);
            if id <= 0 {
                continue;
            }
            let name = SKILL_NAMES
                .lock()
                .ok()
                .and_then(|g| g.as_ref().and_then(|m| m.get(&id).cloned()))
                .unwrap_or_default();
            out.push(SkillStoreEntry {
                id,
                level: read_i32(info, 0x14),
                name,
                is_acquired: read_bool(info, 0x18),
                is_get: read_bool(info, 0x20),
                is_lock: read_bool(info, 0x21),
                need_point: read_i32(info, 0x2c),
            });
        }
    }
    out
}

pub(crate) unsafe extern "C" fn skill_store_setup_hook(this: *mut c_void) {
    let orig_ptr = ORIG_SKILL_STORE_SETUP.load(Ordering::Relaxed);
    if orig_ptr == 0 {
        return;
    }
    let orig: VoidThisFn = std::mem::transmute(orig_ptr);
    orig(this);

    let _timer = super::perf::HOOK_SKILL_STORE.time();
    super::perf::HOOK_SKILL_STORE.mark_work();
    let skills_store = read_skills_store(this);
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(state) = guard.as_mut() {
        if state.last_snapshot.career.skill.skills_store != skills_store {
            let mut updated = state.last_snapshot.clone();
            updated.timestamp = now_millis();
            updated.career.skill.skills_store = skills_store;
            state.last_snapshot = updated.clone();
            if let Some(api) = unsafe { API } {
                write_snapshot(&api, &updated);
            }
        }
    }
}

pub(crate) unsafe extern "C" fn get_remain_turn_hook(this: *mut c_void) -> i32 {
    let orig_ptr = ORIG_GET_REMAIN_TURN.load(Ordering::Relaxed);
    // SAFETY: The hook can fire between enabling it and storing the original pointer.
    if orig_ptr == 0 {
        return 0;
    }
    let orig: GetterFn = std::mem::transmute(orig_ptr);
    let remain = orig(this);
    let _timer = super::perf::HOOK_REMAIN_TURN.time();
    if !HOOK_LOG8.swap(true, Ordering::Relaxed) {
        debug_log(&format!("remain_turn hooked value: {}", remain));
    }

    let Ok(mut guard) = STATE.try_lock() else {
        return remain;
    };
    if let Some(st) = guard.as_mut() {
        if st.last_snapshot.career.remain_turn != remain {
            super::perf::HOOK_REMAIN_TURN.mark_work();
            let mut updated = st.last_snapshot.clone();
            updated.timestamp = now_millis();
            updated.career.remain_turn = remain;
            st.last_snapshot = updated.clone();
            if let Some(api) = unsafe { API } {
                write_snapshot(&api, &updated);
            }
        }
    }
    remain
}

pub(crate) unsafe fn capture_resource_display(this: *mut c_void, tp: bool) {
    let point = read_obscured_i32(this, 0x44);
    let text_object = read_ptr(this, 0x38);
    let text_addr = TEXT_GETTER.load(Ordering::Relaxed);
    let time = if text_addr != 0 && !text_object.is_null() {
        let get_text: PtrGetterFn = std::mem::transmute(text_addr);
        read_il2cpp_string(get_text(text_object))
    } else {
        String::new()
    };
    update_vfs_point(tp, Some(point), Some(time));
}

pub(crate) unsafe extern "C" fn tp_display_update_hook(this: *mut c_void) {
    let addr = ORIG_TP_DISPLAY_UPDATE.load(Ordering::Relaxed);
    if addr == 0 {
        return;
    }
    let orig: VoidThisFn = std::mem::transmute(addr);
    orig(this);
    let _timer = super::perf::HOOK_TP_RP.time();
    capture_resource_display(this, true);
}

pub(crate) unsafe extern "C" fn rp_display_update_hook(this: *mut c_void) {
    let addr = ORIG_RP_DISPLAY_UPDATE.load(Ordering::Relaxed);
    if addr == 0 {
        return;
    }
    let orig: VoidThisFn = std::mem::transmute(addr);
    orig(this);
    let _timer = super::perf::HOOK_TP_RP.time();
    capture_resource_display(this, false);
}

pub(crate) unsafe fn read_il2cpp_string(s: *mut c_void) -> String {
    if s.is_null() || (s as usize) < 0x10000 {
        return String::new();
    }
    let len = read_i32(s as *mut c_void, 0x10);
    if len <= 0 || len > 512 {
        return String::new();
    }
    let chars = (s as *const u8).add(0x14) as *const u16;
    let slice = std::slice::from_raw_parts(chars, len as usize);

    String::from_utf16_lossy(slice)
}

/// Speed getter hook: fires only for career-visible character data, so it marks career as active
/// and captures stats.
pub(crate) unsafe extern "C" fn get_speed_hook(this: *mut c_void) -> i32 {
    let orig_ptr = ORIG_GET_SPEED.load(Ordering::Relaxed);

    if orig_ptr == 0 {
        return 0;
    }
    let orig: GetterFn = std::mem::transmute(orig_ptr);
    let speed = orig(this);

    let _timer = super::perf::HOOK_GET_SPEED.time();

    if !GET_SPEED_THROTTLE.ready(GET_SPEED_READ_EVERY_MS) {
        return speed;
    }
    super::perf::HOOK_GET_SPEED.mark_work();

    if !HOOK_LOGGED.swap(true, Ordering::Relaxed) {
        debug_log("get_Speed hook FIRED (first time)");
    }

    if !SQLITE_DONE.load(Ordering::Relaxed) {
        if let Some(api) = unsafe { API } {
            if load_skill_names(&api) {
                SQLITE_DONE.store(true, Ordering::Relaxed);
            }
        }
    }

    let Ok(mut guard) = STATE.try_lock() else {
        return speed;
    };
    if let Some(state) = guard.as_mut() {
        let stamina = std::mem::transmute::<usize, GetterFn>(state.getters[1])(this);
        let power = std::mem::transmute::<usize, GetterFn>(state.getters[2])(this);
        let guts = std::mem::transmute::<usize, GetterFn>(state.getters[3])(this);
        let wiz = std::mem::transmute::<usize, GetterFn>(state.getters[4])(this);
        let energy = std::mem::transmute::<usize, GetterFn>(state.getters[6])(this);

        let mut pg = [0i32; 11];
        for (i, addr) in state.proper_getters.iter().enumerate() {
            if *addr != 0 {
                pg[i] = std::mem::transmute::<usize, GetterFn>(*addr)(this);
            }
        }
        let proper = ProperGrades {
            distance_short: pg[0],
            distance_mile: pg[1],
            distance_middle: pg[2],
            distance_long: pg[3],
            running_nige: pg[4],
            running_senko: pg[5],
            running_sashi: pg[6],
            running_oikomi: pg[7],
            ground_turf: pg[8],
            ground_dirt: pg[9],
        };
        let running_style = pg[10];
        if !HOOK_LOG2.swap(true, Ordering::Relaxed) {
            debug_log(&format!(
                "read1 done (proper:{:?} style:{})",
                proper, running_style
            ));
        }
        let skill_point = read_obscured_i32(this, 0x2c0);
        if !HOOK_LOG3.swap(true, Ordering::Relaxed) {
            debug_log(&format!("read2 done (skill_point:{})", skill_point));
        }
        let growth = read_growth(state, this);
        if !HOOK_LOG4.swap(true, Ordering::Relaxed) {
            debug_log(&format!("read3 done (growth:{:?})", growth));
        }
        let skills = read_skills(state, this);
        let total_fan = if state.fan_count_getter != 0 {
            std::mem::transmute::<usize, GetterFn>(state.fan_count_getter)(this)
        } else {
            0
        };
        if !HOOK_LOG5.swap(true, Ordering::Relaxed) {
            debug_log(&format!("read4 done (skills:{} items)", skills.len()));
        }

        let updated = Snapshot {
            timestamp: now_millis(),
            character: CharaSection { growth, proper },
            career: CareerSection {
                stats: StatsBlock {
                    speed,
                    stamina,
                    power,
                    guts,
                    wit: wiz,
                },
                energy,
                remain_turn: state.last_snapshot.career.remain_turn,
                total_fan,
                running_style,
                skill: SkillInfo {
                    skill_point,
                    learned: skills,
                    skills_store: state.last_snapshot.career.skill.skills_store.clone(),
                },
                preview: state.last_snapshot.career.preview.clone(),
            },
        };
        LAST_READ_MS.store(now_millis(), Ordering::Relaxed);
        if state.last_snapshot != updated {
            state.last_snapshot = updated.clone();
            if let Some(api) = unsafe { API } {
                write_snapshot(&api, &updated);
            }
        }
    }
    speed
}

pub(crate) unsafe extern "C" fn on_select_training_hook(
    this: *mut c_void,
    value: i32,
    bonus_value: i32,
    parameter_type: i32,
    command_id: i32,
    command_level: i32,
) {
    let orig: OnSelectTrainingFn =
        std::mem::transmute(ORIG_ON_SELECT_TRAINING.load(Ordering::Relaxed));
    orig(
        this,
        value,
        bonus_value,
        parameter_type,
        command_id,
        command_level,
    );

    let _timer = super::perf::HOOK_SELECT_TRAINING.time();
    if let Some(api) = unsafe { API } {
        let Ok(mut guard) = STATE.try_lock() else {
            return;
        };
        if let Some(st) = guard.as_mut() {
            super::perf::HOOK_SELECT_TRAINING.mark_work();
            let old = &st.last_snapshot;
            let mut preview = old.career.preview.clone().unwrap_or(Preview {
                training_stat: stat_name_for_command(command_id),
                command_id,
                level: command_level,
                params: Vec::new(),
            });

            preview.training_stat = stat_name_for_command(command_id);
            preview.command_id = command_id;
            preview.level = command_level;
            let existing = preview
                .params
                .iter_mut()
                .find(|p| p.stat_name == stat_name_for_param(parameter_type));
            if let Some(p) = existing {
                p.value = value;
                p.bonus_value = bonus_value;
            } else {
                preview.params.push(PreviewParam {
                    stat_name: stat_name_for_param(parameter_type),
                    value,
                    bonus_value,
                });
            }
            let updated = Snapshot {
                timestamp: now_millis(),
                character: old.character.clone(),
                career: CareerSection {
                    preview: Some(preview),
                    ..old.career.clone()
                },
            };
            st.last_snapshot = updated.clone();
            write_snapshot(&api, &updated);
        }
    }
}

#[no_mangle]
pub extern "C" fn hachimi_init_v3(get_api: GetApiFn, version: i32) -> InitResult {
    debug_log("=== AgnesPlugin hachimi_init_v3 called ===");
    debug_log(&format!("version = {}", version));
    if version < 3 {
        debug_log("version < 3, rejecting");
        return InitResult::Error;
    }
    unsafe {
        let g = |name: &str| -> *mut c_void {
            let ptr = get_api(CString::new(name).unwrap().as_ptr());
            debug_log(&format!("get_api('{}') -> {:#x}", name, ptr as usize));
            ptr
        };

        let api = Api {
            get_api,
            hachimi_instance: std::mem::transmute(g("hachimi_instance")),
            hachimi_get_interceptor: std::mem::transmute(g("hachimi_get_interceptor")),
            interceptor_hook: std::mem::transmute(g("interceptor_hook")),
            il2cpp_get_assembly_image: std::mem::transmute(g("il2cpp_get_assembly_image")),
            il2cpp_get_class: std::mem::transmute(g("il2cpp_get_class")),
            il2cpp_get_method_addr: std::mem::transmute(g("il2cpp_get_method_addr")),
            log: std::mem::transmute(g("log")),
            il2cpp_object_new: std::mem::transmute(g("il2cpp_object_new")),
            il2cpp_runtime_object_init: std::mem::transmute(g("il2cpp_runtime_object_init")),
            il2cpp_string_new: std::mem::transmute(g("il2cpp_string_new")),
            hachimi_get_data_path: std::mem::transmute(g("hachimi_get_data_path")),
        };
        API = Some(api);
        log_msg(&api, "AgnesPlugin loaded, scheduling install");
        crate::screen::initialize(get_api);
        crate::overlay::register(get_api);
        crate::graphics::start();
    }

    let config = crate::config::init();
    debug_log(&format!("[build] AgnesPlugin {} ({})", env!("CARGO_PKG_VERSION"), crate::BUILD_KIND));
    #[cfg(feature = "debug-api")]
    {
        crate::telemetry::trace_init_mode(config.config.transport_trace);
        crate::debug_api::server::start_server();
    }

    #[cfg(not(feature = "debug-api"))]
    {
        let _ = &config;
        crate::telemetry::trace_init_mode(crate::config::TraceMode::Disable);
    }
    crate::link::start();

    std::thread::spawn(|| unsafe {
        install_retry();
    });

    InitResult::Ok
}
