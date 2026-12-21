//! Plugin overlay drawn with egui through Hachimi's present callback.

mod account_tab;
mod clipboard;
mod d3d;
mod camera_tab;
mod graphics_tab;
mod input;
mod panel;

use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic};

use crate::telemetry::{debug_log, GetApiFn};

const MENU_LABEL: &str = "Agnes Plugin";
const SNAPSHOT_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

static VISIBLE: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<State>> = Mutex::new(None);
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

type PresentCallback = unsafe extern "C" fn(swapchain: *mut c_void, userdata: *mut c_void);
type RegisterPresentFn = unsafe extern "C" fn(Option<PresentCallback>, *mut c_void) -> bool;
type MenuCallback = extern "C" fn(userdata: *mut c_void);
type RegisterMenuItemFn =
    unsafe extern "C" fn(label: *const c_char, Option<MenuCallback>, *mut c_void) -> bool;

struct State {
    swap_chain: usize,
    painter: d3d::Painter,
    ctx: egui::Context,
    started: Instant,
    snapshot: panel::Snapshot,
    snapshot_at: Instant,
}

pub(crate) fn register(get_api: GetApiFn) {
    let lookup = |name: &str| {
        let name = CString::new(name).expect("API name has no NUL bytes");
        get_api(name.as_ptr())
    };
    let present = lookup("hachimi_register_present_callback");
    let menu = lookup("gui_register_menu_item");
    if present.is_null() || menu.is_null() {
        debug_log("[overlay] Hachimi lacks the present callback / menu item API: overlay disabled");
        return;
    }
    unsafe {
        let register_present: RegisterPresentFn = std::mem::transmute(present);
        let register_menu: RegisterMenuItemFn = std::mem::transmute(menu);
        if !register_present(Some(on_present), std::ptr::null_mut()) {
            debug_log("[overlay] Hachimi refused the present callback: overlay disabled");
            return;
        }
        let label = CString::new(MENU_LABEL).expect("static label has no NUL bytes");
        if !register_menu(label.as_ptr(), Some(on_menu), std::ptr::null_mut()) {
            debug_log("[overlay] could not add the button to the Hachimi menu");
        }
    }
    debug_log("[overlay] registered (open it with the \"Agnes Plugin\" button in the Hachimi menu)");
}

pub(crate) fn is_typing() -> bool {
    is_visible() && input::keyboard_wanted()
}

pub(super) fn is_visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

fn set_visible(visible: bool) {
    VISIBLE.store(visible, Ordering::Relaxed);
    if !visible {
        input::on_hidden();
    }
}

extern "C" fn on_menu(_userdata: *mut c_void) {
    set_visible(!is_visible());
}

unsafe extern "C" fn on_present(swapchain: *mut c_void, _userdata: *mut c_void) {
    if !is_visible() || swapchain.is_null() {
        return;
    }
    let result = std::panic::catch_unwind(|| frame(swapchain));
    let error = match result {
        Ok(Ok(())) => return,
        Ok(Err(e)) => e,
        Err(_) => {
            set_visible(false);
            "panic while drawing the overlay (overlay disabled)".to_owned()
        }
    };

    let mut last = LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner());
    if *last != error {
        debug_log(&format!("[overlay] {error}"));
        *last = error;
    }
}

/// Builds one overlay frame: input, panel UI and drawing.
fn frame(raw: *mut c_void) -> Result<(), String> {
    let swap_chain = unsafe { IDXGISwapChain::from_raw_borrowed(&raw) }.ok_or("swap chain null")?;
    let desc = unsafe { swap_chain.GetDesc() }.map_err(|e| format!("GetDesc: {e}"))?;
    let hwnd = desc.OutputWindow;
    if !input::is_game_window(hwnd) || unsafe { IsIconic(hwnd) }.as_bool() {
        return Ok(());
    }
    input::install(hwnd);

    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) }.map_err(|e| format!("GetClientRect: {e}"))?;
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return Ok(());
    }

    let ppp = (unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0).clamp(1.0, 3.0);
    input::set_pixels_per_point(ppp);

    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().map(|s| s.swap_chain) != Some(raw as usize) {
        *guard = Some(State {
            swap_chain: raw as usize,
            painter: d3d::Painter::new(swap_chain)?,
            ctx: panel::new_context(),
            started: Instant::now(),
            snapshot: panel::Snapshot::current(),
            snapshot_at: Instant::now(),
        });
    }
    let state = guard.as_mut().expect("state was just set");
    if state.snapshot_at.elapsed() >= SNAPSHOT_EVERY || panel::take_refresh() {
        state.snapshot = panel::Snapshot::current();
        state.snapshot_at = Instant::now();
    }

    let mut raw_input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width as f32 / ppp, height as f32 / ppp),
        )),
        time: Some(state.started.elapsed().as_secs_f64()),
        focused: true,
        modifiers: input::modifiers(),
        events: input::take_events(),
        ..Default::default()
    };
    raw_input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(ppp);

    if input::take_stop_text() {
        state.ctx.memory_mut(|m| m.stop_text_input());
    }
    let mut open = true;
    let snapshot = &state.snapshot;
    let output = state.ctx.run(raw_input, |ctx| panel::show(ctx, snapshot, &mut open));
    input::set_pointer_over(state.ctx.is_pointer_over_area() || state.ctx.is_using_pointer());
    input::set_keyboard_wanted(state.ctx.wants_keyboard_input());
    for command in &output.platform_output.commands {
        if let egui::OutputCommand::CopyText(text) = command {
            clipboard::write_text(hwnd, text);
        }
    }
    if !open {
        set_visible(false);
    }
    let (renderer_output, _, _) = egui_directx11::split_output(output);
    state.painter.paint(swap_chain, &state.ctx, renderer_output)
}
