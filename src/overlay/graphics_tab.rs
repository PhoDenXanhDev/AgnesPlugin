//! Graphics tab: one row per setting with override, value and status.

use crate::graphics::{self, Control, Group, Knob, Row, Status, Value};

use super::panel::Level;

pub(super) fn show(ui: &mut egui::Ui) {
    graphics::watch();
    let view = graphics::view();

    if let Some(fps) = view.fps {
        ui.label(egui::RichText::new(format!("Game FPS: {fps:.0}")).strong());
    }
    let h = &view.hachimi;
    if h.found {
        let fps = |v: Option<i64>| v.map_or_else(|| "default".to_owned(), |v| v.to_string());
        ui.label(
            egui::RichText::new(format!(
                "Frame rate stays with Hachimi: target_fps {}, unfocused {}, vsync_count {}.",
                fps(h.target_fps),
                fps(h.target_fps_unfocused),
                fps(h.vsync_count),
            ))
            .weak(),
        );
    } else {
        ui.label(egui::RichText::new("Hachimi config.json not found: no row is locked.").weak());
    }
    for note in h.notes() {
        ui.label(egui::RichText::new(note).color(Level::Wait.color()));
    }
    if let Some(error) = &view.save_error {
        ui.label(
            egui::RichText::new(format!("Could not save config.json: {error}"))
                .color(Level::Error.color()),
        );
    }
    let mut low = view.low_when_unfocused;
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut low, "Lowest settings when the game is not focused")
            .on_hover_text(
                "After 3 seconds without focus, every row except Hachimi-locked ones drops to its lowest value. \
                 3D resolution, MSAA and Skip detailed LODs are left alone: changing them rebuilds the 3D image \
                 and can make characters vanish on some screens. \
                 Focus the game again to get your settings back. FPS stays with Hachimi.",
            )
            .changed()
        {
            graphics::set_low_when_unfocused(low);
        }
        if view.low_active {
            ui.label(egui::RichText::new("active now").color(Level::Wait.color()));
        }
    });
    let mut low_render = view.low_render;
    let mut keep_portraits = view.keep_portraits;
    ui.horizontal(|ui| {
        let a = ui
            .checkbox(&mut low_render, "Low render mode (hide 3D)")
            .on_hover_text(
                "Turns off the game's 3D cameras (characters, home, race, live, story) and keeps the UI. \
                 Assets still load and the game keeps running; the GPU just stops drawing 3D. \
                 Untick to turn them back on (within half a second).",
            )
            .changed();
        let b = ui
            .add_enabled(low_render, egui::Checkbox::new(&mut keep_portraits, "Keep portraits"))
            .on_hover_text("Keep the small round character portraits shown inside the UI.")
            .changed();
        if a || b {
            graphics::set_low_render(low_render, keep_portraits);
        }
        if view.low_render {
            ui.label(
                egui::RichText::new(format!("{} camera(s) disabled", view.hidden_cameras))
                    .color(Level::Wait.color()),
            );
        }
    });
    ui.horizontal(|ui| {
        let mut hollow = view.hollow_models;
        if ui
            .add_enabled(view.low_render, egui::Checkbox::new(&mut hollow, "Hollow 3D models"))
            .on_hover_text(
                "Needs Low render mode. Turns off character renderers, face/eye/shadow/effect updates and \
                 hair & cloth physics (CySpring); animators only keep their state machine running. \
                 Sound, race logic and motion timing stay. Untick to give everything back (within half a second).",
            )
            .changed()
        {
            graphics::set_hollow_models(hollow);
        }
        if view.low_render && view.hollow_models {
            ui.label(
                egui::RichText::new(format!("{} model(s) hollowed", view.hollowed)).color(Level::Wait.color()),
            );
        }
    });
    ui.horizontal(|ui| {
        let mut skip = view.skip_textures;
        if ui
            .add_enabled(view.low_render, egui::Checkbox::new(&mut skip, "Skip character textures"))
            .on_hover_text(
                "Needs Low render mode. Character textures (body, tail, bib, wet/dirt, crowd faces) are not loaded; \
                 a plain white texture is used instead. Saves memory and loading. \
                 Applies from the next scene change (e.g. going to Race, Live, Story, Career or back to Title), \
                 so characters in one scene never mix.",
            )
            .changed()
        {
            graphics::set_skip_textures(skip);
        }
        let wanted = view.low_render && view.skip_textures;
        if wanted != view.textures_effective {
            ui.label(egui::RichText::new("pending: next scene change").color(Level::Wait.color()));
        } else if view.textures_effective {
            ui.label(
                egui::RichText::new(format!("{} texture(s) skipped", view.textures_skipped)).color(Level::Wait.color()),
            );
        }
    });
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(
                "Tick Override to keep a value. Untick it to give the value back to the game.",
            )
            .weak(),
        );
        let any = view.rows.iter().any(|r| r.wanted.is_some());
        if ui
            .add_enabled(any, egui::Button::new("Reset all"))
            .clicked()
        {
            graphics::reset_all();
        }
    });
    ui.separator();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for group in Group::ALL {
                egui::CollapsingHeader::new(group.title())
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new(("agnes_graphics", group.title()))
                            .num_columns(3)
                            .striped(true)
                            .spacing([12.0, 6.0])
                            .min_col_width(150.0)
                            .show(ui, |ui| {
                                for row in view.rows.iter().filter(|r| r.knob.group == group) {
                                    knob_row(ui, row);
                                }
                            });
                    });
            }
        });
}

fn knob_row(ui: &mut egui::Ui, row: &Row) {
    let knob = row.knob;
    let usable = !matches!(row.status, Status::Locked | Status::Missing);

    let mut on = row.wanted.is_some();
    let toggled = ui
        .add_enabled(usable, egui::Checkbox::new(&mut on, knob.label))
        .on_hover_text(knob.hint)
        .on_disabled_hover_text(knob.hint)
        .changed();
    if toggled {
        let start = row
            .current
            .filter(|c| knob.accepts(*c))
            .unwrap_or(knob.default);
        graphics::set_override(knob.id, on.then_some(start));
    }

    let shown = row.wanted.or(row.current);
    ui.add_enabled_ui(usable && row.wanted.is_some(), |ui| {
        if let Some(value) = control(ui, knob, shown) {
            graphics::set_override(knob.id, Some(value));
        }
    });

    let (level, text) = status_text(row);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("●").color(level.color()));
        ui.label(text);
    });
    ui.end_row();
}

fn control(ui: &mut egui::Ui, knob: &Knob, shown: Option<Value>) -> Option<Value> {
    let Some(value) = shown else {
        ui.label(egui::RichText::new("-").weak());
        return None;
    };
    match (knob.control, value) {
        (Control::Toggle, Value::Bool(mut b)) => {
            let before = b;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut b, true, "On");
                ui.selectable_value(&mut b, false, "Off");
            });
            (b != before).then_some(Value::Bool(b))
        }
        (Control::Slider { min, max, step }, Value::Float(mut f)) => {
            let response = ui.add(
                egui::Slider::new(&mut f, min..=max)
                    .step_by(step as f64)
                    .fixed_decimals(if step >= 1.0 { 0 } else { 2 }),
            );
            response.changed().then_some(Value::Float(f))
        }
        (Control::IntSlider { min, max }, Value::Int(mut i)) => {
            let response = ui.add(egui::Slider::new(&mut i, min..=max));
            response.changed().then_some(Value::Int(i))
        }
        (Control::Choice(options), Value::Int(mut i)) => {
            let before = i;
            egui::ComboBox::from_id_salt(("agnes_graphics_choice", knob.id))
                .selected_text(knob.display(value))
                .show_ui(ui, |ui| {
                    for (v, label) in options {
                        ui.selectable_value(&mut i, *v, *label);
                    }
                });
            (i != before).then_some(Value::Int(i))
        }

        _ => {
            ui.label(knob.display(value));
            None
        }
    }
}

fn status_text(row: &Row) -> (Level, String) {
    match row.status {
        Status::Unknown => (Level::Off, "Reading".to_owned()),
        Status::Missing => (Level::Off, "Not available in this game build".to_owned()),
        Status::NoInstance => (Level::Wait, "Waiting for the game".to_owned()),
        Status::Game => (Level::Off, "Game value".to_owned()),
        Status::Applied => (Level::Ok, "Applied".to_owned()),
        Status::Pending => (Level::Wait, "Applying".to_owned()),
        Status::Failed => {
            let kept = row
                .current
                .map_or_else(|| "its own value".to_owned(), |v| row.knob.display(v));
            (Level::Error, format!("Game keeps {kept}"))
        }
        Status::Locked => (
            Level::Wait,
            row.lock
                .clone()
                .unwrap_or_else(|| "Controlled by Hachimi".to_owned()),
        ),
    }
}
