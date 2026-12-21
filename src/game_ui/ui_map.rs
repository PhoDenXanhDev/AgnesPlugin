//! UI Map (debug): groups Controller snapshots per screen to list every clickable path.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::telemetry::{debug_log, now_millis};

const SETTLE_MS: u64 = 800;
const MAX_LABELS: usize = 8;
const MAX_EDGES: usize = 2000;

static MAP: Mutex<Option<Map>> = Mutex::new(None);

#[derive(Default)]
struct Map {
    loaded: bool,

    screens: BTreeMap<String, Value>,
    edges: Vec<Value>,

    last_key: Option<String>,

    pending: Option<(String, u64)>,
}

fn dir() -> PathBuf {
    let log = crate::telemetry::LOG_FILE
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let base = log
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("hachimi")))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ui_map")
}

fn with_map<R>(f: impl FnOnce(&mut Map) -> R) -> R {
    let mut guard = MAP.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Map::default);
    if !map.loaded {
        map.loaded = true;
        load(map);
    }
    f(map)
}

fn load(map: &mut Map) {
    let Ok(text) = std::fs::read_to_string(dir().join("index.json")) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        debug_log("[ui-map] index.json is broken, starting a new map");
        return;
    };
    for s in v["screens"].as_array().into_iter().flatten() {
        if let Some(key) = s["key"].as_str() {
            map.screens.insert(key.to_owned(), s.clone());
        }
    }
    map.edges = v["edges"].as_array().cloned().unwrap_or_default();
}

fn save_index(map: &Map) {
    if cfg!(test) {
        return;
    }
    let d = dir();
    if let Err(e) = std::fs::create_dir_all(&d) {
        debug_log(&format!("[ui-map] could not create {}: {e}", d.display()));
        return;
    }
    let v = index_json(map);
    let tmp = d.join("index.json.tmp");
    let ok = serde_json::to_vec_pretty(&v)
        .map_err(|e| e.to_string())
        .and_then(|b| std::fs::write(&tmp, b).map_err(|e| e.to_string()))
        .and_then(|_| std::fs::rename(&tmp, d.join("index.json")).map_err(|e| e.to_string()));
    if let Err(e) = ok {
        debug_log(&format!("[ui-map] writing index.json failed: {e}"));
    }
}

fn index_json(map: &Map) -> Value {
    json!({
        "version": 1,
        "updated_ms": now_millis(),
        "screens": map.screens.values().collect::<Vec<_>>(),
        "edges": map.edges,
    })
}

fn stem(key: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let readable: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .split('_')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    let readable: String = readable.chars().take(60).collect();
    format!("{readable}-{:08x}", hash as u32)
}

/// Merges a snapshot into screen `key` and updates its set of interactive paths.
fn ingest(map: &mut Map, key: &str, snap: &Value) -> Value {
    let now = now_millis();
    let st = stem(key);
    let screen = map.screens.entry(key.to_owned()).or_insert_with(|| {
        json!({ "key": key, "stem": st, "first_ms": now, "last_ms": now, "captures": 0, "paths": [] })
    });
    screen["last_ms"] = json!(now);
    screen["captures"] = json!(screen["captures"].as_u64().unwrap_or(0) + 1);
    screen["window"] = snap["window"].clone();
    screen["orientation"] = snap["orientation"].clone();

    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut paths = screen["paths"].as_array().cloned().unwrap_or_default();
    for r in snap["regions"].as_array().into_iter().flatten() {
        let kind = r["kind"].as_str().unwrap_or("");
        if kind == "text" || kind == "frame" {
            continue;
        }
        let (Some(canvas), Some(path)) = (r["canvas"].as_str(), r["path"].as_str()) else {
            continue;
        };
        let id = format!("{canvas}/{path}");
        *counts.entry(id.clone()).or_default() += 1;
        let label = r["label"].as_str().unwrap_or("").to_owned();
        let interactable = r["interactable"].as_bool().unwrap_or(true);
        match paths.iter_mut().find(|p| p["id"] == id) {
            Some(p) => {
                p["seen"] = json!(p["seen"].as_u64().unwrap_or(0) + 1);
                if interactable {
                    p["interactable"] = json!(true);
                }
                let labels = p["labels"].as_array_mut();
                if let Some(labels) = labels {
                    if !label.is_empty()
                        && labels.len() < MAX_LABELS
                        && !labels.iter().any(|l| l == &label)
                    {
                        labels.push(json!(label));
                    }
                }
            }
            None => paths.push(json!({
                "id": id,
                "canvas": canvas,
                "path": path,
                "kind": kind,
                "type": r["type"],
                "labels": if label.is_empty() { json!([]) } else { json!([label]) },
                "interactable": interactable,
                "area": r["area"],
                "rect": [r["x"], r["y"], r["w"], r["h"]],
                "seen": 1,
                "max_dupes": 1,
            })),
        }
    }
    for p in paths.iter_mut() {
        let n = p["id"]
            .as_str()
            .and_then(|id| counts.get(id))
            .copied()
            .unwrap_or(0);
        if n > p["max_dupes"].as_u64().unwrap_or(1) {
            p["max_dupes"] = json!(n);
        }
    }
    screen["paths"] = json!(paths);
    let summary = json!({ "key": key, "stem": st, "paths": screen["paths"].as_array().map(|a| a.len()).unwrap_or(0) });

    if cfg!(test) {
        return summary;
    }
    let d = dir().join("screens");
    let file = d.join(format!("{st}.json"));
    let body = json!({ "key": key, "captured_ms": now, "snapshot": snap });
    let written = std::fs::create_dir_all(&d)
        .map_err(|e| e.to_string())
        .and_then(|_| serde_json::to_vec(&body).map_err(|e| e.to_string()))
        .and_then(|b| std::fs::write(&file, b).map_err(|e| e.to_string()));
    if let Err(e) = written {
        debug_log(&format!("[ui-map] writing {} failed: {e}", file.display()));
    }
    save_index(map);
    summary
}

/// Monitor thread: captures new screens automatically while recording.
pub(super) fn tick() {
    if !super::click_log::recording() {
        return;
    }
    let Some((key, busy, last_event)) = super::controller::map_probe() else {
        return;
    };
    let now = now_millis();
    let due = with_map(|m| {
        if busy {
            m.pending = None;
            return false;
        }
        if m.last_key.as_deref() == Some(key.as_str()) {
            m.pending = None;
            return false;
        }
        match &m.pending {
            Some((k, since)) if *k == key => {
                now.saturating_sub(*since) >= SETTLE_MS
                    && now.saturating_sub(last_event) >= SETTLE_MS
            }
            _ => {
                m.pending = Some((key.clone(), now));
                false
            }
        }
    });
    if !due {
        return;
    }

    match crate::telemetry::controller_snapshot() {
        Ok(snap) => {
            with_map(|m| {
                let still = super::controller::map_probe()
                    .map(|(k, _, _)| k == key)
                    .unwrap_or(false);
                if still {
                    ingest(m, &key, &snap);
                    m.last_key = Some(key.clone());
                    m.pending = None;
                    debug_log(&format!("[ui-map] captured {key}"));
                } else {
                    m.pending = None;
                }
            });
        }
        Err(e) => {
            with_map(|m| m.pending = Some((key.clone(), now)));
            debug_log(&format!("[ui-map] capturing {key} failed: {e}"));
        }
    }
}

pub(super) fn note_click(entry: &Value, effect: &Value, to: Option<String>) {
    if entry["source"] != "user" {
        return;
    }
    let (Some(from), Some(canvas), Some(path)) = (
        entry["screen_before"].as_str(),
        entry["canvas"].as_str(),
        entry["path"].as_str(),
    ) else {
        return;
    };
    let summary = effect["summary"].clone();
    with_map(|m| {
        let found = m.edges.iter_mut().find(|e| {
            e["from"] == from && e["canvas"] == canvas && e["path"] == path && e["to"] == json!(to)
        });
        match found {
            Some(e) => {
                e["count"] = json!(e["count"].as_u64().unwrap_or(0) + 1);
                e["last_ms"] = entry["ms"].clone();
                e["summary"] = summary;
                if e["label"].as_str().unwrap_or("").is_empty() {
                    e["label"] = entry["label"].clone();
                }
            }
            None => {
                if m.edges.len() >= MAX_EDGES {
                    m.edges.remove(0);
                }
                m.edges.push(json!({
                    "from": from,
                    "to": to,
                    "canvas": canvas,
                    "path": path,
                    "ip": entry["ip"],
                    "label": entry["label"],
                    "class": entry["class"],
                    "summary": summary,
                    "count": 1,
                    "last_ms": entry["ms"],
                }));
            }
        }
        save_index(m);
    });
}

#[cfg(feature = "debug-api")]
pub(crate) fn ui_map_index() -> Value {
    let mut v = with_map(|m| index_json(m));
    v["dir"] = json!(dir().display().to_string());
    v["recording"] = json!(super::click_log::recording());
    v
}

#[cfg(feature = "debug-api")]
pub(crate) fn ui_map_screen(stem: &str) -> Result<Value, String> {
    if stem.is_empty()
        || !stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err("invalid stem".into());
    }
    let file = dir().join("screens").join(format!("{stem}.json"));
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("could not read {}: {e}", file.display()))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[cfg(feature = "debug-api")]
pub(crate) fn ui_map_capture() -> Result<Value, String> {
    super::controller::keep_monitor_alive();
    let snap = crate::telemetry::controller_snapshot()?;
    let key = super::controller::map_probe()
        .map(|(k, _, _)| k)
        .ok_or("the Controller has not read the screen yet, try again in 1 second")?;
    Ok(with_map(|m| {
        let s = ingest(m, &key, &snap);
        m.last_key = Some(key.clone());
        s
    }))
}

#[cfg(feature = "debug-api")]
pub(crate) fn ui_map_clear() -> Value {
    with_map(|m| {
        m.screens.clear();
        m.edges.clear();
        m.last_key = None;
        m.pending = None;
    });
    let d = dir();
    let _ = std::fs::remove_dir_all(d.join("screens"));
    let _ = std::fs::remove_file(d.join("index.json"));
    debug_log("[ui-map] cleared");
    json!({ "ok": true })
}

#[cfg(test)]
mod tests;
