//! Reads Hachimi's `config.json` (never writes) to see which settings Hachimi controls.

use serde_json::Value as Json;

const HOTKEY_KEYS: [&str; 4] = ["menu_open_key", "hide_ingame_ui_hotkey_bind", "race_stat_hud_toggle_key", "race_playback_key"];

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HachimiGraphics {
    pub(crate) found: bool,

    pub(crate) msaa: String,

    pub(crate) render_scale: f32,

    pub(crate) aniso_level: String,

    pub(crate) graphics_quality: String,
    pub(crate) target_fps: Option<i64>,
    pub(crate) target_fps_unfocused: Option<i64>,
    pub(crate) vsync_count: Option<i64>,

    pub(crate) free_camera_enabled: bool,

    pub(crate) hotkeys: Vec<(String, u16)>,
}

impl HachimiGraphics {
    pub(crate) fn missing() -> Self {
        Self {
            found: false,
            msaa: "Disabled".to_owned(),
            render_scale: 1.0,
            aniso_level: "Default".to_owned(),
            graphics_quality: "Default".to_owned(),
            ..Default::default()
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let json: Json = serde_json::from_str(text).ok()?;
        let text_or = |key: &str, default: &str| {
            json.get(key)
                .and_then(Json::as_str)
                .unwrap_or(default)
                .to_owned()
        };
        Some(Self {
            found: true,
            msaa: text_or("msaa", "Disabled"),
            render_scale: json
                .get("render_scale")
                .and_then(Json::as_f64)
                .map_or(1.0, |v| v as f32),
            aniso_level: text_or("aniso_level", "Default"),
            graphics_quality: text_or("graphics_quality", "Default"),
            target_fps: json.get("target_fps").and_then(Json::as_i64),
            target_fps_unfocused: json.get("target_fps_unfocused").and_then(Json::as_i64),
            vsync_count: json.get("vsync_count").and_then(Json::as_i64),
            free_camera_enabled: json
                .get("free_camera")
                .and_then(|f| f.get("enabled"))
                .and_then(Json::as_bool)
                .unwrap_or(false),
            hotkeys: HOTKEY_KEYS
                .iter()
                .filter_map(|k| {
                    let v = json.get(*k)?.as_u64()?;
                    (v > 0 && v < 256).then(|| ((*k).to_owned(), v as u16))
                })
                .collect(),
        })
    }

    pub(crate) fn lock_reason(&self, knob_id: &str) -> Option<String> {
        match knob_id {
            "urp_msaa" | "game_msaa" if self.msaa != "Disabled" => Some(format!(
                "Hachimi msaa = {}",
                self.msaa.trim_start_matches('_')
            )),
            "resolution_3d" if (self.render_scale - 1.0).abs() > f32::EPSILON => {
                Some(format!("Hachimi render_scale = {}", self.render_scale))
            }
            "anisotropic" if self.aniso_level != "Default" => Some(format!(
                "Hachimi aniso_level = {}",
                self.aniso_level.trim_start_matches('_')
            )),
            _ => None,
        }
    }

    pub(crate) fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.graphics_quality != "Default" {
            notes.push(format!(
                "Hachimi graphics_quality = {}: the game preset changes with it, the plugin re-applies its values.",
                self.graphics_quality
            ));
        }
        notes
    }
}

pub(crate) fn config_path() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("hachimi").join("config.json"))
}

#[cfg(test)]
mod tests;
