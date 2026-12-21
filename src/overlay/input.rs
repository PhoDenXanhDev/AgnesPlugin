//! Mouse and keyboard input for the overlay through a WndProc hook.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GetAncestor, GetClassNameW, GetWindowThreadProcessId,
    IsWindow, SetWindowLongPtrW, GA_ROOT, GWLP_WNDPROC, WHEEL_DELTA, WM_CAPTURECHANGED, WM_CHAR,
    WM_INPUT, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WNDPROC,
};

use crate::telemetry::debug_log;

const MAX_EVENTS: usize = 256;

static GAME_HWND: AtomicIsize = AtomicIsize::new(0);
static ORIG_PROC: AtomicIsize = AtomicIsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

static POINTER_OVER: AtomicBool = AtomicBool::new(false);

static DRAGGING: AtomicBool = AtomicBool::new(false);

static HAS_CAPTURE: AtomicBool = AtomicBool::new(false);
static PPP_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000);

static KEYBOARD_WANTED: AtomicBool = AtomicBool::new(false);

static STOP_TEXT: AtomicBool = AtomicBool::new(false);

static HIGH_SURROGATE: AtomicU32 = AtomicU32::new(0);
static EVENTS: Mutex<Vec<egui::Event>> = Mutex::new(Vec::new());

extern "system" {
    fn GetRawInputData(raw: isize, command: u32, data: *mut std::ffi::c_void, size: *mut u32, header_size: u32) -> u32;
}

pub(super) fn is_game_window(hwnd: HWND) -> bool {
    let cached = GAME_HWND.load(Ordering::Relaxed);
    if cached != 0 {
        if cached == hwnd.0 as isize {
            return true;
        }
        if unsafe { IsWindow(Some(HWND(cached as *mut _))) }.as_bool() {
            return false;
        }
        GAME_HWND.store(0, Ordering::Relaxed);
    }
    if hwnd.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != std::process::id() || unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
        return false;
    }
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
    if String::from_utf16_lossy(&class[..len]) != "UnityWndClass" {
        return false;
    }
    GAME_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
    true
}

pub(super) fn install(hwnd: HWND) {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let previous = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wnd_proc as usize as isize) };
    if previous == 0 {
        debug_log("[overlay] could not insert the WndProc: panel is display-only, no mouse input");
        return;
    }
    ORIG_PROC.store(previous, Ordering::Release);
}

pub(super) fn set_pixels_per_point(ppp: f32) {
    PPP_BITS.store(ppp.to_bits(), Ordering::Relaxed);
}

pub(super) fn set_pointer_over(over: bool) {
    POINTER_OVER.store(over, Ordering::Relaxed);
}

pub(super) fn set_keyboard_wanted(wanted: bool) {
    KEYBOARD_WANTED.store(wanted, Ordering::Relaxed);
}

pub(super) fn keyboard_wanted() -> bool {
    KEYBOARD_WANTED.load(Ordering::Relaxed)
}

pub(super) fn take_stop_text() -> bool {
    STOP_TEXT.swap(false, Ordering::Relaxed)
}

pub(super) fn modifiers() -> egui::Modifiers {
    let down = |vk: VIRTUAL_KEY| unsafe { GetKeyState(vk.0 as i32) } < 0;
    let ctrl = down(VK_CONTROL);
    egui::Modifiers {
        alt: down(VK_MENU),
        ctrl,
        shift: down(VK_SHIFT),
        mac_cmd: false,
        command: ctrl,
    }
}

pub(super) fn take_events() -> Vec<egui::Event> {
    std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(super) fn on_hidden() {
    POINTER_OVER.store(false, Ordering::Relaxed);
    DRAGGING.store(false, Ordering::Relaxed);
    KEYBOARD_WANTED.store(false, Ordering::Relaxed);
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn push(event: egui::Event) {
    let mut events = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
    if events.len() < MAX_EVENTS {
        events.push(event);
    }
}

fn client_pos(lparam: LPARAM) -> egui::Pos2 {
    let ppp = f32::from_bits(PPP_BITS.load(Ordering::Relaxed));
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as f32;
    egui::pos2(x / ppp, y / ppp)
}

fn wheel_pos(hwnd: HWND, lparam: LPARAM) -> egui::Pos2 {
    let mut point = POINT {
        x: (lparam.0 & 0xFFFF) as u16 as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32,
    };
    let _ = unsafe { ScreenToClient(hwnd, &mut point) };
    let ppp = f32::from_bits(PPP_BITS.load(Ordering::Relaxed));
    egui::pos2(point.x as f32 / ppp, point.y as f32 / ppp)
}

fn primary(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    }
}

fn key_of(vk: u16) -> Option<egui::Key> {
    use egui::Key;
    let named = [
        (VK_BACK, Key::Backspace),
        (VK_DELETE, Key::Delete),
        (VK_LEFT, Key::ArrowLeft),
        (VK_RIGHT, Key::ArrowRight),
        (VK_UP, Key::ArrowUp),
        (VK_DOWN, Key::ArrowDown),
        (VK_HOME, Key::Home),
        (VK_END, Key::End),
        (VK_RETURN, Key::Enter),
        (VK_TAB, Key::Tab),
        (VK_ESCAPE, Key::Escape),
        (VK_INSERT, Key::Insert),
    ];
    if let Some((_, key)) = named.iter().find(|(v, _)| v.0 == vk) {
        return Some(*key);
    }

    if (b'A' as u16..=b'Z' as u16).contains(&vk) {
        return Key::from_name(&char::from(vk as u8).to_string());
    }
    None
}

fn key(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    let vk = wparam.0 as u16;
    let pressed = msg == WM_KEYDOWN;
    let modifiers = modifiers();
    if pressed && modifiers.ctrl && !modifiers.alt {
        match vk {
            v if v == b'V' as u16 => {
                if let Some(text) = super::clipboard::read_text(hwnd) {
                    push(egui::Event::Paste(text));
                }
                return;
            }
            v if v == b'C' as u16 => return push(egui::Event::Copy),
            v if v == b'X' as u16 => return push(egui::Event::Cut),
            _ => {}
        }
    }
    if let Some(key) = key_of(vk) {
        push(egui::Event::Key {
            key,
            physical_key: None,
            pressed,

            repeat: pressed && (lparam.0 >> 30) & 1 == 1,
            modifiers,
        });
    }
}

fn text(wparam: WPARAM) {
    let unit = wparam.0 as u32;
    let ch = match unit {
        0xD800..=0xDBFF => {
            HIGH_SURROGATE.store(unit, Ordering::Relaxed);
            return;
        }
        0xDC00..=0xDFFF => {
            let high = HIGH_SURROGATE.swap(0, Ordering::Relaxed) as u16;
            char::decode_utf16([high, unit as u16]).next().and_then(Result::ok)
        }
        _ => char::from_u32(unit),
    };

    if let Some(c) = ch.filter(|c| !c.is_control()) {
        push(egui::Event::Text(c.to_string()));
    }
}

/// Handles one window message. `true` swallows it so the game does not receive it.
fn handle(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
    let over = POINTER_OVER.load(Ordering::Relaxed);
    let dragging = DRAGGING.load(Ordering::Relaxed);
    let typing = KEYBOARD_WANTED.load(Ordering::Relaxed);
    match msg {
        WM_KEYDOWN | WM_KEYUP if typing => {
            key(hwnd, msg, wparam, lparam);
            true
        }
        WM_CHAR if typing => {
            text(wparam);
            true
        }
        WM_KILLFOCUS if typing => {
            STOP_TEXT.store(true, Ordering::Relaxed);
            false
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if typing && !over && !dragging => {
            STOP_TEXT.store(true, Ordering::Relaxed);
            false
        }
        WM_MOUSEMOVE => {
            push(egui::Event::PointerMoved(client_pos(lparam)));
            dragging
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if over => {
            let pos = client_pos(lparam);
            push(egui::Event::PointerMoved(pos));
            push(primary(pos, true));
            DRAGGING.store(true, Ordering::Relaxed);
            HAS_CAPTURE.store(true, Ordering::Relaxed);
            unsafe { SetCapture(hwnd) };
            true
        }
        WM_LBUTTONUP if dragging => {
            push(primary(client_pos(lparam), false));
            DRAGGING.store(false, Ordering::Relaxed);
            true
        }
        WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONUP
        | WM_MBUTTONDBLCLK => over || dragging,
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if over => {
            let steps = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as f32 / WHEEL_DELTA as f32;
            let delta = if msg == WM_MOUSEWHEEL {
                egui::vec2(0.0, steps)
            } else {
                egui::vec2(-steps, 0.0)
            };
            push(egui::Event::PointerMoved(wheel_pos(hwnd, lparam)));
            push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta,
                modifiers: egui::Modifiers::default(),
            });
            true
        }
        _ => false,
    }
}

unsafe fn raw_keyboard(lparam: LPARAM) -> Option<(u16, bool)> {
    const RID_INPUT: u32 = 0x1000_0003;
    const HEADER: u32 = 24;
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    let n = GetRawInputData(lparam.0, RID_INPUT, buf.as_mut_ptr().cast(), &mut size, HEADER);
    if n == u32::MAX || n < HEADER + 8 {
        return None;
    }
    let kind = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if kind != 1 {
        return None;
    }
    let flags = u16::from_le_bytes([buf[26], buf[27]]);
    let vk = u16::from_le_bytes([buf[30], buf[31]]);
    Some((vk, flags & 1 == 0))
}

unsafe fn free_camera_keys(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    use crate::graphics::free_camera;
    if super::is_visible() && KEYBOARD_WANTED.load(Ordering::Relaxed) {
        return None;
    }
    match msg {
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == free_camera::TOGGLE_KEY {
                if (lparam.0 >> 30) & 1 == 0 {
                    free_camera::toggle();
                }
                return Some(LRESULT(0));
            }
            free_camera::swallows_key(vk).then_some(LRESULT(0))
        }
        WM_INPUT if free_camera::effective() => match raw_keyboard(lparam) {
            Some((vk, true)) if free_camera::swallows_key(vk) || vk == free_camera::TOGGLE_KEY => {
                Some(DefWindowProcW(hwnd, msg, wparam, lparam))
            }
            _ => None,
        },
        _ => None,
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if let Ok(Some(result)) = std::panic::catch_unwind(|| free_camera_keys(hwnd, msg, wparam, lparam)) {
        return result;
    }
    let visible = super::is_visible();
    let swallow = visible
        && std::panic::catch_unwind(|| handle(hwnd, msg, wparam, lparam)).unwrap_or(false);

    if msg == WM_LBUTTONUP && HAS_CAPTURE.swap(false, Ordering::Relaxed) && GetCapture() == hwnd {
        let _ = ReleaseCapture();
    }
    if msg == WM_CAPTURECHANGED {
        HAS_CAPTURE.store(false, Ordering::Relaxed);
        if DRAGGING.swap(false, Ordering::Relaxed) {
            push(primary(egui::Pos2::ZERO, false));
        }
    }
    if swallow {
        return LRESULT(0);
    }

    if visible
        && msg == WM_INPUT
        && (POINTER_OVER.load(Ordering::Relaxed)
            || DRAGGING.load(Ordering::Relaxed)
            || KEYBOARD_WANTED.load(Ordering::Relaxed))
    {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    call_previous(hwnd, msg, wparam, lparam)
}

unsafe fn call_previous(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut previous = ORIG_PROC.load(Ordering::Acquire);
    for _ in 0..10_000 {
        if previous != 0 {
            break;
        }
        std::hint::spin_loop();
        previous = ORIG_PROC.load(Ordering::Acquire);
    }
    if previous == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let previous: WNDPROC = std::mem::transmute(previous);
    CallWindowProcW(previous, hwnd, msg, wparam, lparam)
}
