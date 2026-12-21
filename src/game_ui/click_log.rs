//! Click Log (debug): records which UI node a real click hit and what it caused.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::dialog_tree::{alive, array_item, array_len, try_with_rt, Rt};
use super::controller::{canvas_in_chain, transform_chain};
use super::dialogs::read_dialog_string;
#[cfg(feature = "debug-api")]
use crate::telemetry::debug_log;
use crate::telemetry::now_millis;

const MAX_ENTRIES: usize = 300;

#[cfg(feature = "debug-api")]
const RECORD_FOR_MS: u64 = 30 * 60 * 1000;

const DEDUPE_MS: u64 = 150;

const MIN_SETTLE_MS: u64 = 1200;

const QUIET_MS: u64 = 1500;

const MAX_SETTLE_MS: u64 = 20_000;
const MAX_LABEL_NODES: usize = 40;
const MAX_LABEL_DEPTH: usize = 6;
const MAX_COMPONENTS: usize = 24;

const EFFECT_KINDS: [&str; 7] = [
    "dialog_close",
    "dialog_open",
    "screen",
    "step",
    "toast",
    "loading_start",
    "loading_end",
];

static REC_UNTIL: AtomicU64 = AtomicU64::new(0);
static LAST_CLICK: AtomicU64 = AtomicU64::new(0);

static LOG: Mutex<Log> = Mutex::new(Log {
    next_id: 1,
    rev: 0,
    epoch: 0,
    entries: VecDeque::new(),
});

static AGNES_ACTION: Mutex<Option<(String, String, Vec<usize>)>> = Mutex::new(None);

type ObjFn0 = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

struct Entry {
    value: Value,
    ms: u64,

    seq: Option<u64>,
    done: bool,
}

struct Log {
    next_id: u64,

    rev: u64,

    #[cfg_attr(not(feature = "debug-api"), allow(dead_code))]
    epoch: u64,
    entries: VecDeque<Entry>,
}

pub(super) fn set_agnes_action(action: Option<(String, String, Vec<usize>)>) {
    *AGNES_ACTION.lock().unwrap_or_else(|e| e.into_inner()) = action;
}

pub(super) fn recording() -> bool {
    now_millis() < REC_UNTIL.load(Ordering::Relaxed)
}

fn lock_log() -> std::sync::MutexGuard<'static, Log> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn on_click(this: usize, hook: &'static str) {
    if !recording() {
        return;
    }
    let ms = now_millis();
    if ms.saturating_sub(LAST_CLICK.swap(ms, Ordering::Relaxed)) < DEDUPE_MS {
        return;
    }
    let mark = super::controller::monitor_mark();
    let agnes = AGNES_ACTION
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let mut value = match unsafe { try_with_rt(|rt| describe(rt, this as *mut c_void)) } {
        Some(Ok(v)) => v,
        Some(Err(e)) => json!({ "error": e }),

        None => match &agnes {
            Some((canvas, path, ip)) => json!({ "canvas": canvas, "path": path, "ip": ip }),
            None => json!({ "error": "click while the plugin was acting, path not readable" }),
        },
    };
    value["source"] = json!(if agnes.is_some() { "agnes" } else { "user" });
    value["hook"] = json!(hook);
    value["ms"] = json!(ms);
    value["screen_before"] = json!(mark.as_ref().map(|(_, s)| s.clone()));
    value["status"] = json!("pending");
    value["effect"] = Value::Null;

    let mut log = lock_log();
    let id = log.next_id;
    log.next_id += 1;
    log.rev += 1;
    value["id"] = json!(id);
    value["rev"] = json!(log.rev);
    if log.entries.len() >= MAX_ENTRIES {
        log.entries.pop_front();
    }
    log.entries.push_back(Entry {
        value,
        ms,
        seq: mark.map(|(seq, _)| seq),
        done: false,
    });
}

/// Describes the clicked node: class, kind, canvas/path/ip like a Controller snapshot, label and
/// component.
unsafe fn describe(rt: &mut Rt, comp: *mut c_void) -> Result<Value, String> {
    if !alive(comp) {
        return Err("button was destroyed".into());
    }
    let class = (rt.object_get_class)(comp);
    let class_name = rt.class_full_name(class);
    let anc = rt.ancestry(class);
    let has = |n: &str| anc.iter().any(|a| a == n);
    let kind = if has("UnityEngine.UI.Toggle") {
        "toggle"
    } else if has("UnityEngine.UI.Slider") {
        "slider"
    } else if has("UnityEngine.UI.InputField") {
        "input"
    } else if has("UnityEngine.UI.Button") {
        "button"
    } else {
        "selectable"
    };

    let node = (rt.component_transform)(comp);
    let chain = transform_chain(rt, node);
    let found = canvas_in_chain(rt, &chain);
    let names = |from: usize| {
        chain[from..]
            .iter()
            .map(|(_, n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join("/")
    };
    let (canvas, path, ip) = match found {
        Some((i, name)) => {
            let ip: Vec<i32> = chain[i + 1..].iter().map(|(_, _, idx)| *idx).collect();
            (json!(name), names(i), json!(ip))
        }
        None => (Value::Null, names(0), Value::Null),
    };

    let go = (rt.component_game_object)(comp);
    let mut components = Vec::new();
    if alive(go) {
        let list = (rt.go_get_components)(
            go,
            rt.component_type_object as *mut c_void,
            true,
            false,
            true,
            false,
            std::ptr::null_mut(),
        ) as *const u8;
        for i in 0..array_len(list).min(MAX_COMPONENTS) {
            let c = array_item(list, i);
            if alive(c) {
                let n = rt.class_full_name((rt.object_get_class)(c));
                if n != "UnityEngine.RectTransform" && n != "UnityEngine.CanvasRenderer" {
                    components.push(n);
                }
            }
        }
    }

    let mut texts = Vec::new();
    let mut budget = MAX_LABEL_NODES;
    texts_under(rt, node, 0, &mut budget, &mut texts);

    Ok(json!({
        "class": class_name,
        "kind": kind,
        "canvas": canvas,
        "path": path,
        "ip": ip,
        "label": texts.join(" "),
        "components": components,
    }))
}

/// Visible text in the node and its children.
unsafe fn texts_under(
    rt: &mut Rt,
    t: *mut c_void,
    depth: usize,
    budget: &mut usize,
    out: &mut Vec<String>,
) {
    if *budget == 0 || out.len() >= 4 || !alive(t) {
        return;
    }
    *budget -= 1;
    let go = (rt.component_game_object)(t);
    if !alive(go) || (rt.go_active_self)(go) == 0 {
        return;
    }
    let list = (rt.go_get_components)(
        go,
        rt.component_type_object as *mut c_void,
        true,
        false,
        true,
        false,
        std::ptr::null_mut(),
    ) as *const u8;
    for i in 0..array_len(list).min(MAX_COMPONENTS) {
        let c = array_item(list, i);
        if !alive(c) {
            continue;
        }
        let class = (rt.object_get_class)(c);
        let anc = rt.ancestry(class);
        if !anc
            .iter()
            .any(|a| a == "UnityEngine.UI.Text" || a == "TMPro.TMP_Text")
        {
            continue;
        }
        let getter = rt.find_method(class, "get_text", 0);
        if getter == 0 {
            continue;
        }
        let text = read_dialog_string(std::mem::transmute::<usize, ObjFn0>(getter)(c) as *const u8);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() && !out.contains(&text) {
            out.push(text.chars().take(60).collect());
        }
    }
    if depth >= MAX_LABEL_DEPTH {
        return;
    }
    let count = (rt.transform_child_count)(t).max(0);
    for i in 0..count {
        texts_under(rt, (rt.transform_get_child)(t, i), depth + 1, budget, out);
    }
}

/// Resolves the effects of pending clicks after each state read. `force` closes all of them.
pub(super) fn settle(force: bool) {
    let now = now_millis();
    let mut log = lock_log();
    if log.entries.iter().all(|e| e.done) {
        return;
    }
    let count = log.entries.len();
    let mut edges = Vec::new();
    for i in 0..count {
        if log.entries[i].done {
            continue;
        }
        let ms = log.entries[i].ms;
        let next_ms = log.entries.get(i + 1).map(|e| e.ms);
        let end_ms = next_ms.unwrap_or(now);
        let (events, busy, screen_now) =
            super::controller::monitor_events_after(log.entries[i].seq, ms);
        let events: Vec<Value> = events
            .into_iter()
            .filter(|e| {
                let kind = e["kind"].as_str().unwrap_or("");
                EFFECT_KINDS.contains(&kind) && e["ms"].as_u64().unwrap_or(0) < end_ms
            })
            .collect();
        let last_change = events
            .iter()
            .filter_map(|e| e["ms"].as_u64())
            .max()
            .unwrap_or(ms)
            .max(ms);

        let done = force
            || next_ms.is_some()
            || now.saturating_sub(ms) >= MAX_SETTLE_MS
            || (now.saturating_sub(ms) >= MIN_SETTLE_MS
                && now.saturating_sub(last_change) >= QUIET_MS
                && !busy);
        let api = crate::telemetry::trace_requests_between(ms, end_ms);
        let effect = build_effect(
            &events,
            ms,
            last_change,
            api,
            (done && next_ms.is_none()).then(|| screen_now.clone()),
        );
        let changed = log.entries[i].value["effect"] != effect || done;
        if done {
            let to = match log.entries.get(i + 1) {
                Some(next) => next.value["screen_before"].as_str().map(str::to_owned),
                None => Some(screen_now.clone()),
            };
            edges.push((log.entries[i].value.clone(), effect.clone(), to));
        }
        if changed {
            log.rev += 1;
            let rev = log.rev;
            let entry = &mut log.entries[i];
            entry.value["effect"] = effect;
            entry.value["rev"] = json!(rev);
            if done {
                entry.done = true;
                entry.value["status"] = json!("done");
            }
        }
    }
    drop(log);

    for (entry, effect, to) in edges {
        super::ui_map::note_click(&entry, &effect, to);
    }
}

fn build_effect(
    events: &[Value],
    click_ms: u64,
    last_change: u64,
    api: Option<Vec<String>>,
    screen_after: Option<String>,
) -> Value {
    let text = |e: &Value, key: &str| e["detail"][key].as_str().unwrap_or("").to_owned();
    let mut summary = Vec::new();
    let mut loading = false;
    for e in events {
        match e["kind"].as_str().unwrap_or("") {
            "dialog_close" => summary.push(format!("Closed popup \"{}\"", text(e, "title"))),
            "dialog_open" => summary.push(format!("Opened popup \"{}\"", text(e, "title"))),
            "screen" => summary.push(format!("Screen: {} → {}", text(e, "from"), text(e, "to"))),
            "step" => summary.push(format!(
                "Career step: {} → {}",
                text(e, "from"),
                text(e, "to")
            )),
            "toast" => summary.push(format!("Toast \"{}\"", text(e, "text"))),
            "loading_start" if !loading => {
                loading = true;
                summary.push("Loading".to_owned());
            }
            _ => {}
        }
    }
    let api_list = api.clone().unwrap_or_default();
    if !api_list.is_empty() {
        summary.push(format!("API: {}", api_list.join(", ")));
    }
    if summary.is_empty() {
        summary
            .push("No screen or popup change (maybe only a selection changed)".to_owned());
    }
    let compact: Vec<Value> = events
        .iter()
        .map(|e| {
            json!({
                "after_ms": e["ms"].as_u64().unwrap_or(click_ms).saturating_sub(click_ms),
                "kind": e["kind"],
                "detail": e["detail"],
            })
        })
        .collect();
    json!({
        "summary": summary,
        "events": compact,

        "api": api,
        "settle_ms": last_change.saturating_sub(click_ms),
        "screen_after": screen_after,
    })
}

#[cfg(feature = "debug-api")]
fn status_fields(v: &mut Value) {
    let until = REC_UNTIL.load(Ordering::Relaxed);
    v["recording"] = json!(recording());
    v["until_ms"] = json!(if recording() { Some(until) } else { None });
}

#[cfg(feature = "debug-api")]
pub(crate) fn click_log_state(since: u64, epoch: u64) -> Value {
    if recording() {
        REC_UNTIL.store(now_millis() + RECORD_FOR_MS, Ordering::Relaxed);
        super::controller::keep_monitor_alive();
    }
    let log = lock_log();
    let since = if epoch == log.epoch { since } else { 0 };
    let entries: Vec<&Value> = log
        .entries
        .iter()
        .map(|e| &e.value)
        .filter(|v| v["rev"].as_u64().unwrap_or(0) > since)
        .collect();
    let mut v = json!({
        "epoch": log.epoch,
        "rev": log.rev,
        "first_id": log.entries.front().map(|e| e.value["id"].clone()),
        "entries": entries,
    });
    drop(log);
    status_fields(&mut v);
    v
}

#[cfg(feature = "debug-api")]
pub(crate) fn click_log_set_recording(on: bool) -> Value {
    if on {
        REC_UNTIL.store(now_millis() + RECORD_FOR_MS, Ordering::Relaxed);
        super::controller::keep_monitor_alive();
        debug_log("[click-log] recording on");
    } else {
        REC_UNTIL.store(0, Ordering::Relaxed);
        settle(true);
        debug_log("[click-log] recording off");
    }
    let mut v = json!({});
    status_fields(&mut v);
    v
}

#[cfg(feature = "debug-api")]
pub(crate) fn click_log_clear() -> Value {
    let mut log = lock_log();
    log.entries.clear();
    log.epoch = now_millis();
    log.rev = 0;
    let mut v = json!({ "epoch": log.epoch });
    drop(log);
    status_fields(&mut v);
    v
}

#[cfg(test)]
mod tests;
