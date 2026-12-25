use std::ffi::{c_char, CString};
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;

pub(crate) fn write_snapshot(_api: &Api, snapshot: &Snapshot) {
    let mut root = serde_json::Map::new();
    let trainee_data = match serde_json::to_value(snapshot) {
        Ok(v) => v,
        Err(e) => {
            debug_log(&format!("serialize trainee_data FAILED: {}", e));
            return;
        }
    };
    root.insert("trainee_data".to_owned(), trainee_data);
    super::perf::queue_json_write(
        training_path(),
        serde_json::Value::Object(root),
        "trainee_data",
    );
}

pub(crate) fn ensure_training_file() {
    let path = training_path();
    let existing = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let trainee_data = match existing {
        Some(serde_json::Value::Object(mut obj)) => {
            obj.remove("trainee_data").unwrap_or_else(|| {
                if obj.contains_key("character") || obj.contains_key("career") {
                    obj.remove("umamusume_vfs");
                    serde_json::Value::Object(obj)
                } else {
                    serde_json::json!({})
                }
            })
        }
        _ => serde_json::json!({}),
    };
    write_json_file(
        &path,
        serde_json::json!({ "trainee_data": trainee_data }),
        "trainee_data",
    );
}

pub(crate) fn write_vfs(vfs: &UmamusumeVfs) {
    let value = match serde_json::to_value(vfs) {
        Ok(v) => v,
        Err(e) => {
            debug_log(&format!("serialize umamusume_vfs FAILED: {}", e));
            return;
        }
    };
    super::perf::queue_json_write(vfs_path(), value, "uma_vfs");
}

pub(crate) fn write_json_file(
    path: &std::path::Path,
    value: serde_json::Value,
    label: &str,
) -> bool {
    write_json_file_sync(path, &value, label).is_some()
}

pub(crate) fn write_json_file_sync(
    path: &std::path::Path,
    value: &serde_json::Value,
    label: &str,
) -> Option<usize> {
    if let Some(parent) = path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            debug_log(&format!(
                "create directory for {} FAILED: {} -> {}",
                label,
                parent.display(),
                error,
            ));
            return None;
        }
    }
    let json = match serde_json::to_string_pretty(value) {
        Ok(v) => v,
        Err(error) => {
            debug_log(&format!("serialize {label} FAILED: {error}"));
            return None;
        }
    };
    if let Err(error) = std::fs::write(path, &json) {
        debug_log(&format!(
            "write {} FAILED: {} -> {}",
            label,
            path.display(),
            error,
        ));
        return None;
    }
    Some(json.len())
}

#[cfg(not(target_os = "android"))]
pub(crate) fn output_path(file_name: &str) -> std::path::PathBuf {
    if let Ok(userprofile) = std::env::var("USERPROFILE") {
        std::path::Path::new(&userprofile)
            .join("Documents")
            .join("AgnesPlugin")
            .join(file_name)
    } else {
        std::path::PathBuf::from(file_name)
    }
}

#[cfg(target_os = "android")]
pub(crate) fn output_path(file_name: &str) -> std::path::PathBuf {
    crate::host::plugin_dir().join(file_name)
}

pub(crate) fn training_path() -> std::path::PathBuf {
    output_path("training.json")
}

pub(crate) fn vfs_path() -> std::path::PathBuf {
    output_path("uma_vfs.json")
}

pub(crate) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) unsafe fn log_msg(api: &Api, msg: &str) {
    (api.log)(3, c_str("AgnesPlugin"), c_str(msg));
}

pub(crate) fn c_str(s: &str) -> *const c_char {
    CString::new(s).unwrap().into_raw()
}
