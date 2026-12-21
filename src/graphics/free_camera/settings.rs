//! Saved camera settings: the `camera` section of config.json.

use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CommonSettings {
    pub(crate) fov: Option<f32>,
    pub(crate) auto_in_race: bool,
}

impl Default for CommonSettings {
    fn default() -> Self {
        Self { fov: None, auto_in_race: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FreeSettings {
    pub(crate) move_speed: f32,
    pub(crate) turn_speed: f32,
    pub(crate) fast_multiplier: f32,
}

impl Default for FreeSettings {
    fn default() -> Self {
        Self { move_speed: 2.0, turn_speed: 90.0, fast_multiplier: 4.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FirstPersonSettings {
    pub(crate) in_every_race: bool,
    pub(crate) hide_head: bool,
    pub(crate) face_offset: f32,
    pub(crate) head_offset: Vec3,
    pub(crate) flip: bool,
    pub(crate) turn_speed: f32,
}

impl Default for FirstPersonSettings {
    fn default() -> Self {
        Self { in_every_race: false, hide_head: true, face_offset: 0.12, head_offset: Vec3::default(), flip: false, turn_speed: 90.0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CameraSettings {
    pub(crate) common: CommonSettings,
    pub(crate) free: FreeSettings,
    pub(crate) first_person: FirstPersonSettings,
}

impl CameraSettings {
    pub(crate) fn parse(section: &serde_json::Value) -> (Self, bool) {
        let obj = section.as_object();
        let nested = obj.is_some_and(|o| ["common", "free", "first_person"].iter().any(|k| o.contains_key(*k)));
        if !nested && obj.is_some_and(|o| !o.is_empty()) {
            if let Ok(flat) = serde_json::from_value::<FlatSettings>(section.clone()) {
                debug_log("[freecam] old camera section: converting to common / free / first_person");
                let mut s = Self::default();
                s.common.auto_in_race = flat.auto_in_race;
                s.free.move_speed = flat.move_speed;
                s.free.turn_speed = flat.look_speed;
                s.first_person.in_every_race = flat.race_first_person;
                s.first_person.hide_head = flat.hide_head;
                s.first_person.face_offset = flat.face_offset;
                s.first_person.flip = flat.flip;
                return (s, false);
            }
        }
        let Ok(parsed) = serde_json::from_value::<Self>(section.clone()) else {
            if obj.is_some_and(|o| !o.is_empty()) {
                debug_log("[freecam] invalid camera section in config.json: using defaults");
            }
            return (Self::default(), false);
        };
        let complete = serde_json::to_value(&parsed).is_ok_and(|want| has_all_keys(&want, section));
        (parsed, complete)
    }

    pub(super) fn current() -> Self {
        let (move_speed, turn_speed) = speeds();
        Self {
            common: CommonSettings { fov: saved_fov(), auto_in_race: auto_in_race() },
            free: FreeSettings { move_speed, turn_speed, fast_multiplier: fast_multiplier() },
            first_person: FirstPersonSettings {
                in_every_race: race_first_person(),
                hide_head: hide_head(),
                face_offset: face_offset(),
                head_offset: head_offset(),
                flip: flip(),
                turn_speed: fp_turn_speed(),
            },
        }
    }

    pub(super) fn apply(&self) {
        let num = |v: f32, d: f32| if v.is_finite() { v } else { d };
        let (c, fr, fp) = (&self.common, &self.free, &self.first_person);
        FOV_SAVED.store(c.fov.filter(|v| v.is_finite()).map_or(0, |v| v.clamp(FOV_MIN, FOV_MAX).to_bits()), Ordering::Relaxed);
        AUTO_IN_RACE.store(c.auto_in_race, Ordering::Relaxed);
        set_speeds(num(fr.move_speed, 2.0), num(fr.turn_speed, 90.0));
        set_fast_multiplier(num(fr.fast_multiplier, 4.0));
        RACE_FIRST_PERSON.store(fp.in_every_race, Ordering::Relaxed);
        HIDE_HEAD.store(fp.hide_head, Ordering::Relaxed);
        set_face_offset(num(fp.face_offset, 0.12));
        set_head_offset(Vec3::new(num(fp.head_offset.x, 0.0), num(fp.head_offset.y, 0.0), num(fp.head_offset.z, 0.0)));
        FLIP.store(fp.flip, Ordering::Relaxed);
        set_fp_turn_speed(num(fp.turn_speed, 90.0));
    }
}

#[derive(Deserialize)]
#[serde(default)]
pub(super) struct FlatSettings {
    pub(super) race_first_person: bool,
    pub(super) auto_in_race: bool,
    pub(super) hide_head: bool,
    pub(super) face_offset: f32,
    pub(super) flip: bool,
    pub(super) move_speed: f32,
    pub(super) look_speed: f32,
}

impl Default for FlatSettings {
    fn default() -> Self {
        let d = CameraSettings::default();
        Self {
            race_first_person: d.first_person.in_every_race,
            auto_in_race: d.common.auto_in_race,
            hide_head: d.first_person.hide_head,
            face_offset: d.first_person.face_offset,
            flip: d.first_person.flip,
            move_speed: d.free.move_speed,
            look_speed: d.free.turn_speed,
        }
    }
}

pub(super) fn has_all_keys(want: &serde_json::Value, have: &serde_json::Value) -> bool {
    match want.as_object() {
        Some(w) => have
            .as_object()
            .is_some_and(|h| w.iter().all(|(k, v)| h.get(k).is_some_and(|hv| has_all_keys(v, hv)))),
        None => true,
    }
}

pub(crate) fn load_settings() {
    let section = crate::config::get().config.camera.clone();
    let (settings, complete) = CameraSettings::parse(&section);
    settings.apply();
    debug_log(&format!(
        "[freecam] settings: fov={:?} auto_in_race={} in_every_race={} hide_head={}",
        settings.common.fov, settings.common.auto_in_race, settings.first_person.in_every_race, settings.first_person.hide_head
    ));
    if !complete {
        save_settings();
    }
}

pub(crate) fn save_settings() {
    SAVE_PENDING.store(false, Ordering::Relaxed);
    let result = serde_json::to_value(CameraSettings::current())
        .map_err(|e| e.to_string())
        .and_then(|v| crate::config::update_section("camera", v));
    match &result {
        Ok(()) => debug_log("[freecam] settings saved"),
        Err(e) => debug_log(&format!("[freecam] save settings FAILED: {e}")),
    }
    *SAVE_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = result.err();
}

pub(super) fn request_save() {
    SAVE_PENDING.store(true, Ordering::Relaxed);
}

pub(crate) fn save_if_pending() {
    if SAVE_PENDING.load(Ordering::Relaxed) {
        save_settings();
    }
}
