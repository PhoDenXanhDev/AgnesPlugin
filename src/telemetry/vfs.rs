//! Resource and campaign values captured from the game.

use std::ffi::c_void;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;

const CAMPAIGN_LIST_READ_EVERY_MS: u64 = 2_000;

pub(crate) static VFS_STATE: Mutex<UmamusumeVfs> = Mutex::new(UmamusumeVfs {
    tp: VfsPoint {
        point: 0,
        time: String::new(),
    },
    rp: VfsPoint {
        point: 0,
        time: String::new(),
    },
    campaign: Vec::new(),
});

static TP_SEEN_MS: AtomicI64 = AtomicI64::new(0);
static RP_SEEN_MS: AtomicI64 = AtomicI64::new(0);
pub(crate) static ORIG_CAMPAIGN_LIST: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_DIALOG_CAMPAIGN_LIST: AtomicUsize = AtomicUsize::new(0);
pub(crate) static CAMPAIGN_TITLE: AtomicUsize = AtomicUsize::new(0);
pub(crate) static CAMPAIGN_TARGET_TEXT: AtomicUsize = AtomicUsize::new(0);
pub(crate) static TEXT_GETTER: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_MASTER_CAMPAIGN_GET: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_MASTER_CAMPAIGN_SET: AtomicUsize = AtomicUsize::new(0);
pub(crate) static MASTER_CAMPAIGN_ACTIVE_LIST: AtomicUsize = AtomicUsize::new(0);
pub(crate) static MASTER_CAMPAIGN_TARGET_LIST: AtomicUsize = AtomicUsize::new(0);
pub(crate) static GAME_SERVER_TIME: AtomicUsize = AtomicUsize::new(0);
pub(crate) static MASTER_SCENARIO_DATA: AtomicUsize = AtomicUsize::new(0);
pub(crate) static MASTER_SCENARIO_GET: AtomicUsize = AtomicUsize::new(0);
pub(crate) static SCENARIO_GET_NAME: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_MASTER_SCENARIO_GET: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_MASTER_SCENARIO_SET: AtomicUsize = AtomicUsize::new(0);
pub(crate) static CAMPAIGN_REFRESHED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

static CAMPAIGN_LIST_THROTTLE: super::perf::Throttle = super::perf::Throttle::new();

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn point_json(p: &VfsPoint, seen_ms: i64, now: i64) -> serde_json::Value {
    serde_json::json!({
        "point": if seen_ms > 0 { serde_json::json!(p.point) } else { serde_json::Value::Null },
        "time": p.time,

        "age_ms": if seen_ms > 0 { serde_json::json!((now - seen_ms).max(0)) } else { serde_json::Value::Null },
    })
}

pub(crate) fn resources_json() -> serde_json::Value {
    let now = unix_ms();
    let vfs = match VFS_STATE.lock() {
        Ok(v) => v.clone(),
        Err(p) => p.into_inner().clone(),
    };
    serde_json::json!({
        "tp": point_json(&vfs.tp, TP_SEEN_MS.load(Ordering::Relaxed), now),
        "rp": point_json(&vfs.rp, RP_SEEN_MS.load(Ordering::Relaxed), now),
        "campaigns": vfs.campaign,
    })
}

pub(crate) fn campaigns_json() -> serde_json::Value {
    match VFS_STATE.lock() {
        Ok(v) => serde_json::json!(v.campaign),
        Err(p) => serde_json::json!(p.into_inner().campaign),
    }
}

pub(crate) unsafe fn read_campaign_list(list: *mut c_void) -> Vec<CampaignEntry> {
    let size = read_i32(list, 0x18);
    if size < 0 || size > 1024 {
        return Vec::new();
    }
    let items = read_ptr(list, 0x10);
    let now = now_millis() as i64;
    let mut campaigns = Vec::new();
    for i in 0..size {
        let data = read_ptr(items, 0x20 + i as usize * 8);
        if let Some(entry) = decode_campaign_entry(data, now) {
            campaigns.push(entry);
        }
    }
    campaigns
}

pub(crate) unsafe fn decode_campaign_entry(data: *mut c_void, now: i64) -> Option<CampaignEntry> {
    if data.is_null() {
        return None;
    }
    let raw_end_time = *((data as *const u8).add(0x48) as *const i64);
    let end_time = campaign_time_millis(raw_end_time);
    let mut name = String::new();
    let title_addr = CAMPAIGN_TITLE.load(Ordering::Relaxed);
    let target_addr = CAMPAIGN_TARGET_TEXT.load(Ordering::Relaxed);
    if title_addr != 0 {
        let f: PtrGetterFn = std::mem::transmute(title_addr);
        name = read_il2cpp_string(f(data));
    }
    let target_category = read_i32(data, 0x14);
    let target_id = read_i32(data, 0x18);
    let scenario = if target_category == 1 && target_id > 0 {
        scenario_name(target_id)
    } else {
        None
    };
    let category_text = if target_addr != 0 {
        let f: PtrGetterFn = std::mem::transmute(target_addr);
        read_il2cpp_string(f(data))
    } else {
        String::new()
    };
    let applies_to = match scenario.as_ref() {
        Some(name) if target_category == 1 => format!("{} - {}", category_text, name),
        _ => category_text,
    };
    Some(CampaignEntry {
        campaign_id: read_i32(data, 0x10),
        name,
        applies_to,
        scenario,
        scenario_id: if target_category == 1 && target_id > 0 {
            Some(target_id)
        } else {
            None
        },
        days_remaining: (((end_time - now).max(0) + 86_399_999) / 86_400_000) as i32,
        target_category,
        target_id,
        effect_type: read_i32(data, 0x1c),
        effect_value: read_i32(data, 0x20),
    })
}

pub(crate) fn campaign_time_millis(value: i64) -> i64 {
    if value > 100_000_000_000_000_000 {
        (value - 621_355_968_000_000_000) / 10_000
    } else if value > 0 && value < 100_000_000_000 {
        value.saturating_mul(1000)
    } else {
        value
    }
}

pub(crate) unsafe fn capture_campaign_list(list: *mut c_void) {
    let _timer = super::perf::HOOK_CAMPAIGN_LIST.time();
    if list.is_null() || !CAMPAIGN_LIST_THROTTLE.ready(CAMPAIGN_LIST_READ_EVERY_MS) {
        return;
    }
    super::perf::HOOK_CAMPAIGN_LIST.mark_work();
    let campaigns = read_campaign_list(list);

    if let Ok(mut vfs) = VFS_STATE.try_lock() {
        let mut changed = false;
        for campaign in campaigns {
            if let Some(existing) = vfs
                .campaign
                .iter_mut()
                .find(|item| item.campaign_id == campaign.campaign_id)
            {
                if *existing != campaign {
                    *existing = campaign;
                    changed = true;
                }
            } else {
                vfs.campaign.push(campaign);
                changed = true;
            }
        }
        if changed {
            write_vfs(&vfs);
        }
    }
}

/// Runs the game's active-campaign filter for every category, effect and target found in the master
/// table.
pub(crate) unsafe fn refresh_active_campaigns(master: *mut c_void) {
    let get_targets = MASTER_CAMPAIGN_TARGET_LIST.load(Ordering::Relaxed);
    let get_active = MASTER_CAMPAIGN_ACTIVE_LIST.load(Ordering::Relaxed);
    if master.is_null() || get_targets == 0 || get_active == 0 {
        return;
    }
    type TargetListFn = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
    type ActiveListFn = unsafe extern "C" fn(*mut c_void, i64, i32, i32, bool, i32) -> *mut c_void;
    let target_list: TargetListFn = std::mem::transmute(get_targets);
    let active_list: ActiveListFn = std::mem::transmute(get_active);
    let time_addr = GAME_SERVER_TIME.load(Ordering::Relaxed);
    let check_time = if time_addr != 0 {
        let get_time: unsafe extern "C" fn() -> i64 = std::mem::transmute(time_addr);
        get_time()
    } else {
        (now_millis() / 1000) as i64
    };
    let mut output = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut rows_seen = 0usize;
    let mut query_count = 0usize;
    let mut matched_count = 0usize;
    for category in 0..=12 {
        let raw = target_list(master, category);
        let size = read_i32(raw, 0x18);
        if size < 0 || size > 4096 {
            continue;
        }
        rows_seen += size as usize;
        let items = read_ptr(raw, 0x10);
        let mut filters = std::collections::HashSet::new();
        for index in 0..size {
            let item = read_ptr(items, 0x20 + index as usize * 8);
            filters.insert((
                read_i32(item, 0x14),
                read_i32(item, 0x1c),
                read_i32(item, 0x18),
            ));
        }
        for (target_category, effect_type, target_id) in filters {
            query_count += 1;
            let active = active_list(
                master,
                check_time,
                target_category,
                effect_type,
                true,
                target_id,
            );
            let campaigns = read_campaign_list(active);
            matched_count += campaigns.len();
            for campaign in campaigns {
                if seen.insert(campaign.campaign_id) {
                    output.push(campaign);
                }
            }
        }
    }
    if let Ok(mut vfs) = VFS_STATE.lock() {
        vfs.campaign = output;
        write_vfs(&vfs);
        CAMPAIGN_REFRESHED.store(true, Ordering::Relaxed);
        debug_log(&format!("GetActiveList direct query: time={}s, {} master rows, {} calls, {} returned rows, {} unique active campaigns", check_time, rows_seen, query_count, matched_count, vfs.campaign.len()));
    }
}

pub(crate) unsafe extern "C" fn master_campaign_get_hook(this: *mut c_void) -> *mut c_void {
    let addr = ORIG_MASTER_CAMPAIGN_GET.load(Ordering::Relaxed);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let orig: PtrGetterFn = std::mem::transmute(addr);
    let master = orig(this);
    if !CAMPAIGN_REFRESHED.load(Ordering::Relaxed) {
        let _timer = super::perf::HOOK_CAMPAIGN_MASTER.time();
        super::perf::HOOK_CAMPAIGN_MASTER.mark_work();
        refresh_active_campaigns(master);
    }
    master
}

pub(crate) unsafe extern "C" fn master_campaign_set_hook(this: *mut c_void, master: *mut c_void) {
    let addr = ORIG_MASTER_CAMPAIGN_SET.load(Ordering::Relaxed);
    if addr == 0 {
        return;
    }
    let orig: unsafe extern "C" fn(*mut c_void, *mut c_void) = std::mem::transmute(addr);
    orig(this, master);
    let _timer = super::perf::HOOK_CAMPAIGN_MASTER.time();
    super::perf::HOOK_CAMPAIGN_MASTER.mark_work();
    CAMPAIGN_REFRESHED.store(false, Ordering::Relaxed);
    refresh_active_campaigns(master);
}

pub(crate) unsafe fn scenario_name(scenario_id: i32) -> Option<String> {
    let master = MASTER_SCENARIO_DATA.load(Ordering::Relaxed) as *mut c_void;
    let get_addr = MASTER_SCENARIO_GET.load(Ordering::Relaxed);
    let name_addr = SCENARIO_GET_NAME.load(Ordering::Relaxed);
    if master.is_null() || get_addr == 0 || name_addr == 0 {
        return None;
    }
    let get_scenario: unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void =
        std::mem::transmute(get_addr);
    let data = get_scenario(master, scenario_id);
    if data.is_null() {
        return None;
    }
    let get_name: unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void =
        std::mem::transmute(name_addr);
    let name = read_il2cpp_string(get_name(data, false));
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

pub(crate) unsafe extern "C" fn master_scenario_get_hook(this: *mut c_void) -> *mut c_void {
    let addr = ORIG_MASTER_SCENARIO_GET.load(Ordering::Relaxed);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let orig: PtrGetterFn = std::mem::transmute(addr);
    let master = orig(this);
    MASTER_SCENARIO_DATA.store(master as usize, Ordering::Relaxed);
    master
}

pub(crate) unsafe extern "C" fn master_scenario_set_hook(this: *mut c_void, master: *mut c_void) {
    let addr = ORIG_MASTER_SCENARIO_SET.load(Ordering::Relaxed);
    if addr == 0 {
        return;
    }
    let orig: unsafe extern "C" fn(*mut c_void, *mut c_void) = std::mem::transmute(addr);
    orig(this, master);
    MASTER_SCENARIO_DATA.store(master as usize, Ordering::Relaxed);
}

pub(crate) unsafe extern "C" fn campaign_list_hook(
    this: *mut c_void,
    category: i32,
    is_dialog: bool,
    target_id: i32,
) -> *mut c_void {
    let addr = ORIG_CAMPAIGN_LIST.load(Ordering::Relaxed);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let orig: unsafe extern "C" fn(*mut c_void, i32, bool, i32) -> *mut c_void =
        std::mem::transmute(addr);
    let list = orig(this, category, is_dialog, target_id);
    capture_campaign_list(list);
    list
}

pub(crate) unsafe extern "C" fn dialog_campaign_list_hook(this: *mut c_void) -> *mut c_void {
    let addr = ORIG_DIALOG_CAMPAIGN_LIST.load(Ordering::Relaxed);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let orig: PtrGetterFn = std::mem::transmute(addr);
    let list = orig(this);
    capture_campaign_list(list);
    list
}

pub(crate) fn update_vfs_point(tp: bool, point: Option<i32>, time: Option<String>) {
    if point.is_some() {
        (if tp { &TP_SEEN_MS } else { &RP_SEEN_MS }).store(unix_ms(), Ordering::Relaxed);
    }
    let mut vfs = match VFS_STATE.lock() {
        Ok(v) => v,
        Err(_) => return,
    };
    let dest = if tp { &mut vfs.tp } else { &mut vfs.rp };
    let mut changed = false;
    if let Some(point) = point {
        if dest.point != point {
            dest.point = point;
            changed = true;
        }
    }
    if let Some(time) = time {
        if dest.time != time {
            dest.time = time;
            changed = true;
        }
    }
    if changed {
        write_vfs(&vfs);
    }
}

pub(crate) fn stat_name_for_command(command_id: i32) -> Option<&'static str> {
    match command_id {
        101 => Some("speed"),
        105 => Some("stamina"),
        102 => Some("power"),
        103 => Some("guts"),
        106 => Some("wit"),
        _ => None,
    }
}

pub(crate) fn stat_name_for_param(parameter_type: i32) -> Option<&'static str> {
    match parameter_type {
        0 => Some("speed"),
        1 => Some("stamina"),
        2 => Some("power"),
        3 => Some("guts"),
        4 => Some("wit"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
