//! Controller: tracks the game UI state for external tools and performs UI actions.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::dialog_tree::{alive, array_item, array_len, with_rt, world_rect_raw, Rt};
use super::dialogs::read_dialog_string;
use crate::runtime::run_on_main as on_main;
use crate::telemetry::*;

mod snapshot;
pub(crate) use snapshot::*;

mod fields;
pub(crate) use fields::*;

mod home_camera;
pub(crate) use home_camera::*;

const POLL_MS: u64 = 500;

const IDLE_AFTER_MS: u64 = 60_000;
const MAX_EVENTS: usize = 100;
const GAME_LOCK_SETTLE_MS: u64 = 3000;

const CANVAS_GETTERS: [&str; 10] = [
    "get_GameCanvas",
    "get_MainCanvas",
    "get_MainOverlayCanvas",
    "get_HeaderFooterCanvas",
    "get_DialogCanvas",
    "get_DialogOverlayCanvas",
    "get_SystemCanvas",
    "get_NoticeCanvas",
    "get_SystemDialogCanvas",
    "get_LoadingCanvas",
];

static LAST_TOAST: Mutex<Option<(String, u64, f32)>> = Mutex::new(None);
static LONE_GAME_LOCK_SINCE: AtomicU64 = AtomicU64::new(0);
static CLASSES: Mutex<Option<Classes>> = Mutex::new(None);
static MONITOR: Mutex<Option<Monitor>> = Mutex::new(None);
static LAST_INTEREST: AtomicU64 = AtomicU64::new(0);
static MONITOR_STARTED: AtomicBool = AtomicBool::new(false);

type ObjFn0 = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type BoolFn0 = unsafe extern "C" fn(*mut c_void) -> u8;
type FloatFn0 = unsafe extern "C" fn(*mut c_void) -> f32;
type FnSingleton = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type IntFn0 = unsafe extern "C" fn(*mut c_void) -> i32;

#[derive(Clone, Debug, Default, PartialEq)]
struct Loading {
    now_loading: bool,
    connecting: bool,
    change_view: bool,
    change_scene: bool,
    change_hub_view: bool,
    lock_all_canvas: bool,
    lock_game_canvas: bool,

    game_lock_settled: bool,
}

impl Loading {
    fn lone_game_lock(&self) -> bool {
        self.lock_game_canvas
            && !(self.now_loading
                || self.connecting
                || self.change_view
                || self.change_scene
                || self.change_hub_view
                || self.lock_all_canvas)
    }

    fn settle_game_lock(&mut self, now: u64) {
        if !self.lone_game_lock() {
            LONE_GAME_LOCK_SINCE.store(0, Ordering::Relaxed);
            self.game_lock_settled = false;
            return;
        }
        let since = match LONE_GAME_LOCK_SINCE.compare_exchange(
            0,
            now,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => now,
            Err(t) => t,
        };
        self.game_lock_settled = now.saturating_sub(since) >= GAME_LOCK_SETTLE_MS;
    }

    fn game_locked(&self) -> bool {
        self.lock_game_canvas && self.game_lock_settled
    }

    fn active(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.now_loading {
            v.push("now_loading");
        }
        if self.connecting {
            v.push("connecting");
        }
        if self.change_view {
            v.push("change_view");
        }
        if self.change_scene {
            v.push("change_scene");
        }
        if self.change_hub_view {
            v.push("change_hub_view");
        }
        if self.lock_all_canvas {
            v.push("lock_all_canvas");
        }
        if self.lock_game_canvas && !self.game_lock_settled {
            v.push("lock_game_canvas");
        }
        v
    }
}

#[derive(Clone, Debug, Default)]
struct RawState {
    lines: Vec<String>,
    loading: Loading,
}

struct Classes {
    scene_manager: usize,
    ui_manager: usize,
    now_loading: usize,
    connecting: usize,
}

#[derive(Default)]
struct Monitor {
    seq: u64,
    raw: Option<RawState>,
    dialog_ids: Vec<(u64, String)>,
    toast_ms: u64,
    blocked: bool,
    updated_ms: u64,
    error: Option<String>,
    events: VecDeque<Value>,
}

impl Monitor {
    fn push(&mut self, kind: &str, detail: Value) {
        self.seq += 1;
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(
            json!({ "seq": self.seq, "ms": now_millis(), "kind": kind, "detail": detail }),
        );
    }
}

pub(crate) fn note_toast(text: &str, display_time: f32) {
    *LAST_TOAST.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((text.to_owned(), now_millis(), display_time));
}

fn parse_line(lines: &[String], prefix: &str) -> Option<(String, i64)> {
    let line = lines.iter().find(|l| l.starts_with(prefix))?;
    let rest = line[prefix.len()..].trim();
    let open = rest.rfind('(')?;
    let id = rest[open + 1..].trim_end_matches(')').trim().parse().ok()?;
    Some((rest[..open].trim().to_owned(), id))
}

unsafe fn static_instance(rt: &mut Rt, class: *mut c_void) -> *mut c_void {
    rt.call0(class, std::ptr::null_mut(), "get_Instance")
        .unwrap_or(std::ptr::null_mut())
}

pub(crate) fn steam_id() -> Result<u64, String> {
    static CACHED: AtomicU64 = AtomicU64::new(0);
    let cached = CACHED.load(Ordering::Relaxed);
    if cached != 0 {
        return Ok(cached);
    }
    let id = on_main(
        || unsafe {
            let api = API.ok_or("API not ready")?;
            let class = resolve_class(&api, "umamusume", "Gallop", "SteamHelper")
                .ok_or("Gallop.SteamHelper not found")?;
            with_rt(|rt| {
                let boxed = rt.call0(class, std::ptr::null_mut(), "get_SteamID")?;
                if boxed.is_null() {
                    return Ok(0u64);
                }

                Ok(std::ptr::read_unaligned(
                    (boxed as *const u8).add(0x10) as *const u64
                ))
            })
        },
        3000,
    )??;
    if id != 0 {
        CACHED.store(id, Ordering::Relaxed);
    }
    Ok(id)
}

unsafe fn call_bool(rt: &mut Rt, obj: *mut c_void, name: &'static str) -> bool {
    if !alive(obj) {
        return false;
    }
    rt.call0_bool(std::ptr::null_mut(), obj, name)
        .unwrap_or(false)
}

unsafe fn classes(api: &Api) -> Result<(usize, usize, usize, usize), String> {
    let mut guard = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let get = |name: &str| -> Result<usize, String> {
            resolve_class(api, "umamusume", "Gallop", name)
                .map(|c| c as usize)
                .ok_or_else(|| format!("Gallop.{name} not found"))
        };
        *guard = Some(Classes {
            scene_manager: get("SceneManager")?,
            ui_manager: get("UIManager")?,
            now_loading: get("NowLoading")?,
            connecting: get("Connecting")?,
        });
    }
    let c = guard.as_ref().unwrap();
    Ok((c.scene_manager, c.ui_manager, c.now_loading, c.connecting))
}

pub(super) unsafe fn singleton(api: &Api, class: usize) -> *mut c_void {
    let f = crate::telemetry::il2cpp_lookup(api, "il2cpp_get_singleton_like_instance");
    if f.is_null() {
        return std::ptr::null_mut();
    }
    std::mem::transmute::<*mut c_void, FnSingleton>(f)(class as *mut c_void)
}

unsafe fn read_state_main() -> Result<RawState, String> {
    let api = API.ok_or("API not ready")?;
    let (scene_cls, ui_cls, loading_cls, connecting_cls) = classes(&api)?;
    let scene = singleton(&api, scene_cls);
    let ui = singleton(&api, ui_cls);
    let mut loading = with_rt(|rt| {
        let now_loading = static_instance(rt, loading_cls as *mut c_void);
        let connecting = static_instance(rt, connecting_cls as *mut c_void);
        Ok(Loading {
            now_loading: alive(now_loading) && call_bool(rt, now_loading, "IsShown"),
            connecting: alive(connecting) && call_bool(rt, connecting, "get_IsShown"),
            change_view: call_bool(rt, scene, "get_IsRunChangeView"),
            change_scene: call_bool(rt, scene, "get_IsRunChangeScene"),
            change_hub_view: call_bool(rt, scene, "get_IsRunChangeInHubView"),
            lock_all_canvas: call_bool(rt, ui, "IsLockAllCanvas"),
            lock_game_canvas: call_bool(rt, ui, "IsLockGameCanvas"),
            game_lock_settled: false,
        })
    })?;
    loading.settle_game_lock(now_millis());

    let lines = if loading.change_scene || loading.change_view || scene.is_null() {
        with_monitor(|m| m.raw.as_ref().map(|r| r.lines.clone())).unwrap_or_default()
    } else {
        crate::screen::current_screen_lines()
    };
    Ok(RawState { lines, loading })
}

fn with_monitor<R>(f: impl FnOnce(&mut Monitor) -> R) -> R {
    let mut guard = MONITOR.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Monitor::default))
}

fn screen_label(lines: &[String]) -> String {
    let mut parts = Vec::new();
    for prefix in ["Scene: ", "View: ", "Nested view: "] {
        if let Some((name, _)) = parse_line(lines, prefix) {
            parts.push(name);
        }
    }
    parts.join(" / ")
}

fn career_step(lines: &[String]) -> Option<String> {
    parse_line(lines, "Career setup step: ").map(|(name, id)| format!("{name} ({id})"))
}

#[cfg(feature = "debug-api")]
fn screen_text(lines: &[String]) -> String {
    let label = screen_label(lines);
    match career_step(lines) {
        Some(step) => format!("{label} · step {step}"),
        None => label,
    }
}

#[cfg(feature = "debug-api")]
fn monitor_key(m: &Monitor) -> String {
    let screen = m
        .raw
        .as_ref()
        .map(|r| screen_text(&r.lines))
        .unwrap_or_default();
    let popups: Vec<&str> = m
        .dialog_ids
        .iter()
        .map(|(_, t)| {
            if t.is_empty() {
                "(untitled)"
            } else {
                t.as_str()
            }
        })
        .collect();
    if popups.is_empty() {
        screen
    } else {
        format!("{screen} ‖ popup: {}", popups.join(" + "))
    }
}

#[cfg(feature = "debug-api")]
pub(super) fn monitor_mark() -> Option<(u64, String)> {
    let guard = MONITOR.try_lock().ok()?;
    let m = guard.as_ref()?;
    m.raw.as_ref()?;
    Some((m.seq, monitor_key(m)))
}

#[cfg(feature = "debug-api")]
pub(super) fn map_probe() -> Option<(String, bool, u64)> {
    with_monitor(|m| {
        let raw = m.raw.as_ref()?;
        let busy = !raw.loading.active().is_empty();
        let last = m.events.back().and_then(|e| e["ms"].as_u64()).unwrap_or(0);
        Some((monitor_key(m), busy, last))
    })
}

#[cfg(feature = "debug-api")]
pub(super) fn monitor_events_after(
    after: Option<u64>,
    since_ms: u64,
) -> (Vec<Value>, bool, String) {
    with_monitor(|m| {
        let events = m
            .events
            .iter()
            .filter(|e| match after {
                Some(seq) => e["seq"].as_u64().unwrap_or(0) > seq,
                None => e["ms"].as_u64().unwrap_or(0) >= since_ms,
            })
            .cloned()
            .collect();
        let busy = m
            .raw
            .as_ref()
            .map(|r| !r.loading.active().is_empty())
            .unwrap_or(false);
        (events, busy, monitor_key(m))
    })
}

#[cfg(feature = "debug-api")]
pub(super) fn keep_monitor_alive() {
    ensure_monitor();
}

pub(super) unsafe fn canvas_roots_for_click(rt: &mut Rt) -> Vec<(String, *mut c_void)> {
    let Some(api) = API else { return Vec::new() };
    let Ok((_, ui_cls, _, _)) = classes(&api) else {
        return Vec::new();
    };
    let steam_cls =
        resolve_class(&api, "umamusume", "Gallop", "SteamUIManager").map(|c| c as usize);
    canvas_roots(rt, &api, ui_cls, steam_cls)
}

#[cfg(feature = "debug-api")]
pub(super) unsafe fn screen_and_loading_main() -> Result<(Vec<String>, Vec<String>), String> {
    let state = read_state_main()?;
    let busy = state.loading.active().iter().map(|s| s.to_string()).collect();
    Ok((state.lines, busy))
}

/// Diffs the new UI state against the previous one and records events.
fn apply(raw: RawState) {
    let dialogs = game_dialogs();
    let toast = LAST_TOAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    with_monitor(|m| {
        let prev = m.raw.take();
        let label = screen_label(&raw.lines);
        match &prev {
            Some(p) if screen_label(&p.lines) != label => {
                m.push(
                    "screen",
                    json!({ "from": screen_label(&p.lines), "to": label }),
                );
            }
            None => m.push("screen", json!({ "from": null, "to": label })),
            _ => {}
        }

        if let Some(p) = &prev {
            let (from, to) = (career_step(&p.lines), career_step(&raw.lines));
            if from != to {
                m.push("step", json!({ "from": from, "to": to }));
            }
        }
        let was_busy = prev
            .as_ref()
            .map(|p| !p.loading.active().is_empty())
            .unwrap_or(false);
        let now = raw.loading.active();
        if !now.is_empty() && !was_busy {
            m.push("loading_start", json!({ "flags": now }));
        } else if now.is_empty() && was_busy {
            m.push("loading_end", json!({}));
        }
        let ids: Vec<(u64, String)> = dialogs.iter().map(|d| (d.id, d.title.clone())).collect();
        for (id, title) in &ids {
            if !m.dialog_ids.iter().any(|(old, _)| old == id) {
                m.push("dialog_open", json!({ "id": id, "title": title }));
            }
        }
        for (id, title) in m.dialog_ids.clone() {
            if !ids.iter().any(|(new, _)| *new == id) {
                m.push("dialog_close", json!({ "id": id, "title": title }));
            }
        }
        m.dialog_ids = ids;
        if let Some((text, ms, _)) = &toast {
            if *ms != m.toast_ms {
                m.toast_ms = *ms;
                m.push("toast", json!({ "text": text }));
            }
        }
        let blocked = !now.is_empty() || !dialogs.is_empty();
        if blocked != m.blocked {
            m.blocked = blocked;
            m.push(if blocked { "blocked" } else { "unblocked" }, json!({}));
        }
        m.raw = Some(raw);
        m.updated_ms = now_millis();
        m.error = None;
    });
}

pub(crate) fn note_click(target: &'static str) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = now_millis();
    if now.saturating_sub(LAST_INTEREST.load(Ordering::Relaxed)) > IDLE_AFTER_MS {
        return;
    }
    if now.saturating_sub(LAST.swap(now, Ordering::Relaxed)) < 150 {
        return;
    }

    if let Ok(mut guard) = MONITOR.try_lock() {
        guard
            .get_or_insert_with(Monitor::default)
            .push("click", json!({ "target": target }));
    }
}

fn ensure_monitor() {
    LAST_INTEREST.store(now_millis(), Ordering::Relaxed);
    if MONITOR_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| loop {
        if crate::runtime::is_shutting_down() {
            return;
        }
        let idle = now_millis().saturating_sub(LAST_INTEREST.load(Ordering::Relaxed))
            > IDLE_AFTER_MS
            && !recording_clicks();
        if idle {
            #[cfg(feature = "debug-api")]
            super::click_log::settle(true);
            std::thread::sleep(std::time::Duration::from_millis(1000));
            continue;
        }
        match on_main(|| unsafe { read_state_main() }, 2000) {
            Ok(Ok(raw)) => apply(raw),
            Ok(Err(e)) | Err(e) => with_monitor(|m| m.error = Some(e)),
        }
        #[cfg(feature = "debug-api")]
        {
            super::click_log::settle(false);
            super::ui_map::tick();
        }
        std::thread::sleep(std::time::Duration::from_millis(POLL_MS));
    });
}

fn game_dialogs() -> Vec<super::dialogs::ActiveDialog> {
    super::dialogs::dialogs_active()
        .into_iter()
        .filter(|d| d.source != "PushSteamDialogSequence")
        .collect()
}

pub(crate) fn controller_state(since: u64) -> Value {
    ensure_monitor();
    let dialogs = game_dialogs();
    let toast = LAST_TOAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    with_monitor(|m| {
        let raw = m.raw.clone().unwrap_or_default();
        let flags = raw.loading.active();
        let mut reasons: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
        if raw.loading.game_locked() {
            reasons.push("game_locked".into());
        }
        if !dialogs.is_empty() {
            reasons.push(format!("dialog x{}", dialogs.len()));
        }
        let part = |prefix: &str| {
            parse_line(&raw.lines, prefix).map(|(name, id)| json!({ "name": name, "id": id }))
        };
        let events: Vec<&Value> = m
            .events
            .iter()
            .filter(|e| e["seq"].as_u64().unwrap_or(0) > since)
            .collect();
        json!({
            "seq": m.seq,
            "updated_ms": m.updated_ms,
            "ready": m.raw.is_some(),
            "error": m.error,
            "screen": {
                "lines": raw.lines,
                "scene": part("Scene: "),
                "view": part("View: "),
                "nested_view": part("Nested view: "),
                "home_tab": part("Home tab: "),
                "career_step": part("Career setup step: "),
            },
            "loading": {
                "now_loading": raw.loading.now_loading,
                "connecting": raw.loading.connecting,
                "change_view": raw.loading.change_view,
                "change_scene": raw.loading.change_scene,
                "change_hub_view": raw.loading.change_hub_view,
                "lock_all_canvas": raw.loading.lock_all_canvas,
                "lock_game_canvas": raw.loading.lock_game_canvas,
            },
            "busy": !flags.is_empty(),

            "game_locked": raw.loading.game_locked(),
            "blocked": !reasons.is_empty(),
            "reasons": reasons,
            "dialogs": dialogs,
            "last_toast": toast.map(|(text, ms, d)| json!({
                "text": text,
                "ms": ms,
                "age_ms": now_millis().saturating_sub(ms),
                "display_time_sec": if d.is_finite() { json!(d) } else { Value::Null },
            })),
            "events": events,
        })
    })
}

pub(crate) fn controller_action(
    canvas: String,
    ip: Vec<usize>,
    names: Vec<String>,
    kind: super::dialog_tree::ActionKind,
) -> Result<String, String> {
    ensure_monitor();
    let r = on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            let state = read_state_main()?;
            let busy = state.loading.active();
            if !busy.is_empty() {
                debug_log(&format!(
                    "[controller] action rejected: loading {:?} {:?}",
                    busy,
                    names.last()
                ));
                return Err(format!(
                    "loading ({}), every button is locked",
                    busy.join(", ")
                ));
            }

            if state.loading.game_locked() && canvas == "GameCanvas" {
                debug_log(&format!(
                    "[controller] action rejected: GameCanvas locked {:?}",
                    names.last()
                ));
                return Err(
                    "the game locked GameCanvas (waiting for a tap on the overlay, e.g. WIN / TAP)".into(),
                );
            }
            let (_, ui_cls, _, _) = classes(&api)?;
            let steam_cls =
                resolve_class(&api, "umamusume", "Gallop", "SteamUIManager").map(|c| c as usize);
            debug_log(&format!(
                "[controller] action start {canvas} {:?}",
                names.last()
            ));
            let r = with_rt(|rt| {
                let roots = canvas_roots(rt, &api, ui_cls, steam_cls);
                let obj = roots
                    .iter()
                    .find(|(n, _)| *n == canvas)
                    .map(|(_, o)| *o)
                    .ok_or("this canvas is gone")?;
                if !alive(obj) {
                    return Err("canvas was destroyed".into());
                }
                let root = (rt.component_transform)(obj);

                #[cfg(feature = "debug-api")]
                {
                    let full = std::iter::once(rt.name_of(root))
                        .chain(names.iter().cloned())
                        .collect::<Vec<_>>()
                        .join("/");
                    super::click_log::set_agnes_action(Some((canvas.clone(), full, ip.clone())));
                }
                let r = super::dialog_tree::act_on_node(rt, root, &ip, &names, &kind);
                #[cfg(feature = "debug-api")]
                super::click_log::set_agnes_action(None);
                r
            });
            match &r {
                Ok(done) => debug_log(&format!("[controller] action end ok: {done}")),
                Err(e) => debug_log(&format!("[controller] action end FAILED: {e}")),
            }
            r
        },
        5000,
    );
    r.and_then(|x| x)
}

fn dialog_button_field(button: &str) -> Result<&'static str, String> {
    match button {
        "left" => Ok("_leftButton"),
        "center" => Ok("_centerButton"),
        "right" => Ok("_rightButton"),
        b => Err(format!(
            "button must be \"left\", \"center\" or \"right\", not \"{b}\""
        )),
    }
}

pub(crate) fn controller_click_dialog(id: u64, button: &str) -> Result<Value, String> {
    let field = dialog_button_field(button)?;
    let (ptr, top) = super::dialogs::dialog_ptr_for(id)
        .ok_or_else(|| format!("dialog {id} is no longer open"))?;
    if ptr == 0 {
        return Err(format!("dialog {id} has no DialogCommon (cannot be pressed)"));
    }
    if !top {
        return Err(format!("dialog {id} is not the top dialog"));
    }
    ensure_monitor();
    let steps = parse_field_path(&format!("_currentDialogObj.{field}"))?;
    let t = on_main(
        move || unsafe {
            if !super::dialogs::dialog_is_open(ptr) {
                return Err(format!("dialog {id} just closed"));
            }
            let obj = ptr as *mut c_void;
            if !alive(obj) {
                return Err(format!("dialog {id} was destroyed"));
            }
            with_rt(|rt| {
                let target = follow_fields(rt, obj, &steps)?;
                component_target(rt, target, None, 1)
            })
        },
        5000,
    )
    .and_then(|x| x)?;
    ensure_visible(&t)?;
    let label = controller_action(t.canvas.clone(), t.ip.clone(), t.names.clone(), t.kind)?;
    Ok(json!({
        "status": "done",
        "label": label,
        "dialog": id,
        "button": button,
        "class": t.class,
        "canvas": t.canvas,
        "path": t.path,
    }))
}

#[cfg(feature = "debug-api")]
fn recording_clicks() -> bool {
    super::click_log::recording()
}

#[cfg(not(feature = "debug-api"))]
fn recording_clicks() -> bool {
    false
}

#[cfg(test)]
mod tests;
