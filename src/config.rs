#[cfg(feature = "debug-api")]
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::telemetry::{debug_log, output_path, write_json_file};

const FILE_NAME: &str = "config.json";
const RELOAD_INTERVAL: Duration = Duration::from_secs(1);
const LEGACY_SECTIONS: [(&str, &str); 1] = [("graphics", "graphics.json")];

static STORE: Mutex<Option<Store>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceMode {
    Disable,

    Pause,

    Enable,
}

impl TraceMode {
    pub fn as_str(self) -> &'static str {
        match self {
            TraceMode::Disable => "disable",
            TraceMode::Pause => "pause",
            TraceMode::Enable => "enable",
        }
    }
}

impl Serialize for TraceMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for TraceMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        match text.trim().to_ascii_lowercase().as_str() {
            "disable" => Ok(TraceMode::Disable),
            "pause" => Ok(TraceMode::Pause),
            "enable" => Ok(TraceMode::Enable),
            other => Err(serde::de::Error::custom(format!(
                "transport_trace must be \"disable\", \"pause\" or \"enable\" (got \"{other}\")"
            ))),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub backend: bool,

    pub bind_port: u16,
    pub transport_trace: TraceMode,

    pub graphics: serde_json::Value,

    pub camera: serde_json::Value,

    #[cfg(windows)]
    pub title_video: serde_json::Value,

    #[cfg(windows)]
    pub skins: serde_json::Value,

    #[cfg(target_os = "android")]
    pub overlay: serde_json::Value,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            backend: true,
            bind_port: 2016,
            transport_trace: TraceMode::Enable,
            graphics: serde_json::Value::Object(Default::default()),
            camera: serde_json::Value::Object(Default::default()),
            #[cfg(windows)]
            title_video: serde_json::Value::Object(Default::default()),
            #[cfg(windows)]
            skins: serde_json::Value::Object(Default::default()),
            #[cfg(target_os = "android")]
            overlay: serde_json::Value::Object(Default::default()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Loaded {
    #[cfg_attr(not(feature = "debug-api"), allow(dead_code))]
    pub config: Config,

    pub warnings: Vec<String>,
}

impl Loaded {
    pub fn from_config(config: Config) -> Self {
        Self {
            config,
            warnings: Vec::new(),
        }
    }

    #[cfg(feature = "debug-api")]
    pub fn bind_addr(&self) -> (IpAddr, u16) {
        (IpAddr::V4(Ipv4Addr::LOCALHOST), self.config.bind_port)
    }
}

struct Store {
    path: PathBuf,
    current: Arc<Loaded>,
    modified: Option<SystemTime>,
    checked: Instant,
}

impl Store {
    fn open(path: PathBuf, now: Instant) -> Self {
        let mut store = Store {
            path,
            current: Arc::new(Loaded::from_config(Config::default())),
            modified: None,
            checked: now,
        };
        if !store.path.exists() {
            match serde_json::to_value(Config::default()) {
                Ok(value) => {
                    if write_json_file(&store.path, value, "config.json") {
                        debug_log(&format!("[config] created {}", store.path.display()));
                    }
                }
                Err(error) => debug_log(&format!("[config] could not create the default file: {error}")),
            }
        }
        match absorb_legacy(&store.path) {
            Ok(done) if !done.is_empty() => {
                debug_log(&format!("[config] merged {} into {}", done.join(", "), store.path.display()))
            }
            Ok(_) => {}
            Err(error) => debug_log(&format!("[config] could not merge the old file: {error}")),
        }
        match migrate(&store.path) {
            Ok(true) => debug_log(&format!(
                "[config] upgraded {} to the new schema (original: {})",
                store.path.display(),
                backup_path(&store.path).display()
            )),
            Ok(false) => {}
            Err(error) => debug_log(&format!("[config] could not upgrade the schema: {error}")),
        }
        store.reload(true, now);
        store
    }

    fn reload(&mut self, force: bool, now: Instant) {
        if !force && now.duration_since(self.checked) < RELOAD_INTERVAL {
            return;
        }
        self.checked = now;
        let Ok(modified) = std::fs::metadata(&self.path).and_then(|meta| meta.modified()) else {
            return;
        };
        if self.modified == Some(modified) {
            return;
        }
        self.modified = Some(modified);
        match read_config(&self.path) {
            Ok(config) => {
                let loaded = Loaded::from_config(config);
                for warning in &loaded.warnings {
                    debug_log(&format!("[config] {warning}"));
                }
                debug_log(&format!("[config] loaded {}", self.path.display()));
                self.current = Arc::new(loaded);
            }
            Err(error) => debug_log(&format!(
                "[config] could not read {}: {error}. Keeping the current settings.",
                self.path.display()
            )),
        }
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".bak");
    path.with_file_name(name)
}

fn migrate(path: &Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let raw: serde_json::Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let config: Config = serde_json::from_value(raw.clone()).map_err(|error| error.to_string())?;
    let canonical = serde_json::to_value(&config).map_err(|error| error.to_string())?;
    let (Some(raw_map), Some(canonical_map)) = (raw.as_object(), canonical.as_object()) else {
        return Err("config.json must be a JSON object".to_string());
    };
    if raw_map.keys().eq(canonical_map.keys()) {
        return Ok(false);
    }
    std::fs::copy(path, backup_path(path))
        .map_err(|error| format!("backup failed: {error}"))?;
    if !write_json_file(path, canonical, "config.json") {
        return Err("could not write config.json".to_string());
    }
    Ok(true)
}

fn absorb_legacy(path: &Path) -> Result<Vec<&'static str>, String> {
    let mut raw = read_raw(path)?;
    let mut done = Vec::new();
    for (section, file) in LEGACY_SECTIONS {
        let legacy = path.with_file_name(file);
        let has = raw.get(section).and_then(|v| v.as_object()).is_some_and(|o| !o.is_empty());
        if has || !legacy.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&legacy).map_err(|e| format!("{file}: {e}"))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let Ok(serde_json::Value::Object(mut value)) = serde_json::from_str::<serde_json::Value>(text) else {
            debug_log(&format!("[config] {file} is invalid: skipped, not copied"));
            continue;
        };
        value.remove("version");
        raw.as_object_mut().ok_or("config.json must be a JSON object")?.insert(section.to_owned(), value.into());
        done.push(section);
    }
    if done.is_empty() {
        return Ok(done);
    }
    write_atomic(path, &raw)?;
    for (section, file) in LEGACY_SECTIONS {
        if done.contains(&section) {
            let legacy = path.with_file_name(file);
            let mut renamed = legacy.as_os_str().to_os_string();
            renamed.push(".migrated");
            let _ = std::fs::rename(&legacy, PathBuf::from(renamed));
        }
    }
    Ok(done)
}

fn read_raw(path: &Path) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let raw: serde_json::Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if !raw.is_object() {
        return Err("config.json must be a JSON object".to_string());
    }
    Ok(raw)
}

pub(crate) fn write_atomic(path: &Path, json: &serde_json::Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(json).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn write_section(path: &Path, section: &str, value: serde_json::Value) -> Result<(), String> {
    let mut raw = if path.exists() {
        read_raw(path).map_err(|e| format!("config.json is invalid ({e}): settings not saved"))?
    } else {
        serde_json::to_value(Config::default()).map_err(|e| e.to_string())?
    };
    raw.as_object_mut().ok_or("config.json is not a JSON object")?.insert(section.to_owned(), value);
    write_atomic(path, &raw)
}

fn read_config(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;

    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).map_err(|error| error.to_string())
}

pub fn get() -> Arc<Loaded> {
    let mut guard = STORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    let store = guard.get_or_insert_with(|| Store::open(output_path(FILE_NAME), now));
    store.reload(false, now);
    store.current.clone()
}

pub(crate) fn update_section(section: &str, value: serde_json::Value) -> Result<(), String> {
    let mut guard = STORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    let store = guard.get_or_insert_with(|| Store::open(output_path(FILE_NAME), now));
    write_section(&store.path, section, value)?;
    store.reload(true, now);
    Ok(())
}

pub fn init() -> Arc<Loaded> {
    get()
}

#[cfg(test)]
mod tests;
