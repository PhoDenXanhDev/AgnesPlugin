//! `account` and `career/state` queries read from `WorkDataManager`.

use std::ffi::{c_void, CString};

use serde_json::{json, Value};

use super::*;
use crate::telemetry::{read_i32, read_ptr};

const ITEM_CATEGORY_RECOVER_TP: i32 = 20;
const MAX_ITEMS: i32 = 256;

const MASTER_ITEM_EFFECT_TYPE: usize = 0x1c;
const MASTER_ITEM_EFFECT_VALUE: usize = 0x24;
const CARROT_STONE_CHARGE: usize = 0x10;
const CARROT_STONE_FREE: usize = 0x24;

type ObjFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type IntFn = unsafe extern "C" fn(*mut c_void) -> i32;
type LongFn = unsafe extern "C" fn(*mut c_void) -> i64;
type BoolFn = unsafe extern "C" fn(*mut c_void) -> bool;
type ListByCategoryFn = unsafe extern "C" fn(*mut c_void, i32, bool) -> *mut c_void;
type SingletonFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

pub(super) struct Rt {
    pub(super) get_api: GetApiFn,
    pub(super) object_get_class: ObjFn,
}

impl Rt {
    pub(super) unsafe fn new() -> Result<Self, String> {
        let get_api = *GET_API.get().ok_or("Hachimi API is not initialized")?;
        let object_get_class: ObjFn =
            super::support_formation::load_api_with_symbol(get_api, "il2cpp_object_get_class")
                .ok_or("il2cpp_object_get_class unavailable")?;
        Ok(Self {
            get_api,
            object_get_class,
        })
    }

    pub(super) unsafe fn method<T: Copy>(
        &self,
        object: *mut c_void,
        name: &str,
        args: i32,
    ) -> Result<T, String> {
        if object.is_null() {
            return Err(format!("{name}: object is null"));
        }
        let class = (self.object_get_class)(object);
        get_method(class, name, args).ok_or_else(|| format!("{name} unavailable"))
    }

    pub(super) unsafe fn ptr(
        &self,
        object: *mut c_void,
        name: &str,
    ) -> Result<*mut c_void, String> {
        let f: ObjFn = self.method(object, name, 0)?;
        Ok(f(object))
    }

    pub(super) unsafe fn int(&self, object: *mut c_void, name: &str) -> Result<i32, String> {
        let f: IntFn = self.method(object, name, 0)?;
        Ok(f(object))
    }

    pub(super) unsafe fn long(&self, object: *mut c_void, name: &str) -> Result<i64, String> {
        let f: LongFn = self.method(object, name, 0)?;
        Ok(f(object))
    }

    pub(super) unsafe fn boolean(&self, object: *mut c_void, name: &str) -> Result<bool, String> {
        let f: BoolFn = self.method(object, name, 0)?;
        Ok(f(object))
    }

    pub(super) unsafe fn string(&self, object: *mut c_void, name: &str) -> Result<String, String> {
        let value = self.ptr(object, name)?;
        Ok(trainer_profile::unity_string(self.get_api, value).unwrap_or_default())
    }

    pub(super) unsafe fn work_manager(&self) -> Result<*mut c_void, String> {
        let image = trainees::get_game_image(self.get_api).map_err(str::to_owned)?;
        let ns = CString::new("Gallop").unwrap();
        let name = CString::new("WorkDataManager").unwrap();
        let class =
            trainees::get_class_by_name(self.get_api, image, &ns, &name).map_err(str::to_owned)?;
        let singleton: SingletonFn = load_api(self.get_api, "il2cpp_get_singleton_like_instance")
            .ok_or("singleton accessor unavailable")?;
        let manager = singleton(class);
        if manager.is_null() {
            Err("WorkDataManager instance unavailable (game still loading?)".to_owned())
        } else {
            Ok(manager)
        }
    }
}

unsafe fn server_now_seconds() -> i64 {
    let addr = crate::telemetry::GAME_SERVER_TIME.load(std::sync::atomic::Ordering::Relaxed);
    if addr != 0 {
        let get_time: unsafe extern "C" fn() -> i64 = std::mem::transmute(addr);
        let now = get_time();
        if now > 0 {
            return now;
        }
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn to_seconds(value: i64) -> i64 {
    if value > 100_000_000_000 {
        value / 1000
    } else {
        value
    }
}

pub(super) unsafe fn list_items(list: *mut c_void, max: i32) -> Vec<*mut c_void> {
    if list.is_null() {
        return Vec::new();
    }
    let count = read_i32(list, 0x18);
    if count <= 0 || count > max {
        return Vec::new();
    }
    let items = read_ptr(list, 0x10);
    if items.is_null() {
        return Vec::new();
    }
    (0..count)
        .map(|i| read_ptr(items, 0x20 + i as usize * std::mem::size_of::<usize>()))
        .filter(|p| !p.is_null())
        .collect()
}

unsafe fn tp_json(rt: &Rt, user: *mut c_void) -> Value {
    let Ok(point) = rt.ptr(user, "get_TrainerPoint") else {
        return Value::Null;
    };
    if point.is_null() {
        return Value::Null;
    }
    let current = rt.int(point, "CalcCurrentTp").ok();
    let max = rt.int(point, "get_MaxTp").ok();
    let full_in = rt.int(point, "GetMaxTpRemainingRecoverTime").ok();
    json!({ "current": current, "max": max, "full_in_seconds": full_in })
}

unsafe fn tp_items_json(rt: &Rt, manager: *mut c_void) -> Result<Vec<Value>, String> {
    let items = rt.ptr(manager, "get_ItemData")?;
    if items.is_null() {
        return Err("WorkItemData unavailable".to_owned());
    }
    let by_category: ListByCategoryFn = rt.method(items, "GetListByCategory", 2)?;
    let list = by_category(items, ITEM_CATEGORY_RECOVER_TP, true);
    let mut out = Vec::new();
    for item in list_items(list, MAX_ITEMS) {
        let item_id = rt.int(item, "get_ItemId").unwrap_or(0);
        if item_id <= 0 {
            continue;
        }
        let master = rt
            .ptr(item, "get_ItemMaster")
            .unwrap_or(std::ptr::null_mut());
        out.push(json!({
            "item_id": item_id,
            "name": rt.string(item, "get_Name").unwrap_or_default(),
            "count": rt.int(item, "get_ItemNum").unwrap_or(0),
            "effect_type": (!master.is_null()).then(|| read_i32(master, MASTER_ITEM_EFFECT_TYPE)),
            "recover": (!master.is_null()).then(|| read_i32(master, MASTER_ITEM_EFFECT_VALUE)),
        }));
    }
    Ok(out)
}

unsafe fn carat_json(rt: &Rt, user: *mut c_void) -> Value {
    let Ok(stone) = rt.ptr(user, "get_CarrotStone") else {
        return Value::Null;
    };
    if stone.is_null() {
        return Value::Null;
    }
    let paid = trainer_profile::decode_int(stone, CARROT_STONE_CHARGE).ok();
    let free = trainer_profile::decode_int(stone, CARROT_STONE_FREE).ok();
    let total = match (paid, free) {
        (Some(p), Some(f)) => Some(p as i64 + f as i64),
        _ => None,
    };
    json!({ "paid": paid, "free": free, "total": total })
}

fn tp_cost_halved(campaign: &Value) -> bool {
    let name = campaign
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    name.contains("tp") && (name.contains("halved") || name.contains("half"))
}

pub(crate) unsafe fn current_viewer_id() -> Option<i64> {
    let rt = Rt::new().ok()?;
    let manager = rt.work_manager().ok()?;
    let user = rt.ptr(manager, "get_UserData").ok()?;
    if user.is_null() {
        return None;
    }
    trainer_profile::decode_long(user, 0x10, "ObscuredLong")
        .ok()
        .filter(|id| *id > 0)
}

pub(crate) unsafe fn account_json() -> Result<Value, String> {
    let rt = Rt::new()?;
    let manager = rt.work_manager()?;
    let user = rt.ptr(manager, "get_UserData")?;
    if user.is_null() {
        return Err("WorkUserData unavailable".to_owned());
    }
    let viewer_id = trainer_profile::decode_long(user, 0x10, "ObscuredLong")?;
    let trainer_name = trainer_profile::decode_string(user, 0x38).unwrap_or_default();
    let tp_items = match tp_items_json(&rt, manager) {
        Ok(items) => json!(items),
        Err(e) => json!({ "error": e }),
    };
    let campaigns: Vec<Value> = match crate::telemetry::campaigns_json() {
        Value::Array(list) => list
            .into_iter()
            .map(|mut c| {
                let halved = tp_cost_halved(&c);
                if let Value::Object(map) = &mut c {
                    map.insert("tp_cost_halved".into(), json!(halved));
                }
                c
            })
            .collect(),
        _ => Vec::new(),
    };
    let halved = campaigns.iter().any(|c| c["tp_cost_halved"] == json!(true));
    Ok(json!({
        "viewer_id": viewer_id,
        "trainer_name": trainer_name,
        "tp": tp_json(&rt, user),
        "tp_items": tp_items,
        "carat": carat_json(&rt, user),
        "campaigns": campaigns,
        "tp_cost_halved": halved,
        "tp_needed": if halved { 15 } else { 30 },
    }))
}

pub(crate) unsafe fn career_state_json() -> Result<Value, String> {
    let rt = Rt::new()?;
    let manager = rt.work_manager()?;
    let now = server_now_seconds();

    let idle = rt
        .ptr(manager, "get_IdleSingleModeData")
        .unwrap_or(std::ptr::null_mut());
    let idle_state = if idle.is_null() {
        0
    } else {
        rt.int(idle, "get_State").unwrap_or(0)
    };
    let independent = if idle.is_null() || idle_state == 0 {
        Value::Null
    } else {
        let start_raw = rt.long(idle, "get_StartTime").unwrap_or(0);
        let end_raw = rt.long(idle, "get_EndTime").unwrap_or(0);
        let ends_at = to_seconds(end_raw);
        let seconds_left = if ends_at > 0 {
            (ends_at - now).max(0)
        } else {
            0
        };
        json!({
            "state": idle_state,
            "state_name": match idle_state { 1 => "playing", 2 => "finished", 3 => "log_checked", _ => "unknown" },
            "started_at": to_seconds(start_raw),
            "ends_at": ends_at,
            "seconds_left": seconds_left,
            "finished": idle_state >= 2 || (ends_at > 0 && seconds_left == 0),
            "scenario_id": rt.int(idle, "get_ScenarioId").ok(),
            "chara_id": rt.int(idle, "get_CharaId").ok(),
            "raw": { "start_time": start_raw, "end_time": end_raw },
        })
    };

    let single = rt
        .ptr(manager, "get_SingleMode")
        .unwrap_or(std::ptr::null_mut());
    let normal_playing = !single.is_null()
        && rt
            .boolean(single, "get_IsExistPlayingData")
            .unwrap_or(false);

    let kind = if !independent.is_null() {
        "independent"
    } else if normal_playing {
        "career"
    } else {
        "none"
    };
    Ok(json!({
        "kind": kind,
        "independent": independent,
        "career_in_progress": normal_playing,
        "server_now": now,
    }))
}

#[cfg(test)]
mod tests;
