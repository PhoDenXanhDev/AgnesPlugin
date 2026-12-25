#[cfg(feature = "debug-api")]
pub(crate) mod cameras;
#[cfg(windows)]
pub(crate) mod custom_model;
#[cfg(any(target_os = "android", test))]
pub(crate) mod frame_rate;
mod game;
mod hachimi;
mod knobs;
pub(crate) mod free_camera;
mod hollow;
pub(crate) mod knob_ui;
mod low_render;
#[cfg(windows)]
pub(crate) mod skeleton;
mod textures;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub(crate) use hachimi::HachimiGraphics;
pub(crate) use knobs::{Control, Group, Knob, Value, KNOBS};

use crate::telemetry::{debug_log, now_millis};

const SECTION: &str = "graphics";

const TICK: Duration = Duration::from_millis(500);

const DEBOUNCE: Duration = Duration::from_millis(150);

const WATCH_WINDOW_MS: u64 = 1500;

const UNFOCUS_DELAY: Duration = Duration::from_secs(3);

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static WATCHED_MS: AtomicU64 = AtomicU64::new(0);

static IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq)]
enum ReadState {
    Unknown,
    Missing,
    NoInstance,
    Ok,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Status {
    Unknown,

    Missing,

    NoInstance,

    Game,
    Applied,

    Pending,

    Failed,

    Locked,
}

#[derive(Clone)]
pub(crate) struct Row {
    pub(crate) knob: &'static Knob,

    pub(crate) current: Option<Value>,
    pub(crate) wanted: Option<Value>,
    pub(crate) status: Status,
    pub(crate) lock: Option<String>,
}

pub(crate) struct View {
    pub(crate) rows: Vec<Row>,

    pub(crate) low_when_unfocused: bool,

    pub(crate) low_active: bool,
    pub(crate) hachimi: HachimiGraphics,
    pub(crate) save_error: Option<String>,

    pub(crate) low_render: bool,
    pub(crate) keep_portraits: bool,

    pub(crate) hollow_models: bool,

    pub(crate) hollowed: usize,
    pub(crate) hollow_paused: bool,

    pub(crate) skip_textures: bool,

    pub(crate) textures_effective: bool,

    pub(crate) textures_skipped: u64,

    pub(crate) hidden_cameras: usize,

    pub(crate) fps: Option<f32>,
}

struct Shared {
    overrides: HashMap<&'static str, Value>,

    originals: HashMap<&'static str, Value>,

    current: Vec<Option<Value>>,
    read: Vec<ReadState>,

    failed_for: Vec<Option<Value>>,
    hachimi: HachimiGraphics,
    low_when_unfocused: bool,
    low_active: bool,
    dirty: bool,
    save_error: Option<String>,
    low_render: bool,
    keep_portraits: bool,
    hollow_models: bool,
    hollowed: usize,
    skip_textures: bool,
    textures_effective: bool,
    textures_skipped: u64,
    hidden_cameras: usize,
    fps: Option<f32>,
}

impl Shared {
    fn new() -> Self {
        Self {
            overrides: HashMap::new(),
            originals: HashMap::new(),
            current: vec![None; KNOBS.len()],
            read: vec![ReadState::Unknown; KNOBS.len()],
            failed_for: vec![None; KNOBS.len()],
            hachimi: HachimiGraphics::missing(),
            low_when_unfocused: false,
            low_active: false,
            dirty: false,
            save_error: None,
            low_render: false,
            keep_portraits: true,
            hollow_models: false,
            hollowed: 0,
            skip_textures: false,
            textures_effective: false,
            textures_skipped: 0,
            hidden_cameras: 0,
            fps: None,
        }
    }

    fn wanted(&self, knob: &Knob) -> Option<Value> {
        if self.hachimi.lock_reason(knob.id).is_some() {
            None
        } else if self.low_active && knob.lowered_when_unfocused() {
            Some(knob.lowest())
        } else {
            self.overrides.get(knob.id).copied()
        }
    }
}

#[derive(Debug, PartialEq)]
struct FileData {
    overrides: HashMap<&'static str, Value>,
    low_when_unfocused: bool,
    low_render: bool,
    keep_portraits: bool,
    hollow_models: bool,
    skip_textures: bool,
    #[cfg(any(target_os = "android", test))]
    target_fps: i32,
}

impl Default for FileData {
    fn default() -> Self {
        Self {
            overrides: HashMap::new(),
            low_when_unfocused: false,
            low_render: false,
            keep_portraits: true,
            hollow_models: false,
            skip_textures: false,
            #[cfg(any(target_os = "android", test))]
            target_fps: frame_rate::GAME,
        }
    }
}

fn with_shared<T>(f: impl FnOnce(&mut Shared) -> T) -> T {
    let mut guard = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Shared::new))
}

fn wake() {
    let (lock, cv) = &WAKE;
    *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
    cv.notify_one();
}

pub(crate) fn start() {
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("agnes-graphics".into())
        .spawn(run);
    if let Err(e) = spawned {
        debug_log(&format!("[graphics] could not start the apply thread: {e}"));
    }
}

pub(crate) fn watch() {
    let now = now_millis();
    let before = WATCHED_MS.swap(now, Ordering::Relaxed);
    if now.saturating_sub(before) > WATCH_WINDOW_MS {
        wake();
    }
}

pub(crate) fn view() -> View {
    with_shared(|s| View {
        rows: KNOBS
            .iter()
            .enumerate()
            .map(|(i, knob)| {
                let lock = s.hachimi.lock_reason(knob.id);
                let wanted = s.overrides.get(knob.id).copied();
                Row {
                    knob,
                    current: s.current[i],
                    wanted,
                    status: row_status(
                        lock.is_some(),
                        s.read[i],
                        s.current[i],
                        wanted,
                        s.failed_for[i],
                    ),
                    lock,
                }
            })
            .collect(),
        hachimi: s.hachimi.clone(),
        save_error: s.save_error.clone(),
        low_when_unfocused: s.low_when_unfocused,
        low_active: s.low_active,
        low_render: s.low_render,
        keep_portraits: s.keep_portraits,
        hollow_models: s.hollow_models,
        hollowed: s.hollowed,
        hollow_paused: s.hollow_models && free_camera::first_person_running(),
        skip_textures: s.skip_textures,
        textures_effective: s.textures_effective,
        textures_skipped: s.textures_skipped,
        hidden_cameras: s.hidden_cameras,
        fps: s.fps,
    })
}

#[cfg(feature = "debug-api")]
pub(crate) fn low_render_hook_calls() -> serde_json::Value {
    low_render::hook_calls()
}

#[cfg(feature = "debug-api")]
pub(crate) fn hollow_stats() -> serde_json::Value {
    hollow::stats()
}

#[cfg(feature = "debug-api")]
pub(crate) fn texture_stats() -> serde_json::Value {
    textures::stats()
}

pub(crate) fn set_skip_textures(on: bool) {
    let changed = with_shared(|s| {
        let changed = s.skip_textures != on;
        s.skip_textures = on;
        s.dirty |= changed;
        changed
    });
    if changed {
        wake();
    }
}

#[cfg(any(target_os = "android", test))]
pub(crate) fn set_target_fps(fps: i32) {
    if frame_rate::set(fps) {
        with_shared(|s| s.dirty = true);
        wake();
    }
}

pub(crate) fn set_hollow_models(on: bool) {
    let changed = with_shared(|s| {
        let changed = s.hollow_models != on;
        s.hollow_models = on;
        s.dirty |= changed;
        changed
    });
    if changed {
        wake();
    }
}

pub(crate) fn set_low_render(on: bool, keep_portraits: bool) {
    let changed = with_shared(|s| {
        let changed = s.low_render != on || s.keep_portraits != keep_portraits;
        s.low_render = on;
        s.keep_portraits = keep_portraits;
        s.dirty |= changed;
        changed
    });
    if changed {
        wake();
    }
}

pub(crate) fn set_low_when_unfocused(on: bool) {
    let changed = with_shared(|s| {
        let changed = s.low_when_unfocused != on;
        s.low_when_unfocused = on;
        if !on {
            s.low_active = false;
        }
        s.dirty |= changed;
        changed
    });
    if changed {
        wake();
    }
}

fn low_should_be_active(enabled: bool, unfocused_for: Option<Duration>) -> bool {
    enabled && unfocused_for.is_some_and(|d| d >= UNFOCUS_DELAY)
}

#[cfg(windows)]
fn game_has_focus() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> *mut std::ffi::c_void;

        fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, pid: *mut u32) -> u32;
    }
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid == std::process::id()
    }
}

#[cfg(not(windows))]
fn game_has_focus() -> bool {
    true
}

pub(crate) fn set_override(id: &str, value: Option<Value>) {
    let Some(knob) = knobs::by_id(id) else { return };
    if value.is_some_and(|v| !knob.accepts(v)) {
        return;
    }
    let changed = with_shared(|s| {
        let old = match value {
            Some(v) => s.overrides.insert(knob.id, v),
            None => s.overrides.remove(knob.id),
        };
        let changed = old != value;
        s.dirty |= changed;
        changed
    });
    if changed {
        wake();
    }
}

pub(crate) fn reset_all() {
    let changed = with_shared(|s| {
        let changed = !s.overrides.is_empty();
        s.overrides.clear();
        s.dirty |= changed;
        changed
    });
    if changed {
        wake();
    }
}

fn row_status(
    locked: bool,
    read: ReadState,
    current: Option<Value>,
    wanted: Option<Value>,
    failed_for: Option<Value>,
) -> Status {
    if locked {
        return Status::Locked;
    }
    match read {
        ReadState::Unknown if wanted.is_none() => Status::Unknown,
        ReadState::Missing => Status::Missing,
        ReadState::NoInstance => Status::NoInstance,
        ReadState::Unknown | ReadState::Ok => match wanted {
            None => Status::Game,
            Some(w) if current.is_some_and(|c| c.same(w)) => Status::Applied,
            Some(w) if failed_for.is_some_and(|f| f.same(w)) => Status::Failed,
            Some(_) => Status::Pending,
        },
    }
}

/// Graphics thread: loads the settings, tracks focus and the Hachimi config, and posts the main-thread
/// passes only while something needs them.
fn run() {
    let (loaded, complete) = load();
    #[cfg(target_os = "android")]
    frame_rate::set(loaded.target_fps);
    free_camera::load_settings();
    #[cfg(windows)]
    custom_model::library::start();
    if !loaded.overrides.is_empty() || loaded.low_when_unfocused {
        debug_log(&format!(
            "[graphics] {} overrides from config.json, low_when_unfocused={}",
            loaded.overrides.len(),
            loaded.low_when_unfocused
        ));
    }
    with_shared(|s| {
        s.overrides = loaded.overrides;
        s.low_when_unfocused = loaded.low_when_unfocused;
        s.low_render = loaded.low_render;
        s.keep_portraits = loaded.keep_portraits;
        s.hollow_models = loaded.hollow_models;
        s.skip_textures = loaded.skip_textures;

        s.dirty |= !complete;
    });
    let mut hachimi_stamp: Option<SystemTime> = None;
    let mut unfocused_since: Option<Instant> = None;
    let mut hachimi_checked = false;
    loop {
        let woken = {
            let (lock, cv) = &WAKE;
            let mut flag = lock.lock().unwrap_or_else(|e| e.into_inner());
            if !*flag {
                flag = cv
                    .wait_timeout(flag, TICK)
                    .map_or_else(|e| e.into_inner().0, |r| r.0);
            }
            std::mem::take(&mut *flag)
        };
        if woken {
            std::thread::sleep(DEBOUNCE);
        }
        if crate::runtime::is_shutting_down() {
            return;
        }
        #[cfg(target_os = "android")]
        frame_rate::apply_if_needed();
        refresh_hachimi(&mut hachimi_stamp, &mut hachimi_checked);
        let (hachimi_free_camera, low_render_on) = with_shared(|s| (s.hachimi.free_camera_enabled, s.low_render));
        free_camera::set_blocks(hachimi_free_camera, low_render_on);
        free_camera::save_if_pending();
        #[cfg(windows)]
        custom_model::library::save_if_pending();
        save_if_dirty();

        let enabled = with_shared(|s| s.low_when_unfocused);
        if enabled && !game_has_focus() {
            unfocused_since.get_or_insert_with(Instant::now);
        } else {
            unfocused_since = None;
        }
        let active = low_should_be_active(enabled, unfocused_since.map(|t| t.elapsed()));
        let flipped = with_shared(|s| std::mem::replace(&mut s.low_active, active) != active);
        if flipped {
            debug_log(if active {
                "[graphics] game lost focus: lowest graphics"
            } else {
                "[graphics] game focused again: graphics restored"
            });
        }

        let watched =
            now_millis().saturating_sub(WATCHED_MS.load(Ordering::Relaxed)) <= WATCH_WINDOW_MS;
        let busy = with_shared(|s| {
            !s.overrides.is_empty()
                || !s.originals.is_empty()
                || s.low_active
                || s.low_render
                || s.hollow_models
                || s.skip_textures
                || low_render::active()
                || hollow::active()
                || textures::active()
                || free_camera::watching()
        });
        #[cfg(windows)]
        let busy = busy || custom_model::active();
        if (watched || busy) && !IN_FLIGHT.swap(true, Ordering::AcqRel) {
            let posted = crate::runtime::post_to_main(|| {
                let _ = std::panic::catch_unwind(|| unsafe { apply_on_main() });
                IN_FLIGHT.store(false, Ordering::Release);
            });
            if !posted {
                IN_FLIGHT.store(false, Ordering::Release);
            }
        }
    }
}

fn refresh_hachimi(stamp: &mut Option<SystemTime>, checked: &mut bool) {
    let Some(path) = hachimi::config_path() else {
        return;
    };
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if *checked && modified == *stamp {
        return;
    }
    *checked = true;
    *stamp = modified;
    let parsed = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| HachimiGraphics::parse(&text))
        .unwrap_or_else(HachimiGraphics::missing);
    with_shared(|s| s.hachimi = parsed);
}

fn hollow_wanted(hollow_models: bool, first_person: bool) -> bool {
    hollow_models && !first_person
}

/// One main-thread pass over all graphics features. The free camera goes before Hollow, which has to
/// know whether first person is running.
unsafe fn apply_on_main() {
    let (low_render, keep_portraits, hollow_models, skip_textures) =
        with_shared(|s| (s.low_render, s.keep_portraits, s.hollow_models, s.skip_textures));
    let (hidden, fps) = low_render::tick_on_main(low_render, keep_portraits);
    free_camera::sync_on_main();
    let hollowed = hollow::tick_on_main(hollow_wanted(hollow_models, free_camera::first_person_running()));
    let (textures_effective, textures_skipped) = textures::tick_on_main(skip_textures);
    #[cfg(windows)]
    custom_model::tick_on_main();
    with_shared(|s| {
        s.hollowed = hollowed;
        s.textures_effective = textures_effective;
        s.textures_skipped = textures_skipped;
        s.hidden_cameras = hidden as usize;
        s.fps = fps;
    });
    let Some(mut session) = game::Session::begin() else {
        return;
    };
    let (wanted, mut originals) = with_shared(|s| {
        let wanted: Vec<Option<Value>> = KNOBS.iter().map(|k| s.wanted(k)).collect();
        (wanted, s.originals.clone())
    });
    let mut current = vec![None; KNOBS.len()];
    let mut read = vec![ReadState::Unknown; KNOBS.len()];
    let mut failed_for = vec![None; KNOBS.len()];

    for (i, knob) in KNOBS.iter().enumerate() {
        let now = match session.read(i) {
            game::Read::Missing => {
                read[i] = ReadState::Missing;
                continue;
            }
            game::Read::NoInstance => {
                read[i] = ReadState::NoInstance;
                continue;
            }
            game::Read::Value(v) => v,
        };
        read[i] = ReadState::Ok;
        current[i] = Some(now);
        match knobs::plan(now, wanted[i], originals.get(knob.id).copied()) {
            knobs::Step::Nothing => {}
            knobs::Step::Write { value, capture } => {
                if capture {
                    originals.insert(knob.id, now);
                }
                let after = session.write(i, value);
                current[i] = after.or(Some(now));
                if !after.is_some_and(|a| a.same(value)) {
                    failed_for[i] = Some(value);
                }
            }
            knobs::Step::Restore(original) => {
                current[i] = session.write(i, original).or(Some(now));
                originals.remove(knob.id);
            }
        }

        if wanted[i].is_none()
            && originals
                .get(knob.id)
                .is_some_and(|o| current[i].is_some_and(|c| c.same(*o)))
        {
            originals.remove(knob.id);
        }
    }
    session.finish();

    let newly_failed: Vec<&str> = with_shared(|s| {
        let newly: Vec<&str> = KNOBS
            .iter()
            .enumerate()
            .filter(|(i, _)| failed_for[*i].is_some() && s.failed_for[*i] != failed_for[*i])
            .map(|(_, k)| k.id)
            .collect();
        s.current = current;
        s.read = read;
        s.failed_for = failed_for;
        s.originals = originals;
        newly
    });
    if !newly_failed.is_empty() {
        debug_log(&format!(
            "[graphics] the game did not keep the value: {}",
            newly_failed.join(", ")
        ));
    }
}

fn load() -> (FileData, bool) {
    let section = crate::config::get().config.graphics.clone();
    match parse_section(&section) {
        Some(data) => {
            let complete = file_json(&data).as_object().is_some_and(|want| {
                section.as_object().is_some_and(|have| want.keys().all(|k| have.contains_key(k)))
            });
            (data, complete)
        }
        None => {
            if section.as_object().is_some_and(|o| !o.is_empty()) {
                debug_log("[graphics] invalid graphics section in config.json: using defaults");
            }
            (FileData::default(), false)
        }
    }
}

fn parse_section(json: &serde_json::Value) -> Option<FileData> {
    let overrides = json.get("overrides")?.as_object()?;
    Some(FileData {
        overrides: KNOBS
            .iter()
            .filter(|knob| knob.exists())
            .filter_map(|knob| Some((knob.id, knob.parse(overrides.get(knob.id)?)?)))
            .collect(),
        low_when_unfocused: json
            .get("low_when_unfocused")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        low_render: json.get("low_render").and_then(serde_json::Value::as_bool).unwrap_or(false),
        keep_portraits: json.get("keep_portraits").and_then(serde_json::Value::as_bool).unwrap_or(true),
        hollow_models: json.get("hollow_models").and_then(serde_json::Value::as_bool).unwrap_or(false),
        skip_textures: json.get("skip_textures").and_then(serde_json::Value::as_bool).unwrap_or(false),
        #[cfg(any(target_os = "android", test))]
        target_fps: frame_rate::parse(json.get("target_fps")),
    })
}

#[cfg(test)]
fn parse_file(text: &str) -> Option<FileData> {
    parse_section(&serde_json::from_str(text).ok()?)
}

fn file_json(data: &FileData) -> serde_json::Value {
    let FileData { overrides, low_when_unfocused, low_render, keep_portraits, hollow_models, skip_textures, .. } = data;
    let map: serde_json::Map<String, serde_json::Value> = KNOBS
        .iter()
        .filter_map(|k| overrides.get(k.id).map(|v| (k.id.to_owned(), v.to_json())))
        .collect();
    #[cfg_attr(not(any(target_os = "android", test)), allow(unused_mut))]
    let mut json = serde_json::json!({
        "overrides": map,
        "low_when_unfocused": low_when_unfocused,
        "low_render": low_render,
        "keep_portraits": keep_portraits,
        "hollow_models": hollow_models,
        "skip_textures": skip_textures,
    });
    #[cfg(any(target_os = "android", test))]
    {
        json["target_fps"] = data.target_fps.into();
    }
    json
}

fn save_if_dirty() {
    let Some(json) = with_shared(|s| std::mem::take(&mut s.dirty).then(|| {
        file_json(&FileData {
            overrides: s.overrides.clone(),
            low_when_unfocused: s.low_when_unfocused,
            low_render: s.low_render,
            keep_portraits: s.keep_portraits,
            hollow_models: s.hollow_models,
            skip_textures: s.skip_textures,
            #[cfg(any(target_os = "android", test))]
            target_fps: frame_rate::wanted(),
        })
    }))
    else {
        return;
    };
    let result = crate::config::update_section(SECTION, json);
    if let Err(e) = &result {
        debug_log(&format!("[graphics] saving config.json failed: {e}"));
    }
    with_shared(|s| s.save_error = result.err());
}

#[cfg(test)]
mod tests;
