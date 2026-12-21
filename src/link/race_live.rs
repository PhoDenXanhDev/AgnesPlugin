//! Live race data for AgnesControl.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{json, Value};

use super::protocol;

static LATEST: Mutex<Option<LiveRace>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct LiveRace {
    id: u64,
    event: String,
}

pub(crate) fn publish(race: Value) {
    let _ = std::thread::Builder::new()
        .name("agnes-race-live".into())
        .spawn(move || {
            if let Some(event) = race_info_event(NEXT_ID.fetch_add(1, Ordering::Relaxed), &race) {
                *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(event);
            }
        });
}

fn race_info_event(id: u64, race: &Value) -> Option<LiveRace> {
    let raw = serde_json::to_vec(race).ok()?;
    let mut gz = GzEncoder::new(Vec::with_capacity(raw.len() / 10), Compression::default());
    gz.write_all(&raw).ok()?;
    let packed = gz.finish().ok()?;
    let data = json!({ "race_id": id, "encoding": "gzip+base64", "size": raw.len(), "data": base64(&packed) });
    Some(LiveRace {
        id,
        event: protocol::event("race_info", data),
    })
}

pub(crate) fn latest() -> Option<(u64, String)> {
    LATEST
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|r| (r.id, r.event.clone()))
}

pub(crate) fn end(id: u64) -> Option<String> {
    if id == 0 {
        return None;
    }
    let mut latest = LATEST.lock().unwrap_or_else(|e| e.into_inner());
    if latest.as_ref().map(|r| r.id) == Some(id) {
        *latest = None;
    }
    Some(protocol::event("race_end", json!({ "race_id": id })))
}

pub(crate) fn clock_event(race_id: u64, time: Option<f32>) -> String {
    protocol::event("race_clock", json!({ "race_id": race_id, "time": time }))
}

pub(crate) fn in_race_screen(screen: &Value) -> bool {
    screen_parts(screen).any(|n| n == "Race" || n == "Race Main" || n.contains("Paddock"))
}

fn screen_parts(screen: &Value) -> impl Iterator<Item = &str> {
    ["scene", "view", "nested_view"]
        .into_iter()
        .filter_map(|k| {
            screen
                .get(k)
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
        })
}

pub(crate) fn screen_known(screen: &Value) -> bool {
    screen_parts(screen).next().is_some()
}

pub(crate) fn screen_names(screen: &Value) -> String {
    let names: Vec<&str> = screen_parts(screen).collect();
    if names.is_empty() {
        "(unknown)".into()
    } else {
        names.join(" / ")
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
pub(crate) fn set_latest_for_test(id: u64, race: &Value) {
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = race_info_event(id, race);
}

#[cfg(test)]
mod tests;
