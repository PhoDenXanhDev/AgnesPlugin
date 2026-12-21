//! Records every dialog the game opens (DialogManager hooks) and real clicks.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::Serialize;

use crate::telemetry::*;

macro_rules! click_hook {
    ($name:ident, $slot:ident, $label:literal) => {
        unsafe extern "C" fn $name(this: *mut c_void, data: *mut c_void, method: *mut c_void) {
            #[cfg(feature = "debug-api")]
            let this_addr = this as usize;
            guarded(move || {
                super::controller::note_click($label);
                #[cfg(feature = "debug-api")]
                super::click_log::on_click(this_addr, $label);
            });
            let orig = $slot.load(Ordering::Relaxed);
            if orig != 0 {
                std::mem::transmute::<usize, ClickFn>(orig)(this, data, method);
            }
        }
    };
}

const MAX_ENTRIES: usize = 4000;

const MAX_STRING_CHARS: i32 = 4096;

const OFF_FORM_TYPE: usize = 0x10;
const OFF_TITLE: usize = 0x18;
const OFF_DIALOG_TYPE: usize = 0x30;
const OFF_LEFT_BUTTON: usize = 0x38;
const OFF_RIGHT_BUTTON: usize = 0x40;
const OFF_CENTER_BUTTON: usize = 0x50;
const OFF_TEXT: usize = 0xc8;
const OFF_FOOTER: usize = 0x110;

const OFF_DIALOG_DATA: usize = 0x38;
const MAX_ACTIVE: usize = 32;

const UNMATCHED_TTL_MS: u64 = 60_000;

static ACTIVE: Mutex<Option<ActiveStore>> = Mutex::new(None);
static STORE: Mutex<Option<DialogStore>> = Mutex::new(None);
static ORIG_PUSH_DIALOG: AtomicUsize = AtomicUsize::new(0);
static ORIG_PUSH_SYSTEM: AtomicUsize = AtomicUsize::new(0);
static ORIG_PUSH_SEQUENCE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PUSH_STEAM_SEQUENCE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PUSH_ERROR: AtomicUsize = AtomicUsize::new(0);
static ORIG_PUSH_DAY_CHANGE: AtomicUsize = AtomicUsize::new(0);
static ORIG_POP_DIALOG: AtomicUsize = AtomicUsize::new(0);
static ORIG_DESTROY_DIALOG: AtomicUsize = AtomicUsize::new(0);
static ORIG_REMOVE_ALL: AtomicUsize = AtomicUsize::new(0);
static ORIG_DESTROY_ALL: AtomicUsize = AtomicUsize::new(0);
static ORIG_TOAST_SHOW: AtomicUsize = AtomicUsize::new(0);
static ORIG_CLICK_COMMON: AtomicUsize = AtomicUsize::new(0);
static ORIG_CLICK_BUTTON: AtomicUsize = AtomicUsize::new(0);
static ORIG_CLICK_TOGGLE: AtomicUsize = AtomicUsize::new(0);

type PopDialogFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type DestroyDialogFn = unsafe extern "C" fn(*mut c_void, *mut c_void, bool, *mut c_void);
type AllDialogFn = unsafe extern "C" fn(*mut c_void, bool, *mut c_void);

type PushDialogFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type PushSystemFn = unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void;
type PushSequenceFn = unsafe extern "C" fn(*mut c_void, *mut c_void, bool) -> *mut c_void;
type PushSteamSequenceFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
type PushErrorFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, i32);
type PushDayChangeFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ToastShowFn = unsafe extern "C" fn(*mut c_void, *mut c_void, f32, *mut c_void);
type ClickFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct DialogEntry {
    pub(crate) sources: Vec<&'static str>,
    pub(crate) form_type: Option<i32>,
    pub(crate) dialog_type: Option<i32>,

    pub(crate) popup_type: Option<i32>,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) footer: String,
    pub(crate) left_button: String,
    pub(crate) center_button: String,
    pub(crate) right_button: String,
    pub(crate) count: u32,
    pub(crate) first_seen_ms: u64,
    pub(crate) last_seen_ms: u64,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct DialogStats {
    pub(crate) pushes: u64,
    pub(crate) unique: usize,

    pub(crate) dropped: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DialogCapture {
    pub(crate) source: &'static str,
    pub(crate) form_type: Option<i32>,
    pub(crate) dialog_type: Option<i32>,
    pub(crate) popup_type: Option<i32>,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) footer: String,
    pub(crate) left_button: String,
    pub(crate) center_button: String,
    pub(crate) right_button: String,
}

impl DialogCapture {
    fn key(&self) -> String {
        [
            self.title.as_str(),
            &self.text,
            &self.footer,
            &self.left_button,
            &self.center_button,
            &self.right_button,
        ]
        .join("\u{1}")
    }

    fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.text.is_empty()
            && self.footer.is_empty()
            && self.left_button.is_empty()
            && self.center_button.is_empty()
            && self.right_button.is_empty()
    }
}

#[derive(Default)]
struct DialogStore {
    index: HashMap<String, usize>,
    entries: Vec<DialogEntry>,
    stats: DialogStats,
}

impl DialogStore {
    fn record(&mut self, cap: DialogCapture, now_ms: u64) -> Option<DialogEntry> {
        self.stats.pushes += 1;
        if cap.is_empty() {
            return None;
        }
        let key = cap.key();
        if let Some(&i) = self.index.get(&key) {
            let entry = &mut self.entries[i];
            entry.count = entry.count.saturating_add(1);
            entry.last_seen_ms = now_ms;
            if !entry.sources.contains(&cap.source) {
                entry.sources.push(cap.source);
            }
            if entry.form_type.is_none() {
                entry.form_type = cap.form_type;
            }
            if entry.dialog_type.is_none() {
                entry.dialog_type = cap.dialog_type;
            }
            if entry.popup_type.is_none() {
                entry.popup_type = cap.popup_type;
            }
            return None;
        }
        if self.entries.len() >= MAX_ENTRIES {
            self.stats.dropped += 1;
            return None;
        }
        let entry = DialogEntry {
            sources: vec![cap.source],
            form_type: cap.form_type,
            dialog_type: cap.dialog_type,
            popup_type: cap.popup_type,
            title: cap.title,
            text: cap.text,
            footer: cap.footer,
            left_button: cap.left_button,
            center_button: cap.center_button,
            right_button: cap.right_button,
            count: 1,
            first_seen_ms: now_ms,
            last_seen_ms: now_ms,
        };
        self.index.insert(key, self.entries.len());
        self.entries.push(entry.clone());
        self.stats.unique = self.entries.len();
        Some(entry)
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct ActiveDialog {
    pub(crate) id: u64,
    pub(crate) source: &'static str,
    pub(crate) form_type: Option<i32>,
    pub(crate) dialog_type: Option<i32>,
    pub(crate) popup_type: Option<i32>,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) footer: String,
    pub(crate) left_button: String,
    pub(crate) center_button: String,
    pub(crate) right_button: String,
    pub(crate) opened_ms: u64,

    pub(crate) age_ms: u64,

    #[serde(skip)]
    dialog_ptr: usize,
    #[serde(skip)]
    data_ptr: usize,
}

#[derive(Default)]
struct ActiveStore {
    next_id: u64,
    list: Vec<ActiveDialog>,
}

impl ActiveStore {
    fn prune(&mut self, now_ms: u64) {
        self.list.retain(|d| {
            d.dialog_ptr != 0
                || d.data_ptr != 0
                || now_ms.saturating_sub(d.opened_ms) < UNMATCHED_TTL_MS
        });
    }

    fn open(&mut self, cap: DialogCapture, data_ptr: usize, dialog_ptr: usize, now_ms: u64) {
        self.prune(now_ms);

        let existing = self.list.iter().position(|d| {
            (dialog_ptr != 0 && d.dialog_ptr == dialog_ptr)
                || (data_ptr != 0 && d.data_ptr == data_ptr)
        });

        let pending = || {
            self.list.iter().position(|d| {
                d.dialog_ptr == 0 && d.data_ptr == 0 && d.title == cap.title && d.text == cap.text
            })
        };
        let slot = existing.or_else(|| {
            if data_ptr != 0 || dialog_ptr != 0 {
                pending()
            } else {
                None
            }
        });
        if let Some(i) = slot {
            let d = &mut self.list[i];
            d.form_type = cap.form_type.or(d.form_type);
            d.dialog_type = cap.dialog_type.or(d.dialog_type);
            d.footer = cap.footer;
            d.left_button = cap.left_button;
            d.center_button = cap.center_button;
            d.right_button = cap.right_button;
            if dialog_ptr != 0 {
                d.dialog_ptr = dialog_ptr;
            }
            if data_ptr != 0 {
                d.data_ptr = data_ptr;
            }
            return;
        }
        if self.list.len() >= MAX_ACTIVE {
            self.list.remove(0);
        }
        self.next_id += 1;
        self.list.push(ActiveDialog {
            id: self.next_id,
            source: cap.source,
            form_type: cap.form_type,
            dialog_type: cap.dialog_type,
            popup_type: cap.popup_type,
            title: cap.title,
            text: cap.text,
            footer: cap.footer,
            left_button: cap.left_button,
            center_button: cap.center_button,
            right_button: cap.right_button,
            opened_ms: now_ms,
            age_ms: 0,
            dialog_ptr,
            data_ptr,
        });
    }

    fn close(&mut self, dialog_ptr: usize, data_ptr: usize) {
        self.list.retain(|d| {
            !((dialog_ptr != 0 && d.dialog_ptr == dialog_ptr)
                || (data_ptr != 0 && d.data_ptr == data_ptr))
        });
    }
}

fn with_active<R>(f: impl FnOnce(&mut ActiveStore) -> R) -> R {
    let mut guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(ActiveStore::default))
}

pub(crate) fn dialogs_active() -> Vec<ActiveDialog> {
    with_active(|a| {
        let now = now_millis();
        a.prune(now);
        a.list
            .iter()
            .map(|d| ActiveDialog {
                age_ms: now.saturating_sub(d.opened_ms),
                ..d.clone()
            })
            .collect()
    })
}

fn with_store<R>(f: impl FnOnce(&mut DialogStore) -> R) -> R {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(DialogStore::default))
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialogs_snapshot() -> (Vec<DialogEntry>, DialogStats) {
    with_store(|s| (s.entries.clone(), s.stats.clone()))
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialogs_clear() {
    with_store(|s| *s = DialogStore::default());
}

fn dialogs_path() -> std::path::PathBuf {
    output_path("dialogs.jsonl")
}

fn dialogs_txt_path() -> std::path::PathBuf {
    output_path("dialogs.txt")
}

pub(crate) fn txt_line(entry: &DialogEntry) -> String {
    fn quoted(s: &str) -> String {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        format!("[\"{}\"]", s.replace('\n', "\\n").replace('"', "\\\""))
    }
    format!("{} {} []", quoted(&entry.title), quoted(&entry.text))
}

fn append_line(path: std::path::PathBuf, line: &str) {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{line}");
    }
}

fn append_entry(entry: &DialogEntry) {
    if let Ok(line) = serde_json::to_string(entry) {
        append_line(dialogs_path(), &line);
    }
    append_line(dialogs_txt_path(), &txt_line(entry));
}

fn submit(cap: DialogCapture) {
    let now = now_millis();
    if let Some(entry) = with_store(|s| s.record(cap, now)) {
        append_entry(&entry);
    }
}

unsafe fn read_u32_at(base: *const u8, offset: usize) -> u32 {
    std::ptr::read_unaligned(base.add(offset) as *const u32)
}

unsafe fn read_ptr_at(base: *const u8, offset: usize) -> *const u8 {
    std::ptr::read_unaligned(base.add(offset) as *const *const u8)
}

pub(crate) unsafe fn read_dialog_string(s: *const u8) -> String {
    if s.is_null()
        || (s as usize) < 0x10000
        || !super::dialog_tree::readable(s as *const c_void, 0x14)
    {
        return String::new();
    }
    let len = read_u32_at(s, 0x10) as i32;
    if len <= 0 || len > MAX_STRING_CHARS {
        return String::new();
    }
    if !super::dialog_tree::readable(s as *const c_void, 0x14 + len as usize * 2) {
        return String::new();
    }
    let chars = std::slice::from_raw_parts(s.add(0x14) as *const u16, len as usize);
    String::from_utf16_lossy(chars)
}

unsafe fn read_str_field(obj: *const u8, offset: usize) -> String {
    read_dialog_string(read_ptr_at(obj, offset))
}

pub(crate) unsafe fn capture_data(source: &'static str, data: *const u8) -> Option<DialogCapture> {
    if data.is_null() || (data as usize) < 0x10000 {
        return None;
    }
    Some(DialogCapture {
        source,
        form_type: Some(read_u32_at(data, OFF_FORM_TYPE) as i32),
        dialog_type: Some(read_u32_at(data, OFF_DIALOG_TYPE) as i32),
        popup_type: None,
        title: read_str_field(data, OFF_TITLE),
        text: read_str_field(data, OFF_TEXT),
        footer: read_str_field(data, OFF_FOOTER),
        left_button: read_str_field(data, OFF_LEFT_BUTTON),
        center_button: read_str_field(data, OFF_CENTER_BUTTON),
        right_button: read_str_field(data, OFF_RIGHT_BUTTON),
    })
}

fn guarded(f: impl FnOnce() + std::panic::UnwindSafe) {
    let _ = std::panic::catch_unwind(f);
}

fn note_first_fire(name: &str) {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.iter().any(|s| s == name) {
        seen.push(name.to_owned());
        debug_log(&format!("dialog hook FIRED: {name}"));
    }
}

unsafe fn record_data(source: &'static str, data: *mut c_void) -> Option<DialogCapture> {
    let addr = data as usize;
    std::panic::catch_unwind(move || {
        note_first_fire(source);
        let cap = unsafe { capture_data(source, addr as *const u8) }?;
        submit(cap.clone());
        Some(cap)
    })
    .ok()
    .flatten()
}

fn track_open(cap: Option<DialogCapture>, data_ptr: usize, dialog_ptr: usize) {
    let Some(cap) = cap else { return };
    guarded(move || {
        if dialog_ptr != 0 {
            super::dialog_tree::dialog_trace_schedule(
                cap.source, dialog_ptr, data_ptr, &cap.title, &cap.text,
            );
        }
        with_active(|a| a.open(cap, data_ptr, dialog_ptr, now_millis()))
    });
}

pub(crate) fn dialog_ptr_for(id: u64) -> Option<(usize, bool)> {
    with_active(|a| {
        a.prune(now_millis());
        let d = a.list.iter().find(|d| d.id == id)?;
        let top = a
            .list
            .iter()
            .filter(|d| d.dialog_ptr != 0 && d.source != "PushSteamDialogSequence")
            .last()
            .map(|d| d.id);
        Some((d.dialog_ptr, top == Some(id)))
    })
}

pub(crate) fn dialog_for_ptr(dialog_ptr: usize) -> Option<(u64, bool, String)> {
    if dialog_ptr == 0 {
        return None;
    }
    let found = with_active(|a| {
        a.prune(now_millis());
        a.list
            .iter()
            .find(|d| d.dialog_ptr == dialog_ptr)
            .map(|d| (d.id, d.right_button.clone()))
    })?;
    let (_, top) = dialog_ptr_for(found.0)?;
    Some((found.0, top, found.1))
}

pub(crate) fn dialog_is_open(dialog_ptr: usize) -> bool {
    dialog_ptr != 0 && with_active(|a| a.list.iter().any(|d| d.dialog_ptr == dialog_ptr))
}

unsafe fn track_close(dialog: *mut c_void) {
    let dialog_ptr = dialog as usize;
    guarded(move || {
        if dialog_ptr < 0x10000 {
            return;
        }
        let data_ptr = unsafe { read_ptr_at(dialog_ptr as *const u8, OFF_DIALOG_DATA) } as usize;
        with_active(|a| a.close(dialog_ptr, data_ptr));
    });
}

fn track_close_all() {
    guarded(|| with_active(|a| a.list.clear()));
}

unsafe extern "C" fn push_dialog_hook(data: *mut c_void) -> *mut c_void {
    let cap = record_data("PushDialog", data);
    let orig = ORIG_PUSH_DIALOG.load(Ordering::Relaxed);
    if orig == 0 {
        return std::ptr::null_mut();
    }
    let dialog = std::mem::transmute::<usize, PushDialogFn>(orig)(data);
    track_open(cap, data as usize, dialog as usize);
    dialog
}

unsafe extern "C" fn push_system_dialog_hook(data: *mut c_void, outside: bool) -> *mut c_void {
    let cap = record_data("PushSystemDialog", data);
    let orig = ORIG_PUSH_SYSTEM.load(Ordering::Relaxed);
    if orig == 0 {
        return std::ptr::null_mut();
    }
    let dialog = std::mem::transmute::<usize, PushSystemFn>(orig)(data, outside);
    track_open(cap, data as usize, dialog as usize);
    dialog
}

unsafe extern "C" fn push_dialog_sequence_hook(
    this: *mut c_void,
    data: *mut c_void,
    close_prev: bool,
) -> *mut c_void {
    let cap = record_data("PushDialogSequence", data);
    let orig = ORIG_PUSH_SEQUENCE.load(Ordering::Relaxed);
    if orig == 0 {
        return std::ptr::null_mut();
    }
    let dialog = std::mem::transmute::<usize, PushSequenceFn>(orig)(this, data, close_prev);
    track_open(cap, data as usize, dialog as usize);
    dialog
}

unsafe extern "C" fn push_steam_dialog_sequence_hook(
    this: *mut c_void,
    data: *mut c_void,
) -> *mut c_void {
    let cap = record_data("PushSteamDialogSequence", data);
    let orig = ORIG_PUSH_STEAM_SEQUENCE.load(Ordering::Relaxed);
    if orig == 0 {
        return std::ptr::null_mut();
    }
    let dialog = std::mem::transmute::<usize, PushSteamSequenceFn>(orig)(this, data);
    track_open(cap, data as usize, dialog as usize);
    dialog
}

unsafe extern "C" fn pop_dialog_hook(target: *mut c_void, on_complete: *mut c_void) {
    track_close(target);
    let orig = ORIG_POP_DIALOG.load(Ordering::Relaxed);
    if orig != 0 {
        std::mem::transmute::<usize, PopDialogFn>(orig)(target, on_complete);
    }
}

unsafe extern "C" fn destroy_dialog_hook(
    dialog: *mut c_void,
    bg: *mut c_void,
    animate: bool,
    on_complete: *mut c_void,
) {
    track_close(dialog);
    let orig = ORIG_DESTROY_DIALOG.load(Ordering::Relaxed);
    if orig != 0 {
        std::mem::transmute::<usize, DestroyDialogFn>(orig)(dialog, bg, animate, on_complete);
    }
}

unsafe extern "C" fn remove_all_dialog_hook(
    on_complete: *mut c_void,
    animate: bool,
    on_anim: *mut c_void,
) {
    track_close_all();
    let orig = ORIG_REMOVE_ALL.load(Ordering::Relaxed);
    if orig != 0 {
        std::mem::transmute::<usize, AllDialogFn>(orig)(on_complete, animate, on_anim);
    }
}

unsafe extern "C" fn destroy_all_dialog_hook(
    on_complete: *mut c_void,
    animate: bool,
    on_anim: *mut c_void,
) {
    track_close_all();
    let orig = ORIG_DESTROY_ALL.load(Ordering::Relaxed);
    if orig != 0 {
        std::mem::transmute::<usize, AllDialogFn>(orig)(on_complete, animate, on_anim);
    }
}

unsafe extern "C" fn push_error_common_hook(
    message: *mut c_void,
    header: *mut c_void,
    on_close: *mut c_void,
    popup_type: i32,
) {
    let (message_addr, header_addr) = (message as usize, header as usize);
    guarded(move || {
        note_first_fire("PushErrorCommon");
        let cap = DialogCapture {
            source: "PushErrorCommon",
            popup_type: Some(popup_type),
            title: unsafe { read_dialog_string(header_addr as *const u8) },
            text: unsafe { read_dialog_string(message_addr as *const u8) },
            ..Default::default()
        };
        submit(cap.clone());

        track_open(Some(cap), 0, 0);
    });
    let orig = ORIG_PUSH_ERROR.load(Ordering::Relaxed);
    if orig != 0 {
        std::mem::transmute::<usize, PushErrorFn>(orig)(message, header, on_close, popup_type);
    }
}

unsafe extern "C" fn push_day_change_hook(on_accept: *mut c_void) -> *mut c_void {
    let orig = ORIG_PUSH_DAY_CHANGE.load(Ordering::Relaxed);
    if orig == 0 {
        return std::ptr::null_mut();
    }
    let dialog = std::mem::transmute::<usize, PushDayChangeFn>(orig)(on_accept);
    let dialog_addr = dialog as usize;
    guarded(move || {
        let dialog = dialog_addr as *const u8;
        if dialog.is_null() || (dialog as usize) < 0x10000 {
            return;
        }
        let data = unsafe { read_ptr_at(dialog, OFF_DIALOG_DATA) };
        if let Some(cap) = unsafe { capture_data("PushDayChangeDialog", data) } {
            submit(cap.clone());
            track_open(Some(cap), data as usize, dialog_addr);
        }
    });
    dialog
}

unsafe extern "C" fn toast_show_hook(
    this: *mut c_void,
    text: *mut c_void,
    display_time: f32,
    method: *mut c_void,
) {
    let text_addr = text as usize;
    guarded(move || {
        note_first_fire("Toast");
        let text = unsafe { read_dialog_string(text_addr as *const u8) };
        if text.is_empty() {
            return;
        }
        super::controller::note_toast(&text, display_time);
        submit(DialogCapture {
            source: "Toast",
            text: text.clone(),
            ..Default::default()
        });
        super::dialog_tree::dialog_trace_push_toast(&text, display_time);
    });
    let orig = ORIG_TOAST_SHOW.load(Ordering::Relaxed);
    if orig != 0 {
        std::mem::transmute::<usize, ToastShowFn>(orig)(this, text, display_time, method);
    }
}

unsafe fn hook_toast(api: &Api) -> bool {
    if ORIG_TOAST_SHOW.load(Ordering::Relaxed) != 0 {
        return true;
    }
    let Some(addr) = find_method_addr(api, "umamusume", "Gallop", "Notification", "ShowInner", 2)
    else {
        return false;
    };
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let ret = (api.interceptor_hook)(
        interceptor,
        addr as *mut c_void,
        toast_show_hook as *mut c_void,
    );
    if ret.is_null() {
        debug_log("Notification.ShowInner hook FAILED (null)");
        return true;
    }
    ORIG_TOAST_SHOW.store(ret as usize, Ordering::Relaxed);
    debug_log("Notification.ShowInner hooked");
    true
}

click_hook!(click_common_hook, ORIG_CLICK_COMMON, "ButtonCommon");
click_hook!(click_button_hook, ORIG_CLICK_BUTTON, "Button");
click_hook!(click_toggle_hook, ORIG_CLICK_TOGGLE, "Toggle");

unsafe fn hook_clicks(api: &Api) -> bool {
    let targets: [(&str, &str, &str, *mut c_void, &AtomicUsize); 3] = [
        (
            "umamusume",
            "Gallop",
            "ButtonCommon",
            click_common_hook as *mut c_void,
            &ORIG_CLICK_COMMON,
        ),
        (
            "UnityEngine.UI",
            "UnityEngine.UI",
            "Button",
            click_button_hook as *mut c_void,
            &ORIG_CLICK_BUTTON,
        ),
        (
            "UnityEngine.UI",
            "UnityEngine.UI",
            "Toggle",
            click_toggle_hook as *mut c_void,
            &ORIG_CLICK_TOGGLE,
        ),
    ];
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    for (image, ns, class, hook, slot) in targets {
        if slot.load(Ordering::Relaxed) != 0 {
            continue;
        }
        let Some(addr) = find_method_addr(api, image, ns, class, "OnPointerClick", 1) else {
            debug_log(&format!("{class}.OnPointerClick not found"));
            continue;
        };
        let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, hook);
        if ret.is_null() {
            debug_log(&format!("{class}.OnPointerClick hook FAILED (null)"));
            continue;
        }
        slot.store(ret as usize, Ordering::Relaxed);
        debug_log(&format!("{class}.OnPointerClick hooked"));
    }
    true
}

unsafe fn hook_method(
    api: &Api,
    method: &str,
    args: i32,
    hook: *mut c_void,
    slot: &AtomicUsize,
) -> bool {
    if slot.load(Ordering::Relaxed) != 0 {
        return true;
    }
    let Some(addr) = find_method_addr(api, "umamusume", "Gallop", "DialogManager", method, args)
    else {
        return false;
    };
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, hook);
    if ret.is_null() {
        debug_log(&format!("DialogManager.{method} hook FAILED (null)"));
        return true;
    }
    slot.store(ret as usize, Ordering::Relaxed);
    debug_log(&format!("DialogManager.{method} hooked"));
    true
}

pub(crate) unsafe fn install_dialog_hooks(api: &Api) {
    for attempt in 0..20 {
        let results = [
            hook_method(
                api,
                "PushDialog",
                1,
                push_dialog_hook as *mut c_void,
                &ORIG_PUSH_DIALOG,
            ),
            hook_method(
                api,
                "PushSystemDialog",
                2,
                push_system_dialog_hook as *mut c_void,
                &ORIG_PUSH_SYSTEM,
            ),
            hook_method(
                api,
                "PushDialogSequence",
                2,
                push_dialog_sequence_hook as *mut c_void,
                &ORIG_PUSH_SEQUENCE,
            ),
            hook_method(
                api,
                "PushSteamDialogSequence",
                1,
                push_steam_dialog_sequence_hook as *mut c_void,
                &ORIG_PUSH_STEAM_SEQUENCE,
            ),
            hook_method(
                api,
                "PushErrorCommon",
                4,
                push_error_common_hook as *mut c_void,
                &ORIG_PUSH_ERROR,
            ),
            hook_method(
                api,
                "PushDayChangeDialog",
                1,
                push_day_change_hook as *mut c_void,
                &ORIG_PUSH_DAY_CHANGE,
            ),
            hook_method(
                api,
                "PopDialog",
                2,
                pop_dialog_hook as *mut c_void,
                &ORIG_POP_DIALOG,
            ),
            hook_method(
                api,
                "DestroyDialog",
                4,
                destroy_dialog_hook as *mut c_void,
                &ORIG_DESTROY_DIALOG,
            ),
            hook_method(
                api,
                "RemoveAllDialog",
                3,
                remove_all_dialog_hook as *mut c_void,
                &ORIG_REMOVE_ALL,
            ),
            hook_method(
                api,
                "DestroyAllDialog",
                3,
                destroy_all_dialog_hook as *mut c_void,
                &ORIG_DESTROY_ALL,
            ),
            hook_toast(api),
            hook_clicks(api),
        ];
        if results.iter().all(|ok| *ok) {
            log_msg(api, "dialog capture hooks installed");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        if attempt % 20 == 0 {
            debug_log(&format!("waiting for DialogManager (attempt {attempt})"));
        }
    }
    debug_log("DialogManager hooks incomplete after retries");
}

#[cfg(test)]
mod tests;
