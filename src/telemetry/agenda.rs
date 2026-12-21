//! Captures Independent Training agendas from server responses.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::*;

const REQUEST_SCENARIO_OFFSET: usize = 0x88;
const NAMESPACE: &str = "Gallop.MsgPack.Formatters";
const HTTP_IMAGES: [&str; 2] = ["umamusume.Http.dll", "umamusume.Http"];
const FILE_NAME: &str = "agendas.json";

static LAST_SCENARIO: AtomicI32 = AtomicI32::new(0);
static ORIG_PRESTART_REQ: AtomicUsize = AtomicUsize::new(0);
static ORIG_PRESTART_RES: AtomicUsize = AtomicUsize::new(0);
static ORIG_RESERVE_REQ: AtomicUsize = AtomicUsize::new(0);
static ORIG_RESERVE_RES: AtomicUsize = AtomicUsize::new(0);

static CACHE: Mutex<Option<BTreeMap<i32, Value>>> = Mutex::new(None);

type SerializeFn = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    i32,
    *mut c_void,
    *mut c_void,
    *const c_void,
) -> i32;
type DeserializeFn = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    i32,
    *mut c_void,
    *mut i32,
    *const c_void,
) -> *mut c_void;

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn normalize_agenda(
    info: &Value,
    scenario_id: i32,
    fetched_at: i64,
    source: &str,
) -> Option<Value> {
    let info = info.as_object()?;
    let decks = info.get("reserved_race_array")?.as_array()?;
    let decks: Vec<Value> = decks
        .iter()
        .filter_map(|deck| {
            let deck_num = deck.get("deck_num")?.as_i64()?;
            let name = deck
                .get("deck_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let races: Vec<Value> = deck
                .get("race_array")
                .and_then(Value::as_array)
                .map(|races| {
                    races
                        .iter()
                        .filter_map(|r| {
                            Some(json!({
                                "year": r.get("year")?.as_i64()?,
                                "program_id": r.get("program_id")?.as_i64()?,
                            }))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(json!({
                "deck_num": deck_num,
                "name": if name.is_empty() { format!("Agenda {deck_num}") } else { name },
                "race_count": races.len(),
                "races": races,
            }))
        })
        .collect();
    Some(json!({
        "scenario_id": scenario_id,
        "default_deck_num": info.get("default_deck_num").and_then(Value::as_i64).unwrap_or(0),
        "fetched_at": fetched_at,
        "source": source,
        "decks": decks,
    }))
}

fn load_file() -> BTreeMap<i32, Value> {
    let Ok(text) = std::fs::read_to_string(output_path(FILE_NAME)) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
        .collect()
}

fn with_cache<R>(f: impl FnOnce(&mut BTreeMap<i32, Value>) -> R) -> Option<R> {
    let mut guard = CACHE.lock().ok()?;
    let cache = guard.get_or_insert_with(load_file);
    Some(f(cache))
}

fn store(scenario_id: i32, entry: Value) {
    let snapshot = with_cache(|cache| {
        cache.insert(scenario_id, entry);
        Value::Object(
            cache
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    });
    if let Some(snapshot) = snapshot {
        write_json_file(&output_path(FILE_NAME), snapshot, "agendas");
    }
}

pub(crate) fn with_scenario(mut entry: Value, scenario_id: i32, how: &str) -> Value {
    entry["scenario_id"] = json!(scenario_id);
    entry["scenario_source"] = json!(how);
    entry
}

fn save(entry: Value, source: &str) {
    let scenario_id = entry["scenario_id"].as_i64().unwrap_or(0) as i32;
    debug_log(&format!(
        "[agenda] {source}: captured {} deck(s) for scenario {scenario_id} ({})",
        entry["decks"].as_array().map_or(0, Vec::len),
        entry["scenario_source"].as_str().unwrap_or("?")
    ));
    store(scenario_id, entry);
}

pub(crate) fn agendas_json(scenario_id: Option<i32>) -> Value {
    with_cache(|cache| match scenario_id {
        Some(id) => cache.get(&id).cloned().unwrap_or(Value::Null),
        None => Value::Array(cache.values().cloned().collect()),
    })
    .unwrap_or(Value::Null)
}

unsafe fn capture_response(response: *mut c_void, source: &str) {
    let Some(value) = object_value(response) else {
        debug_log(&format!(
            "[agenda] {source}: response could not be converted"
        ));
        return;
    };
    let data = value.get("data");
    let keys: Vec<&str> = data
        .and_then(Value::as_object)
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    debug_log(&format!("[agenda] {source}: response data keys {keys:?}"));

    let from_response = data
        .and_then(|d| {
            d.get("scenario_id").or_else(|| {
                d.get("reserved_race_info")
                    .and_then(|r| r.get("scenario_id"))
            })
        })
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .filter(|v| *v > 0);
    let remembered = LAST_SCENARIO.swap(0, Ordering::AcqRel);
    let known = from_response
        .map(|id| (id, "response"))
        .or_else(|| (remembered > 0).then_some((remembered, "request")));
    let Some(info) = value.get("data").and_then(|d| d.get("reserved_race_info")) else {
        debug_log(&format!(
            "[agenda] {source}: response has no data.reserved_race_info"
        ));
        return;
    };
    let Some(entry) = normalize_agenda(info, 0, now_seconds(), source) else {
        debug_log(&format!(
            "[agenda] {source}: reserved_race_info has an unexpected shape"
        ));
        return;
    };
    if let Some((id, how)) = known {
        save(with_scenario(entry, id, how), source);
        return;
    }

    let source = source.to_owned();
    let queued = crate::runtime::post_to_main(move || {
        let (id, how) = match unsafe { crate::screen::career_start_scenario_id() } {
            Some(id) => (id, "career_start"),
            None => (0, "unknown"),
        };
        save(with_scenario(entry, id, how), &source);
    });
    if !queued {
        debug_log("[agenda] main thread unavailable; agenda not stored");
    }
}

unsafe fn remember_scenario(value: *mut c_void) {
    if value.is_null() {
        debug_log("[agenda] request Serialize hit with null value");
        return;
    }
    let by_name = object_value(value)
        .and_then(|v| v.get("scenario_id").and_then(Value::as_i64))
        .map(|v| v as i32);
    let by_offset =
        std::ptr::read_unaligned((value as *const u8).add(REQUEST_SCENARIO_OFFSET) as *const i32);
    debug_log(&format!(
        "[agenda] request Serialize: scenario_id by_name={by_name:?} by_offset={by_offset}"
    ));
    let id = by_name.unwrap_or(by_offset);

    let id = if (1..10_000).contains(&id) { id } else { 0 };
    LAST_SCENARIO.store(id, Ordering::Release);
}

unsafe fn call_serialize(
    orig: &AtomicUsize,
    this: *mut c_void,
    bytes: *mut c_void,
    offset: i32,
    value: *mut c_void,
    resolver: *mut c_void,
    method: *const c_void,
) -> i32 {
    remember_scenario(value);
    let original: SerializeFn = std::mem::transmute(orig.load(Ordering::Acquire));
    original(this, bytes, offset, value, resolver, method)
}

unsafe fn call_deserialize(
    orig: &AtomicUsize,
    this: *mut c_void,
    bytes: *mut c_void,
    offset: i32,
    resolver: *mut c_void,
    read_size: *mut i32,
    method: *const c_void,
    source: &str,
) -> *mut c_void {
    let original: DeserializeFn = std::mem::transmute(orig.load(Ordering::Acquire));
    let response = original(this, bytes, offset, resolver, read_size, method);
    if !response.is_null() {
        let _ = std::panic::catch_unwind(|| capture_response(response, source));
    }
    response
}

unsafe extern "C" fn prestart_req_hook(
    this: *mut c_void,
    bytes: *mut c_void,
    offset: i32,
    value: *mut c_void,
    resolver: *mut c_void,
    method: *const c_void,
) -> i32 {
    call_serialize(
        &ORIG_PRESTART_REQ,
        this,
        bytes,
        offset,
        value,
        resolver,
        method,
    )
}

unsafe extern "C" fn reserve_req_hook(
    this: *mut c_void,
    bytes: *mut c_void,
    offset: i32,
    value: *mut c_void,
    resolver: *mut c_void,
    method: *const c_void,
) -> i32 {
    call_serialize(
        &ORIG_RESERVE_REQ,
        this,
        bytes,
        offset,
        value,
        resolver,
        method,
    )
}

unsafe extern "C" fn prestart_res_hook(
    this: *mut c_void,
    bytes: *mut c_void,
    offset: i32,
    resolver: *mut c_void,
    read_size: *mut i32,
    method: *const c_void,
) -> *mut c_void {
    call_deserialize(
        &ORIG_PRESTART_RES,
        this,
        bytes,
        offset,
        resolver,
        read_size,
        method,
        "idle_single_mode/pre_start",
    )
}

unsafe extern "C" fn reserve_res_hook(
    this: *mut c_void,
    bytes: *mut c_void,
    offset: i32,
    resolver: *mut c_void,
    read_size: *mut i32,
    method: *const c_void,
) -> *mut c_void {
    call_deserialize(
        &ORIG_RESERVE_RES,
        this,
        bytes,
        offset,
        resolver,
        read_size,
        method,
        "idle_single_mode/multi_race_reserve_deck",
    )
}

unsafe fn formatter_method(api: &Api, class_name: &str, method: &str, args: i32) -> Option<usize> {
    for image_name in HTTP_IMAGES {
        if let Some(class) = resolve_class(api, image_name, NAMESPACE, class_name) {
            let addr = (api.il2cpp_get_method_addr)(class, c_str(method), args);
            return (!addr.is_null()).then_some(addr as usize);
        }
    }
    None
}

pub(crate) unsafe fn install_agenda_hooks(api: &Api) {
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    if interceptor.is_null() {
        debug_log("[agenda] hooks not installed: interceptor is null");
        return;
    }
    let targets: [(&str, &str, i32, *mut c_void, &AtomicUsize); 4] = [
        (
            "IdleSingleModePreStartRequestFormatter",
            "Serialize",
            4,
            prestart_req_hook as *mut c_void,
            &ORIG_PRESTART_REQ,
        ),
        (
            "IdleSingleModePreStartResponseFormatter",
            "Deserialize",
            4,
            prestart_res_hook as *mut c_void,
            &ORIG_PRESTART_RES,
        ),
        (
            "IdleSingleModeMultiRaceReserveDeckRequestFormatter",
            "Serialize",
            4,
            reserve_req_hook as *mut c_void,
            &ORIG_RESERVE_REQ,
        ),
        (
            "IdleSingleModeMultiRaceReserveDeckResponseFormatter",
            "Deserialize",
            4,
            reserve_res_hook as *mut c_void,
            &ORIG_RESERVE_RES,
        ),
    ];
    let mut done = [false; 4];
    for _ in 0..60 {
        for (i, (class, method, args, hook, orig)) in targets.iter().enumerate() {
            if done[i] {
                continue;
            }
            let Some(addr) = formatter_method(api, class, method, *args) else {
                continue;
            };
            done[i] = true;
            let result = (api.interceptor_hook)(interceptor, addr as *mut c_void, *hook);
            if result.is_null() {
                debug_log(&format!("[agenda] hook {class}.{method} failed"));
            } else {
                orig.store(result as usize, Ordering::Release);
                debug_log(&format!("[agenda] hooked {class}.{method}"));
            }
        }
        if done.iter().all(|d| *d) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    debug_log(&format!("[agenda] hook install incomplete: {done:?}"));
}

#[cfg(test)]
mod tests;
