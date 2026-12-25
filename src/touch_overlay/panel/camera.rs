use super::{colored, note, ERROR, OK, WAIT};
use crate::graphics::free_camera::{self, Vec3};

pub(super) fn show(ui: &mut egui::Ui) {
    let in_race = free_camera::first_person_available();
    let on = free_camera::first_person_on();

    let mut every = free_camera::first_person_in_races();
    if ui.checkbox(&mut every, "First person in every race").changed() {
        free_camera::set_first_person_in_races(every);
    }
    let mut now = on;
    if ui.add_enabled(in_race, egui::Checkbox::new(&mut now, "First person in this race")).changed() {
        free_camera::set_first_person(now);
    }

    if free_camera::blocked_by_low_render() {
        colored(ui, "The 3D cameras are turned off in Graphics: first person cannot run.", WAIT);
    } else if !in_race {
        note(ui, "First person works during a race only. Outside races the camera is never touched.");
    } else if !on {
        ui.label("The game's camera is in use.");
    } else {
        let target = free_camera::target_label();
        if target.is_empty() {
            colored(ui, "Looking for a character...", WAIT);
        } else {
            colored(ui, &format!("Character: {target}"), OK);
        }
    }
    ui.add_enabled_ui(on && in_race, |ui| {
        ui.horizontal(|ui| {
            if ui.button("< Previous").clicked() {
                free_camera::step_character(-1);
            }
            if ui.button("Next >").clicked() {
                free_camera::step_character(1);
            }
        });
    });

    ui.separator();
    ui.strong("View");
    let mut hide = free_camera::hide_head();
    if ui.checkbox(&mut hide, "Hide own head").changed() {
        free_camera::set_hide_head(hide);
    }
    let mut flip = free_camera::flip();
    if ui.checkbox(&mut flip, "Flip view").changed() {
        free_camera::set_flip(flip);
    }
    note(ui, "Use Flip view when the camera faces backwards.");

    let saved = free_camera::saved_fov();
    let mut fov = saved.or(free_camera::fov()).unwrap_or(60.0);
    ui.label(if saved.is_some() { "Field of view" } else { "Field of view (game's own)" });
    if slider(ui, &mut fov, 5.0..=120.0, 0) {
        free_camera::set_fov(fov);
    }

    if !free_camera::hide_head() {
        let mut face = free_camera::face_offset();
        ui.label("Distance in front of the face");
        if slider(ui, &mut face, 0.0..=0.5, 2) {
            free_camera::set_face_offset(face);
        }
    }

    let mut eye = free_camera::head_offset();
    let mut moved = false;
    for (value, name) in [
        (&mut eye.x, "Move right / left"),
        (&mut eye.y, "Move up / down"),
        (&mut eye.z, "Move forward / back"),
    ] {
        ui.label(name);
        moved |= slider(ui, value, -1.0..=1.0, 2);
    }
    if moved {
        free_camera::set_head_offset(eye);
    }

    if ui.button("Reset view").clicked() {
        free_camera::set_head_offset(Vec3::default());
        free_camera::use_game_fov();
    }
    note(ui, "Reset view puts the camera back between the eyes with the game's field of view.");
    if let Some(error) = free_camera::save_error() {
        colored(ui, &format!("Could not save the settings: {error}"), ERROR);
    }
}

fn slider(ui: &mut egui::Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, decimals: usize) -> bool {
    let r = ui.add(egui::Slider::new(value, range).fixed_decimals(decimals));
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        free_camera::request_save();
    }
    r.changed()
}
