use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;

use super::*;

const LOG_PATH_HINT: &str = "AgnesPlugin.log";

const MAX_LOG_BYTES: u64 = 256 * 1024;
static LOG_DIR_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) static LOG_FILE: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
pub(crate) static LOG_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn set_log_path(path: std::path::PathBuf) {
    if let Ok(mut guard) = LOG_FILE.lock() {
        if guard.is_none() {
            *guard = Some(path);
        }
    }
}

#[cfg(not(target_os = "android"))]
fn default_log_path() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hachimi").join(LOG_PATH_HINT)))
        .unwrap_or_else(|| std::path::PathBuf::from(LOG_PATH_HINT))
}

#[cfg(target_os = "android")]
fn default_log_path() -> std::path::PathBuf {
    crate::host::plugin_dir().join(LOG_PATH_HINT)
}

pub fn debug_log(msg: &str) {
    #[cfg(target_os = "android")]
    crate::host::logcat(msg);

    let path = {
        let guard = LOG_FILE.lock().unwrap();
        match guard.as_ref() {
            Some(p) => p.clone(),
            None => {
                let fallback = default_log_path();
                drop(guard);
                set_log_path(fallback.clone());
                fallback
            }
        }
    };

    let _lk = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ts = now_millis();
    if !LOG_DIR_READY.swap(true, std::sync::atomic::Ordering::Relaxed) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let line = format!("[{}] {}\n", ts, msg);

    if std::fs::metadata(&path)
        .map(|m| m.len() >= MAX_LOG_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}
