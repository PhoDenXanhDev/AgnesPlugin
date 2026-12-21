//! Daily missions: `missions/daily`, `daily/status` and `daily/relogin`.

use std::ffi::c_void;

use serde_json::{json, Value};

use super::account::Rt;
use super::*;
use crate::telemetry::{read_i32, read_ptr};

pub(crate) const MISSION_TYPE_DAILY: i32 = 1;
const SCENE_HOME: i32 = 2;
const VIEW_HOME_HUB: i32 = 101;
const VIEW_MISSION: i32 = 5400;
const VIEW_DAY_CHANGE_HUB: i32 = 4;
const DAILY_RACE_TICKET_ITEM: i32 = 96;

pub(crate) const LEGEND_RACE_TICKET_ITEM: i32 = 168;
const MAX_MISSIONS: i32 = 8192;

const MISSION_VIEW_DISPLAY_TYPE: usize = 0x38;
const TEXT_MISSION_NAME: i32 = 67;

type GetHaveItemNumFn = unsafe extern "C" fn(*mut c_void, i32, *const c_void) -> i32;
type StaticObscuredFn = unsafe extern "C" fn(*mut u8, *const c_void) -> *mut u8;
type GetItemNameFn = unsafe extern "C" fn(i32, i32, *const c_void) -> *mut c_void;
type BoolGetterFn = unsafe extern "C" fn(*mut c_void) -> bool;

mod field {
    pub const ID: usize = 0x10;
    pub const STATE: usize = 0x24;
    pub const EXEC_COUNT: usize = 0x28;
    pub const NAME: usize = 0x40;
    pub const TYPE: usize = 0x48;
    pub const CONDITION_TYPE: usize = 0x4c;
    pub const CONDITION_VALUE1: usize = 0x50;
    pub const CONDITION_NUM: usize = 0x54;
    pub const STEP_GROUP: usize = 0x58;
    pub const STEP_ORDER: usize = 0x5c;
    pub const DISP_ORDER: usize = 0x60;
    pub const ITEM_CATEGORY: usize = 0x64;
    pub const ITEM_ID: usize = 0x68;
    pub const ITEM_NUM: usize = 0x6c;
    pub const TRANSITION: usize = 0x70;
    pub const DATE_CHECK: usize = 0x74;
    pub const START_DATE: usize = 0x78;
    pub const END_DATE: usize = 0x80;
}

pub(crate) fn state_name(state: i32) -> &'static str {
    match state {
        0 => "not_clear",
        1 => "clear",
        2 => "got_reward",
        _ => "unknown",
    }
}

unsafe fn read_i64(ptr: *mut c_void, offset: usize) -> i64 {
    std::ptr::read_unaligned((ptr as *const u8).add(offset) as *const i64)
}

unsafe fn read_bool(ptr: *mut c_void, offset: usize) -> bool {
    std::ptr::read_unaligned((ptr as *const u8).add(offset)) != 0
}

unsafe fn dict_int_values(dict: *mut c_void, max: i32) -> Vec<(i32, *mut c_void)> {
    if dict.is_null() {
        return Vec::new();
    }
    let entries = read_ptr(dict, 0x18);
    let count = read_i32(dict, 0x20);
    if entries.is_null() || count <= 0 || count > max {
        return Vec::new();
    }
    let length = read_i32(entries, 0x18);
    (0..count.min(length).max(0) as usize)
        .filter_map(|i| {
            let base = 0x20 + i * 0x18;
            let value = read_ptr(entries, base + 0x10);
            (!value.is_null()).then(|| (read_i32(entries, base + 8), value))
        })
        .collect()
}

unsafe fn item_name(get_api: GetApiFn, category: i32, item_id: i32) -> Option<String> {
    let class = gallop_class("DialogItemInformation")?;
    let f: GetItemNameFn = get_method(class, "GetItemName", 2)?;
    let text = f(category, item_id, std::ptr::null());
    trainer_profile::unity_string(get_api, text).filter(|s| !s.is_empty())
}

unsafe fn mission_json(get_api: GetApiFn, m: *mut c_void, names: bool) -> Value {
    let int = |offset| read_i32(m, offset);
    let id = trainer_profile::decode_int(m, field::ID).ok();
    let exec = trainer_profile::decode_int(m, field::EXEC_COUNT).ok();
    let state = int(field::STATE);
    let (category, item_id, item_num) = (
        int(field::ITEM_CATEGORY),
        int(field::ITEM_ID),
        int(field::ITEM_NUM),
    );
    let reward_name = if names && item_id > 0 {
        item_name(get_api, category, item_id)
    } else {
        None
    };
    json!({
        "id": id,
        "name": trainer_profile::unity_string(get_api, read_ptr(m, field::NAME)).unwrap_or_default(),
        "type": int(field::TYPE),
        "state": state,
        "state_name": state_name(state),
        "progress": [exec, int(field::CONDITION_NUM)],
        "condition": { "type": int(field::CONDITION_TYPE), "value1": int(field::CONDITION_VALUE1) },
        "reward": { "category": category, "id": item_id, "num": item_num, "name": reward_name },
        "transition_type": int(field::TRANSITION),
        "step": [int(field::STEP_GROUP), int(field::STEP_ORDER)],
        "order": int(field::DISP_ORDER),
        "date_check": read_bool(m, field::DATE_CHECK),
        "start": read_i64(m, field::START_DATE),
        "end": read_i64(m, field::END_DATE),
    })
}

unsafe fn mission_screen() -> Value {
    let Some(scene) = scene_api() else {
        return json!({ "ready": false, "error": "SceneManager API unavailable" });
    };
    let manager = (scene.get_singleton)(scene.manager_class as *mut c_void);
    if manager.is_null() {
        return json!({ "ready": false, "error": "SceneManager instance unavailable" });
    }
    let scene_id = (scene.get_scene_id)(manager);
    let view_id = (scene.get_view_id)(manager);
    let hub = (scene.get_view_controller)(manager);
    let nested = match (
        scene_id == SCENE_HOME && view_id == VIEW_HOME_HUB,
        scene.get_recursive_view_id,
    ) {
        (true, Some(get)) if !hub.is_null() => Some(get(hub)),
        _ => None,
    };
    let mut display_type = None;
    if nested == Some(VIEW_MISSION) {
        let child = get_method::<GetObjectFn>(
            scene.hub_base_class as *mut c_void,
            "get_ChildCurrentController",
            0,
        )
        .map(|get| get(hub))
        .unwrap_or(std::ptr::null_mut());
        let class = gallop_class("MissionViewController");

        if !child.is_null() && class == Some(std::ptr::read_unaligned(child as *const *mut c_void))
        {
            display_type = Some(read_i32(child, MISSION_VIEW_DISPLAY_TYPE));
        }
    }
    json!({
        "scene": scene_id,
        "view": view_id,
        "nested": nested,
        "display_type": display_type,
        "ready": display_type.is_some_and(|t| t != 0),
    })
}

pub(crate) unsafe fn missions_daily_json(all: bool) -> Result<Value, String> {
    let rt = Rt::new()?;
    let manager = rt.work_manager()?;
    let data = rt.ptr(manager, "get_MissionData")?;
    if data.is_null() {
        return Err("WorkMissionData unavailable".to_owned());
    }
    let dict = rt.ptr(data, "get_MissionDict")?;
    let mut missions: Vec<Value> = dict_int_values(dict, MAX_MISSIONS)
        .into_iter()
        .filter(|(_, m)| all || read_i32(*m, field::TYPE) == MISSION_TYPE_DAILY)
        .map(|(_, m)| mission_json(rt.get_api, m, !all))
        .collect();
    missions.sort_by_key(|m| {
        (
            m["order"].as_i64().unwrap_or(0),
            m["id"].as_i64().unwrap_or(0),
        )
    });
    let count = |state: i32| {
        missions
            .iter()
            .filter(|m| m["state"] == json!(state))
            .count()
    };
    Ok(json!({
        "screen": mission_screen(),
        "summary": { "not_clear": count(0), "clear": count(1), "got_reward": count(2) },
        "missions": missions,
    }))
}

pub(crate) unsafe fn daily_status_json() -> Result<Value, String> {
    let rt = Rt::new()?;
    let manager = rt.work_manager()?;
    let items = rt.ptr(manager, "get_ItemData")?;
    if items.is_null() {
        return Err("WorkItemData unavailable".to_owned());
    }
    let have_num: GetHaveItemNumFn = rt.method(items, "GetHaveItemNum", 1)?;
    let have = have_num(items, DAILY_RACE_TICKET_ITEM, std::ptr::null());
    let legend_have = have_num(items, LEGEND_RACE_TICKET_ITEM, std::ptr::null());
    let max = ticket_max();
    let user = rt.ptr(manager, "get_UserData")?;
    let rp = if user.is_null() {
        Value::Null
    } else {
        match rt.ptr(user, "get_RacePoint") {
            Ok(point) if !point.is_null() => json!({
                "current": rt.int(point, "CalcCurrentRp").ok(),
                "max": rt.int(point, "get_MaxRp").ok(),
            }),
            _ => Value::Null,
        }
    };
    Ok(json!({
        "daily_race_tickets": { "have": have, "max": max, "item_id": DAILY_RACE_TICKET_ITEM },
        "legend_race_tickets": { "have": legend_have, "item_id": LEGEND_RACE_TICKET_ITEM },
        "rp": rp,
    }))
}

pub(crate) unsafe fn daily_master_missions() -> Result<Vec<Value>, String> {
    use crate::telemetry::{master_rows, Col};
    let api = crate::telemetry::API.ok_or("IL2CPP API unavailable")?;
    let sql = format!(
        "SELECT m.id, m.transition_type, m.condition_num, m.disp_order, m.item_category, m.item_id, m.item_num, \
         t.text FROM mission_data m LEFT JOIN text_data t ON t.id = {TEXT_MISSION_NAME} AND t.\"index\" = m.id \
         WHERE m.mission_type = {MISSION_TYPE_DAILY}"
    );
    let rows = master_rows(
        &api,
        &sql,
        &[
            Col::Int,
            Col::Int,
            Col::Int,
            Col::Int,
            Col::Int,
            Col::Int,
            Col::Int,
            Col::Text,
        ],
    )
    .map_err(|e| format!("master mission_data: {e:?}"))?;
    let get_api = Rt::new().ok().map(|rt| rt.get_api);
    Ok(rows
        .into_iter()
        .map(|mut row| {
            let int = |i: usize| row.get(i).and_then(Value::as_i64).unwrap_or(0) as i32;
            let reward = match get_api {
                Some(api) if int(5) > 0 => item_name(api, int(4), int(5)),
                _ => None,
            };
            row.push(reward.map_or(Value::Null, Value::from));
            Value::from(row)
        })
        .collect())
}

pub(crate) unsafe fn daily_legend_master() -> Result<Vec<Value>, String> {
    use crate::telemetry::{master_rows, Col};
    let api = crate::telemetry::API.ok_or("IL2CPP API unavailable")?;
    let sql = "SELECT d.id, d.start_date, d.cost_num, b.chara_id, \
         d.first_clear_item_category_1, d.first_clear_item_id_1, d.first_clear_item_num_1, \
         d.first_clear_item_category_2, d.first_clear_item_id_2, d.first_clear_item_num_2, \
         d.race_instance_id, rc.race_track_id, rc.distance, rc.ground, rc.turn, rc.inout, \
         tc.text, tr.text, tt.text \
         FROM daily_legend_race d \
         JOIN legend_race_boss_npc b ON b.id = d.legend_race_boss_npc_id \
         JOIN race_instance ri ON ri.id = d.race_instance_id \
         JOIN race r ON r.id = ri.race_id \
         JOIN race_course_set rc ON rc.id = r.course_set \
         LEFT JOIN text_data tc ON tc.id = 6 AND tc.\"index\" = b.chara_id \
         LEFT JOIN text_data tr ON tr.id = 28 AND tr.\"index\" = d.race_instance_id \
         LEFT JOIN text_data tt ON tt.id = 31 AND tt.\"index\" = rc.race_track_id \
         ORDER BY d.id";
    let mut cols = vec![Col::Int; 16];
    cols.extend([Col::Text, Col::Text, Col::Text]);
    let rows = master_rows(&api, sql, &cols).map_err(|e| format!("master daily_legend_race: {e:?}"))?;
    Ok(rows.into_iter().map(Value::from).collect())
}

unsafe fn ticket_max() -> Option<i32> {
    let class = gallop_class("ServerDefine")?;
    let f: StaticObscuredFn = get_method(class, "get_DailyRaceTicketMax", 0)?;
    let mut buf = [0u8; 32];
    let out = f(buf.as_mut_ptr(), std::ptr::null());
    let value = if out.is_null() { buf.as_mut_ptr() } else { out };
    trainer_profile::decode_int(value as *mut c_void, 0)
        .ok()
        .filter(|n| *n > 0)
}

pub(crate) unsafe fn day_change_relogin() -> Result<Value, String> {
    let scene = scene_api().ok_or("SceneManager API unavailable")?;
    let manager = (scene.get_singleton)(scene.manager_class as *mut c_void);
    if manager.is_null() {
        return Err("SceneManager instance unavailable".to_owned());
    }
    let scene_id = (scene.get_scene_id)(manager);
    let view_id = (scene.get_view_id)(manager);
    if scene_id != SCENE_HOME || view_id != VIEW_HOME_HUB {
        return Err(format!(
            "relogin only from the Home hub (scene 2, view 101); now scene {scene_id}, view {view_id}"
        ));
    }
    if let Some(running) =
        get_method::<BoolGetterFn>(scene.manager_class as *mut c_void, "get_IsRunChangeView", 0)
    {
        if running(manager) {
            return Err("the game is changing views; retry when it settles".to_owned());
        }
    }
    let change_view: ChangeViewFn = get_method(scene.manager_class as *mut c_void, "ChangeView", 5)
        .ok_or("SceneManager.ChangeView with 5 arguments was not found")?;
    crate::telemetry::debug_log("[screen][daily] ChangeView(DayChangeHub=4, force=true): relogin");
    change_view(
        manager,
        VIEW_DAY_CHANGE_HUB,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        true,
    );
    Ok(json!({ "status": "started", "view": VIEW_DAY_CHANGE_HUB }))
}

#[cfg(test)]
mod tests;
