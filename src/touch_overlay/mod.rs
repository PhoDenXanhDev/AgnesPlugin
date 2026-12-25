#![cfg_attr(not(target_os = "android"), allow(dead_code))]

mod bubble;
pub(crate) mod gesture;
mod panel;
pub(crate) mod scale;
mod toast;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use bubble::{Bubble, Release};
use gesture::{Finger, TwoFingerHold};

static VISIBLE: AtomicBool = AtomicBool::new(false);
static BUBBLE_ON: AtomicBool = AtomicBool::new(true);
static HOLDING: AtomicBool = AtomicBool::new(false);
static CHANGES: AtomicU64 = AtomicU64::new(0);
static SETTLED: AtomicU64 = AtomicU64::new(NOT_SETTLED);
const NOT_SETTLED: u64 = u64::MAX;
static TYPING: AtomicBool = AtomicBool::new(false);
static KEYBOARD: AtomicU8 = AtomicU8::new(KEYBOARD_AS_IS);
static DROP_FOCUS: AtomicBool = AtomicBool::new(false);

const KEYBOARD_AS_IS: u8 = 0;
const KEYBOARD_SHOW: u8 = 1;
const KEYBOARD_HIDE: u8 = 2;

static CONTEXT: Mutex<Option<egui::Context>> = Mutex::new(None);
static EVENTS: Mutex<Vec<egui::Event>> = Mutex::new(Vec::new());
static BUBBLE: Mutex<Bubble> = Mutex::new(Bubble::new());
static GESTURE: Mutex<TwoFingerHold> = Mutex::new(TwoFingerHold::new());
static TOASTS: Mutex<toast::Toasts> = Mutex::new(toast::Toasts::new());
static STARTED: OnceLock<Instant> = OnceLock::new();

static SURFACE: AtomicU64 = AtomicU64::new(0);
static VIEW: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn pack(size: (u32, u32)) -> u64 {
    (u64::from(size.0) << 32) | u64::from(size.1)
}

fn unpack(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

pub(crate) fn surface_size() -> (u32, u32) {
    unpack(SURFACE.load(Ordering::Relaxed))
}

fn view_size() -> (u32, u32) {
    unpack(VIEW.load(Ordering::Relaxed))
}

pub(crate) fn notify(text: &str) {
    crate::telemetry::debug_log(&format!("[toast] {text}"));
    lock(&TOASTS).push(text, Instant::now());
    changed();
}

fn changed() {
    CHANGES.fetch_add(1, Ordering::AcqRel);
}

#[cfg(target_os = "android")]
pub(crate) fn load_settings() {
    let overlay = crate::config::get().config.overlay.clone();
    let mut bubble = lock(&BUBBLE);
    bubble.load(&overlay["bubble"]);
    BUBBLE_ON.store(bubble.enabled, Ordering::Release);
    drop(bubble);
    changed();
}

fn save_bubble() {
    #[cfg(target_os = "android")]
    {
        let _ = std::thread::Builder::new().name("agnes-bubble".into()).spawn(|| {
            static SAVING: Mutex<()> = Mutex::new(());
            let _turn = lock(&SAVING);
            let bubble = lock(&BUBBLE).to_json();
            if let Err(e) = crate::config::update_section("overlay", serde_json::json!({ "bubble": bubble })) {
                crate::telemetry::debug_log(&format!("[overlay] the bubble's settings were not saved: {e}"));
            }
        });
    }
}

pub(crate) fn bubble_enabled() -> bool {
    BUBBLE_ON.load(Ordering::Acquire)
}

fn set_bubble_enabled(enabled: bool) {
    lock(&BUBBLE).enabled = enabled;
    BUBBLE_ON.store(enabled, Ordering::Release);
    *lock(&GESTURE) = TwoFingerHold::new();
    HOLDING.store(false, Ordering::Release);
    changed();
    save_bubble();
}

pub(crate) fn how_to_open() -> &'static str {
    if bubble_enabled() {
        "Tap the A bubble to open the menu. Drag the bubble to move it."
    } else {
        "Hold two fingers still on the screen for 3 seconds to open or close the menu."
    }
}

pub(crate) fn is_visible() -> bool {
    VISIBLE.load(Ordering::Acquire)
}

pub(crate) fn set_visible(visible: bool) {
    if VISIBLE.swap(visible, Ordering::AcqRel) == visible {
        return;
    }
    changed();
    if !visible {
        let mut events = lock(&EVENTS);
        events.clear();
        events.push(egui::Event::PointerGone);
        drop(events);
        if TYPING.swap(false, Ordering::AcqRel) {
            DROP_FOCUS.store(true, Ordering::Release);
            KEYBOARD.store(KEYBOARD_HIDE, Ordering::Release);
        }
    }
}

pub(crate) fn is_typing() -> bool {
    TYPING.load(Ordering::Acquire)
}

pub(crate) fn take_keyboard_request() -> Option<bool> {
    if KEYBOARD.load(Ordering::Acquire) == KEYBOARD_AS_IS {
        return None;
    }
    match KEYBOARD.swap(KEYBOARD_AS_IS, Ordering::AcqRel) {
        KEYBOARD_SHOW => Some(true),
        KEYBOARD_HIDE => Some(false),
        _ => None,
    }
}

pub(crate) fn set_view_size(view: (u32, u32)) {
    VIEW.store(pack(view), Ordering::Relaxed);
}

pub(crate) fn fingers(fingers: &[Finger], now: Instant) {
    if bubble_enabled() {
        return;
    }
    let short = match view_size() {
        (w, h) if w > 0 && h > 0 => w.min(h),
        _ => surface_size().0.min(surface_size().1),
    };
    let slop = (short as f32 * gesture::SLOP_RATIO).max(24.0);
    let mut gesture = lock(&GESTURE);
    let fired = gesture.update(fingers, slop, now);
    HOLDING.store(gesture.holding(), Ordering::Release);
    drop(gesture);
    if fired {
        set_visible(!is_visible());
    }
}

pub(crate) fn poll_hold(now: Instant) {
    if !HOLDING.load(Ordering::Acquire) {
        return;
    }
    let mut gesture = lock(&GESTURE);
    let fired = gesture.poll(now);
    HOLDING.store(gesture.holding(), Ordering::Release);
    drop(gesture);
    if fired {
        set_visible(!is_visible());
    }
}

fn screen_points() -> Option<egui::Vec2> {
    let (w, h) = surface_size();
    let ppp = scale::pixels_per_point(w, h);
    (w > 0 && h > 0).then(|| egui::vec2(w as f32 / ppp, h as f32 / ppp))
}

fn to_points(x: f32, y: f32) -> egui::Pos2 {
    let surface = surface_size();
    let ppp = scale::pixels_per_point(surface.0, surface.1);
    scale::touch_to_points(x, y, view_size(), surface, ppp)
}

pub(crate) fn hits(x: f32, y: f32) -> bool {
    if !is_visible() {
        return bubble_enabled() && screen_points().is_some_and(|screen| lock(&BUBBLE).hit(to_points(x, y), screen));
    }
    let Some(ctx) = lock(&CONTEXT).clone() else {
        return false;
    };
    let pos = to_points(x, y);
    ctx.layer_id_at(pos)
        .is_some_and(|layer| layer.order != egui::Order::Background)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}

fn bubble_pointer(phase: Phase, pos: egui::Pos2) -> bool {
    let Some(screen) = screen_points() else { return false };
    let mut bubble = lock(&BUBBLE);
    let released = match phase {
        Phase::Down if is_visible() => return false,
        Phase::Down => {
            bubble.down(pos, screen);
            None
        }
        _ if !bubble.pressed() => return false,
        Phase::Move => {
            bubble.moved(pos, screen);
            None
        }
        Phase::Up => bubble.up(pos, screen),
        Phase::Cancel => {
            bubble.cancel();
            None
        }
    };
    drop(bubble);
    changed();
    match released {
        Some(Release::Tap) => set_visible(true),
        Some(Release::Moved) => save_bubble(),
        None => {}
    }
    true
}

pub(crate) fn pointer(phase: Phase, x: f32, y: f32) {
    if bubble_pointer(phase, to_points(x, y)) {
        return;
    }
    if !is_visible() {
        return;
    }
    let pos = to_points(x, y);
    let mut events = lock(&EVENTS);
    match phase {
        Phase::Down => {
            events.push(egui::Event::PointerMoved(pos));
            events.push(button(pos, true));
        }
        Phase::Move => events.push(egui::Event::PointerMoved(pos)),
        Phase::Up => {
            events.push(button(pos, false));
            events.push(egui::Event::PointerGone);
        }
        Phase::Cancel => events.push(egui::Event::PointerGone),
    }
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    }
}

pub(crate) fn key(key: egui::Key, pressed: bool) {
    lock(&EVENTS).push(egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::default(),
    });
}

pub(crate) fn text(text: &str) {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if !text.is_empty() {
        lock(&EVENTS).push(egui::Event::Text(text));
    }
}

fn follow_typing(ctx: &egui::Context) {
    let typing = is_visible() && ctx.wants_keyboard_input();
    let was = TYPING.swap(typing, Ordering::AcqRel);
    let tapped = ctx.input(|i| i.pointer.any_click());
    if typing && (!was || tapped) {
        KEYBOARD.store(KEYBOARD_SHOW, Ordering::Release);
    } else if was && !typing {
        KEYBOARD.store(KEYBOARD_HIDE, Ordering::Release);
    }
}

pub(crate) fn unchanged(width: u32, height: u32) -> bool {
    SETTLED.load(Ordering::Acquire) == CHANGES.load(Ordering::Acquire) && surface_size() == (width, height)
}

pub(crate) fn reset_context() {
    *lock(&CONTEXT) = None;
}

fn context() -> egui::Context {
    lock(&CONTEXT)
        .get_or_insert_with(|| {
            let ctx = egui::Context::default();
            panel::style(&ctx);
            ctx
        })
        .clone()
}

pub(crate) fn frame(width: u32, height: u32, now: Instant) -> (egui::Context, egui::FullOutput) {
    let changes = CHANGES.load(Ordering::Acquire);
    SURFACE.store(pack((width, height)), Ordering::Relaxed);
    let started = *STARTED.get_or_init(|| now);
    let ppp = scale::pixels_per_point(width, height);
    let ctx = context();
    if DROP_FOCUS.swap(false, Ordering::AcqRel) {
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }

    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width as f32 / ppp, height as f32 / ppp),
        )),
        time: Some(now.duration_since(started).as_secs_f64()),
        focused: true,
        events: std::mem::take(&mut *lock(&EVENTS)),
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(ppp);

    let info = panel::Info {
        surface: (width, height),
        uptime: now.duration_since(started),
    };
    let visible = is_visible();
    let toasts = lock(&TOASTS).active(now);
    let mut open = true;
    let output = ctx.run(input, |ctx| {
        if visible {
            panel::show(ctx, &info, &mut open);
        } else if bubble_enabled() {
            lock(&BUBBLE).paint(ctx, ctx.content_rect().size());
        }
        lock(&TOASTS).show(ctx, now);
    });
    let egui_done = output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .is_some_and(|v| v.repaint_delay == std::time::Duration::MAX);
    let settled = !visible && !toasts && egui_done;
    SETTLED.store(if settled { changes } else { NOT_SETTLED }, Ordering::Release);
    follow_typing(&ctx);
    if visible && !open {
        set_visible(false);
    }
    (ctx, output)
}

#[cfg(test)]
mod tests;
