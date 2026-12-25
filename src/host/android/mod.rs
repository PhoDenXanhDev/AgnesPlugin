mod api;
mod dlopen;
mod egl;
mod entry;
mod il2cpp;
mod interceptor;
mod keyboard;
mod sqlite;
mod touch;

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const RTLD_LAZY: c_int = 1;

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

#[link(name = "log")]
extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

const LOG_VERBOSE: c_int = 2;
const LOG_DEBUG: c_int = 3;
const LOG_INFO: c_int = 4;
const LOG_WARN: c_int = 5;
const LOG_ERROR: c_int = 6;

const LOG_TAG: &CStr = c"AgnesPlugin";

pub(crate) use sqlite::symbol as sqlite_symbol;

fn write_logcat(priority: c_int, msg: &str) {
    let text = CString::new(msg.replace('\0', " ")).unwrap_or_default();
    unsafe { __android_log_write(priority, LOG_TAG.as_ptr(), text.as_ptr()) };
}

pub(crate) fn logcat(msg: &str) {
    write_logcat(LOG_INFO, msg);
}

fn warn(msg: &str) {
    write_logcat(LOG_WARN, msg);
}

static GAME_FILES_DIR: OnceLock<PathBuf> = OnceLock::new();
static PLUGIN_DIR: OnceLock<PathBuf> = OnceLock::new();

fn game_files_dir() -> &'static Path {
    GAME_FILES_DIR.get_or_init(|| PathBuf::from(format!("/data/data/{}/files", package_name())))
}

pub(crate) fn plugin_dir() -> &'static Path {
    PLUGIN_DIR.get_or_init(|| game_files_dir().join("agnes"))
}

fn package_name() -> String {
    let cmdline = std::fs::read("/proc/self/cmdline").unwrap_or_default();
    let name = cmdline.split(|&b| b == 0).next().unwrap_or_default();
    String::from_utf8_lossy(name).into_owned()
}

fn init_files() {
    let dir = plugin_dir();
    let _ = std::fs::create_dir_all(dir);
    crate::telemetry::set_log_path(dir.join("AgnesPlugin.log"));
}
