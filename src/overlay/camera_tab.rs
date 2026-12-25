use crate::graphics::{self, free_camera};

use super::panel::Level;

pub(super) fn show(ui: &mut egui::Ui) {
    if free_camera::blocked_by_hachimi() {
        let text = "Hachimi's free camera is on. Using both can conflict, so the plugin's free camera has been turned off. \
                    Turn off Free Camera in Hachimi's settings to use this tab.";
        ui.add(egui::Label::new(egui::RichText::new(text).color(Level::Error.color())).wrap());
        return;
    }
    let view = graphics::view();
    let mut on = free_camera::wanted();
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut on, "Free camera (F8)")
            .on_hover_text(
                "Take over the 3D camera on any screen (Home, Career, Race, Live, Story…). \
                 The game's own camera moves, camera switches and zoom are ignored while it is on. \
                 Turning it off puts every camera back where the game had it.",
            )
            .changed()
        {
            free_camera::set_wanted(on);
        }
        let (text, level) = if !free_camera::wanted() {
            ("Off".to_owned(), Level::Off)
        } else if free_camera::blocked_by_low_render() {
            ("Low render mode is on: the 3D cameras are turned off, nothing to move.".to_owned(), Level::Wait)
        } else if !free_camera::hooked() {
            ("Starting… (needs the game running a 3D scene)".to_owned(), Level::Wait)
        } else {
{
                let blocked = free_camera::multi_blocked();
                let extra = if blocked > 0 { ", race split view blocked" } else { "" };
                (format!("Controlling {} camera(s){extra}", free_camera::controlled()), Level::Ok)
            }
        };
        ui.label(egui::RichText::new(text).color(level.color()));
    });

    ui.horizontal(|ui| {
        ui.label("Mode (F):");
        let mut mode = free_camera::mode();
        let a = ui.selectable_value(&mut mode, free_camera::Mode::Free, "Free").changed();
        let available = free_camera::first_person_available();
        let b = ui
            .add_enabled_ui(available, |ui| ui.selectable_value(&mut mode, free_camera::Mode::FirstPerson, "First person"))
            .inner
            .on_hover_text("Camera sits between the eyes of a character and follows the head. [ / ] picks the character.")
            .on_disabled_hover_text("First person: race only (during the race itself).")
            .changed();
        if !available {
            ui.label(egui::RichText::new("First person: race only").weak());
        }
        if a || b {
            free_camera::set_mode(mode);
        }
    });

    ui.separator();
    ui.label(egui::RichText::new("Common").strong());
    ui.horizontal(|ui| {
        let saved = free_camera::saved_fov();
        let mut fov = free_camera::fov().or(saved).unwrap_or(60.0);
        let r = ui
            .add(egui::Slider::new(&mut fov, 5.0..=120.0).text("Field of view (°)"))
            .on_hover_text("Q / E also change it. Kept for every screen until you pick the game's own field of view.");
        if r.changed() {
            free_camera::set_fov(fov);
        }
        save_when_released(&r);
        if saved.is_some() {
            if ui.button("Use game FOV").on_hover_text("Follow each camera's own field of view again.").clicked() {
                free_camera::use_game_fov();
            }
        } else {
            ui.label(egui::RichText::new("(game)").weak());
        }
    });
    let mut auto = free_camera::auto_in_race();
    if ui
        .checkbox(&mut auto, "Turn on automatically in races")
        .on_hover_text("Free camera turns on when a race starts and off when it ends. Turning it on or off by hand keeps your choice.")
        .changed()
    {
        free_camera::set_auto_in_race(auto);
    }

    ui.separator();
    ui.label(egui::RichText::new("Free camera").strong());
    let (mut move_speed, mut look_speed) = free_camera::speeds();
    let a = ui.add(egui::Slider::new(&mut move_speed, 0.1..=20.0).logarithmic(true).text("Move speed (units/s)"));
    let b = ui.add(egui::Slider::new(&mut look_speed, 10.0..=360.0).text("Turn speed (°/s)"));
    if a.changed() || b.changed() {
        free_camera::set_speeds(move_speed, look_speed);
    }
    save_when_released(&a);
    save_when_released(&b);
    let mut fast = free_camera::fast_multiplier();
    let r = ui.add(egui::Slider::new(&mut fast, 1.0..=10.0).text("Shift speed (×)"));
    if r.changed() {
        free_camera::set_fast_multiplier(fast);
    }
    save_when_released(&r);

    ui.separator();
    ui.label(egui::RichText::new("First person").strong());
    if free_camera::mode() == free_camera::Mode::FirstPerson {
        let target = free_camera::target_label();
        ui.label(if target.is_empty() { "Character: none found on this screen".to_owned() } else { format!("Character: {target}") });
    }
    let mut race_fp = free_camera::race_first_person();
    if ui
        .checkbox(&mut race_fp, "First person in every race")
        .on_hover_text("When a race starts with the free camera on, switch to First person. F still switches back during the race.")
        .changed()
    {
        free_camera::set_race_first_person(race_fp);
    }
    ui.horizontal(|ui| {
        let mut hide = free_camera::hide_head();
        if ui
            .checkbox(&mut hide, "Hide own head")
            .on_hover_text("Hide the character's own hair and face so they do not block the view.")
            .changed()
        {
            free_camera::set_hide_head(hide);
        }
        let mut flip = free_camera::flip();
        if ui.checkbox(&mut flip, "Flip view").on_hover_text("Use when the view faces backwards.").changed() {
            free_camera::set_flip(flip);
        }
    });
    if !free_camera::hide_head() {
        let mut face = free_camera::face_offset();
        let r = ui
            .add(egui::Slider::new(&mut face, 0.0..=0.5).text("Face offset"))
            .on_hover_text("Moves the camera in front of the face. Raise it if hair or face shows at the edge.");
        if r.changed() {
            free_camera::set_face_offset(face);
        }
        save_when_released(&r);
    }
    let mut offset = free_camera::head_offset();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Eye offset:").on_hover_text("Shift from the eyes along the head. W/A/S/D and Space/Ctrl also nudge it in First person.");
        for (v, name) in [(&mut offset.x, "Right"), (&mut offset.y, "Up"), (&mut offset.z, "Forward")] {
            let r = ui.add(egui::DragValue::new(v).speed(0.005).range(-1.0..=1.0).prefix(format!("{name} ")));
            changed |= r.changed();
            save_when_released(&r);
        }
        if ui.button("Reset").clicked() {
            offset = free_camera::Vec3::default();
            changed = true;
            free_camera::set_head_offset(offset);
            free_camera::save_settings();
        }
    });
    if changed {
        free_camera::set_head_offset(offset);
    }
    let mut fp_turn = free_camera::fp_turn_speed();
    let r = ui.add(egui::Slider::new(&mut fp_turn, 10.0..=360.0).text("Look-around speed (°/s)"));
    if r.changed() {
        free_camera::set_fp_turn_speed(fp_turn);
    }
    save_when_released(&r);

    ui.separator();
    ui.label(egui::RichText::new("All settings are saved to config.json.").weak());
    if let Some(error) = free_camera::save_error() {
        ui.label(egui::RichText::new(format!("Could not save config.json: {error}")).color(Level::Error.color()));
    }

    ui.separator();
    egui::Grid::new("free_camera_keys").num_columns(2).striped(true).show(ui, |ui| {
        for (keys, what) in [
            ("W / S", "Forward / back (First person: small nudge)"),
            ("A / D", "Left / right (First person: small nudge)"),
            ("Space / Ctrl", "Up / down (First person: small nudge)"),
            ("Arrow keys", "Turn left / right, look up / down"),
            ("Q / E", "Zoom out / in (field of view)"),
            ("Shift (hold)", "Faster (Shift speed)"),
            ("F", "Free / First person"),
            ("[ / ]", "First person: previous / next character"),
            ("R", "Back to where the camera started; clears the first-person eye offset"),
            ("F8", "Free camera on / off"),
        ] {
            ui.label(egui::RichText::new(keys).strong());
            ui.label(what);
            ui.end_row();
        }
    });
    ui.label(
        egui::RichText::new(
            "Keys work while the game window is focused and no plugin text box is being typed in. \
             The game does not receive these keys while the free camera is on. \
             F8 and key blocking need the plugin overlay to have been opened once this session.",
        )
        .weak(),
    );

    let clashes: Vec<String> = view
        .hachimi
        .hotkeys
        .iter()
        .filter(|(_, vk)| free_camera::is_control_key(*vk) || *vk == free_camera::TOGGLE_KEY)
        .map(|(name, vk)| format!("Hachimi {name} = {}", free_camera::key_name(*vk)))
        .collect();
    if !clashes.is_empty() {
        ui.separator();
        ui.label(
            egui::RichText::new(format!(
                "Key clash: {}. Hachimi handles that key before the plugin; change it in Hachimi settings.",
                clashes.join(", ")
            ))
            .color(Level::Error.color()),
        );
    }
}

fn save_when_released(r: &egui::Response) {
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        free_camera::save_settings();
    }
}
