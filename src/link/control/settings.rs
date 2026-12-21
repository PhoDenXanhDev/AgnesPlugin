//! Control connection settings (`control.json`, `device.json`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

const DEVICE_PATH: &str = "/ws/device";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ControlSettings {
    pub enabled: bool,
    pub url: String,
    pub pair_code: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DeviceIdentity {
    pub url: String,
    pub device_id: String,
    pub device_token: String,
    pub steam_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub url: String,

    pub pair_code: Option<String>,
}

fn control_path() -> std::path::PathBuf {
    crate::telemetry::output_path("control.json")
}

fn device_path() -> std::path::PathBuf {
    crate::telemetry::output_path("device.json")
}

pub(crate) fn load_settings() -> ControlSettings {
    let path = control_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => {
            let template = ControlSettings::default();
            let _ = std::fs::write(
                &path,
                serde_json::to_string_pretty(&template).unwrap_or_default(),
            );
            template
        }
    }
}

pub(crate) fn settings_mtime() -> Option<std::time::SystemTime> {
    std::fs::metadata(control_path())
        .and_then(|m| m.modified())
        .ok()
}

pub(crate) fn clear_pair_code() {
    let _ = update_settings(None, None, Some(""));
}

pub(crate) fn peek_settings() -> Option<ControlSettings> {
    let text = std::fs::read_to_string(control_path()).ok()?;
    serde_json::from_str(&text).ok()
}

pub(crate) fn update_settings(
    enabled: Option<bool>,
    url: Option<&str>,
    pair_code: Option<&str>,
) -> Result<(), String> {
    update_settings_at(&control_path(), enabled, url, pair_code)
}

fn update_settings_at(
    path: &std::path::Path,
    enabled: Option<bool>,
    url: Option<&str>,
    pair_code: Option<&str>,
) -> Result<(), String> {
    let mut value = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object)
            .ok_or("control.json is not a JSON object")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            serde_json::to_value(ControlSettings::default()).map_err(|e| e.to_string())?
        }
        Err(e) => return Err(format!("cannot read control.json: {e}")),
    };
    let obj = value.as_object_mut().expect("checked above");
    if let Some(enabled) = enabled {
        obj.insert("enabled".into(), Value::Bool(enabled));
    }
    if let Some(url) = url {
        obj.insert("url".into(), Value::String(url.to_owned()));
    }
    if let Some(code) = pair_code {
        obj.insert("pair_code".into(), Value::String(code.to_owned()));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot write control.json: {e}"))?;
    }
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("cannot write control.json: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot write control.json: {e}"))
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn bare_host(addr: &str) -> &str {
    if let Some(rest) = addr.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    addr.split(['/', ':', '?', '#']).next().unwrap_or("")
}

pub(crate) fn parse_link(input: &str) -> Result<Link, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Paste the link from AgnesControl first.".into());
    }
    let (addr, code) = match input.rsplit_once('@') {
        Some((addr, code)) => (addr.trim(), Some(code)),
        None => (input, None),
    };
    let pair_code = match code {
        None => None,
        Some(code) => {
            let code: String = code
                .chars()
                .filter(|c| !c.is_whitespace() && *c != '-')
                .collect::<String>()
                .to_ascii_uppercase();
            if code.len() < 4 || code.len() > 32 || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err("The pair code after @ looks wrong: copy it again from AgnesControl.".into());
            }
            Some(code)
        }
    };
    let (scheme, rest) = match addr.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => {
            let scheme = if is_loopback(bare_host(addr)) { "ws" } else { "wss" };
            (scheme.to_owned(), addr)
        }
    };
    if bare_host(rest).is_empty() {
        return Err("The link has no server address before @.".into());
    }
    let rest = if rest.trim_start_matches('[').contains('/') {
        rest.to_owned()
    } else {
        format!("{rest}{DEVICE_PATH}")
    };
    let url = format!("{scheme}://{rest}");
    check_url(&url)?;
    Ok(Link { url, pair_code })
}

pub(crate) fn load_device() -> Option<DeviceIdentity> {
    let text = std::fs::read_to_string(device_path()).ok()?;
    let id: DeviceIdentity = serde_json::from_str(&text).ok()?;
    (!id.device_token.is_empty()).then_some(id)
}

pub(crate) fn save_device(id: &DeviceIdentity) -> std::io::Result<()> {
    std::fs::write(
        device_path(),
        serde_json::to_string_pretty(id).unwrap_or_default(),
    )
}

pub(crate) fn forget_device() {
    let _ = std::fs::remove_file(device_path());
}

pub(crate) fn check_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if let Some(rest) = url.strip_prefix("wss://") {
        return if rest.is_empty() {
            Err("the url has no host".into())
        } else {
            Ok(())
        };
    }
    if let Some(rest) = url.strip_prefix("ws://") {
        let host = rest.split(['/', ':']).next().unwrap_or("");
        let host = if rest.starts_with('[') {
            rest.split(']').next().unwrap_or("").trim_start_matches('[')
        } else {
            host
        };
        return if matches!(host, "localhost" | "127.0.0.1" | "::1") {
            Ok(())
        } else {
            Err("ws:// (not encrypted) is only allowed for localhost; a real server needs wss://".into())
        };
    }
    Err("the url must start with wss:// (or ws:// for localhost)".into())
}

#[cfg(test)]
mod tests;
