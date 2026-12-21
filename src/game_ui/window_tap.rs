//! Real mouse click into the game window, for screens without a UI button.

use std::ffi::c_void;
use std::time::Duration;

use crate::telemetry::debug_log;

const HOLD: Duration = Duration::from_millis(80);

#[cfg(windows)]
mod imp {
    use super::*;

    type Hwnd = *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(callback: extern "system" fn(Hwnd, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn GetClassNameW(hwnd: Hwnd, name: *mut u16, max: i32) -> i32;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const MK_LBUTTON: usize = 0x0001;

    struct Search {
        pid: u32,
        best: Hwnd,
        best_score: i64,
    }

    unsafe fn client_size(hwnd: Hwnd) -> (i32, i32) {
        let mut r = Rect::default();
        if GetClientRect(hwnd, &mut r) == 0 {
            return (0, 0);
        }
        (r.right - r.left, r.bottom - r.top)
    }

    extern "system" fn visit(hwnd: Hwnd, lparam: isize) -> i32 {
        unsafe {
            let s = &mut *(lparam as *mut Search);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != s.pid || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let (w, h) = client_size(hwnd);
            if w <= 0 || h <= 0 {
                return 1;
            }
            let mut name = [0u16; 64];
            let n = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
            let unity = String::from_utf16_lossy(&name[..n]) == "UnityWndClass";

            let score = i64::from(w) * i64::from(h) + if unity { 1 << 40 } else { 0 };
            if score > s.best_score {
                s.best = hwnd;
                s.best_score = score;
            }
            1
        }
    }

    pub(super) fn tap(x: f64, y: f64) -> Result<String, String> {
        unsafe {
            let mut s = Search {
                pid: GetCurrentProcessId(),
                best: std::ptr::null_mut(),
                best_score: 0,
            };
            EnumWindows(visit, &mut s as *mut Search as isize);
            if s.best.is_null() {
                return Err("game window not found".into());
            }
            let (w, h) = client_size(s.best);
            let (px, py) = to_client(x, y, w, h)?;
            let lp = lparam(px, py);
            let post = |msg: u32, wp: usize| -> Result<(), String> {
                if PostMessageW(s.best, msg, wp, lp) == 0 {
                    return Err(format!("PostMessage 0x{msg:04X} failed"));
                }
                Ok(())
            };
            post(WM_MOUSEMOVE, 0)?;
            post(WM_LBUTTONDOWN, MK_LBUTTON)?;
            std::thread::sleep(HOLD);
            post(WM_LBUTTONUP, 0)?;
            Ok(format!("tap ({x:.3}, {y:.3}) → {px},{py} px of {w}×{h}"))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn tap(_x: f64, _y: f64) -> Result<String, String> {
        Err("Windows only".into())
    }
}

fn to_client(x: f64, y: f64, width: i32, height: i32) -> Result<(i32, i32), String> {
    if !(x.is_finite() && y.is_finite() && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)) {
        return Err("x, y must be within 0..1".into());
    }
    if width <= 0 || height <= 0 {
        return Err("the game window has no size".into());
    }
    let px = (x * f64::from(width - 1)).round() as i32;
    let py = (y * f64::from(height - 1)).round() as i32;
    Ok((px, py))
}

fn lparam(x: i32, y: i32) -> isize {
    (((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)) as isize
}

pub(crate) fn window_tap(x: f64, y: f64) -> Result<String, String> {
    let r = imp::tap(x, y);
    match &r {
        Ok(done) => debug_log(&format!("[controller] tap ok: {done}")),
        Err(e) => debug_log(&format!("[controller] tap FAILED ({x:.4}, {y:.4}): {e}")),
    }
    r
}

#[cfg(test)]
mod tests;
