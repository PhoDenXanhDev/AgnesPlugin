use super::{colored, note, ERROR, WAIT};
use crate::graphics::knob_ui::{control, status_text};
use crate::graphics::{self, frame_rate, Group, Row, Status, View};

pub(super) fn show(ui: &mut egui::Ui) {
    let view = graphics::view();

    ui.strong("Frame rate");
    ui.horizontal(|ui| {
        let current = frame_rate::wanted();
        for (fps, name) in frame_rate::CHOICES {
            if ui.selectable_label(current == fps, name).clicked() {
                graphics::set_target_fps(fps);
            }
        }
    });
    if frame_rate::failed() {
        colored(ui, "Not available in this game build: the game keeps its own frame rate.", ERROR);
    }
    if let Some(fps) = view.fps {
        ui.label(format!("Now: {fps:.0} FPS"));
    }
    note(ui, "Rates above 60 need a screen running at 90 or 120 Hz, and use more battery.");

    if let Some(error) = &view.save_error {
        colored(ui, &format!("Could not save the settings: {error}"), ERROR);
    }
    ui.separator();
    models_3d(ui, &view);
    ui.separator();
    ui.strong("Quality");
    note(ui, "Tick a setting to change it. Untick it to give it back to the game.");
    if ui
        .add_enabled(view.rows.iter().any(|r| r.wanted.is_some()), egui::Button::new("Reset all"))
        .clicked()
    {
        graphics::reset_all();
    }
    for group in Group::ALL {
        let rows: Vec<&Row> = view.rows.iter().filter(|r| r.knob.group == group && r.knob.exists()).collect();
        if rows.is_empty() {
            continue;
        }
        egui::CollapsingHeader::new(group.title())
            .default_open(rows.iter().any(|r| r.wanted.is_some()))
            .show(ui, |ui| {
                for row in rows {
                    knob(ui, row);
                }
            });
    }
}

fn models_3d(ui: &mut egui::Ui, view: &View) {
    ui.strong("3D");
    let mut off = view.low_render;
    let mut portraits = view.keep_portraits;
    let mut changed = ui.checkbox(&mut off, "Turn off 3D cameras").changed();
    note(ui, "Hides characters, home, races, lives and stories, and keeps the UI. The game keeps running.");
    if view.low_render {
        colored(ui, &format!("{} camera(s) turned off", view.hidden_cameras), WAIT);
    }
    ui.add_enabled_ui(view.low_render, |ui| {
        changed |= ui.checkbox(&mut portraits, "Keep portraits").changed();
        note(ui, "Keeps the small round character portraits shown inside the UI. Needs the 3D cameras turned off.");
    });
    if changed {
        graphics::set_low_render(off, portraits);
    }

    let mut hollow = view.hollow_models;
    if ui.checkbox(&mut hollow, "Hollow 3D models").changed() {
        graphics::set_hollow_models(hollow);
    }
    note(ui, "Hides the characters and stops their face, shadow, hair and cloth work. With the 3D cameras on, the scenery stays, and a new character can show for up to half a second.");
    if view.hollow_paused {
        colored(ui, "Paused: first person is on", WAIT);
    } else if view.hollow_models {
        colored(ui, &format!("{} model(s) hollowed", view.hollowed), WAIT);
    }

    let mut skip = view.skip_textures;
    if ui.checkbox(&mut skip, "Skip character textures").changed() {
        graphics::set_skip_textures(skip);
    }
    note(ui, "Uses a plain white texture instead of loading the real ones, which saves memory. Starts at the next scene change.");
    if view.skip_textures && !view.low_render && (!view.hollow_models || view.hollow_paused) {
        colored(ui, "Characters on screen have white bodies and tails with this on", WAIT);
    }
    if view.skip_textures != view.textures_effective {
        colored(ui, "Waiting for the next scene change", WAIT);
    } else if view.textures_effective {
        colored(ui, &format!("{} texture(s) skipped", view.textures_skipped), WAIT);
    }
}

fn knob(ui: &mut egui::Ui, row: &Row) {
    let knob = row.knob;
    let usable = !matches!(row.status, Status::Locked | Status::Missing);
    let mut on = row.wanted.is_some();
    if ui.add_enabled(usable, egui::Checkbox::new(&mut on, knob.label)).changed() {
        let start = row.current.filter(|c| knob.accepts(*c)).unwrap_or(knob.default);
        graphics::set_override(knob.id, on.then_some(start));
    }
    if row.wanted.is_some() {
        if let Some(value) = control(ui, knob, row.wanted) {
            graphics::set_override(knob.id, Some(value));
        }
    }
    note(ui, knob.hint);
    match row.status {
        Status::Unknown | Status::Game | Status::Applied => {}
        Status::Failed => colored(ui, &status_text(row), ERROR),
        _ => colored(ui, &status_text(row), WAIT),
    }
    ui.add_space(4.0);
}
