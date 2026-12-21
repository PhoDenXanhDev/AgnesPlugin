//! Windows clipboard (Unicode text) for overlay text fields.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

const CF_UNICODETEXT: u32 = 13;

const MAX_CHARS: usize = 4096;

pub(super) fn read_text(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = read_locked();
        let _ = CloseClipboard();
        text
    }
}

unsafe fn read_locked() -> Option<String> {
    let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
    let memory = HGLOBAL(handle.0);
    let ptr = GlobalLock(memory) as *const u16;
    if ptr.is_null() {
        return None;
    }
    let capacity = (GlobalSize(memory) / 2).min(MAX_CHARS);
    let units = std::slice::from_raw_parts(ptr, capacity);
    let len = units.iter().position(|&u| u == 0).unwrap_or(capacity);
    let text = String::from_utf16_lossy(&units[..len]);
    let _ = GlobalUnlock(memory);
    Some(text)
}

pub(super) fn write_text(hwnd: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let ptr = GlobalLock(memory) as *mut u16;
            if ptr.is_null() {
                let _ = GlobalFree(Some(memory));
            } else {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(memory);

                if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_err() {
                    let _ = GlobalFree(Some(memory));
                }
            }
        }
        let _ = CloseClipboard();
    }
}
