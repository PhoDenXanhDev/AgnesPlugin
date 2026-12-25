use crate::graphics::knob_ui::{control, status_text};
use crate::graphics::{self, Group, Row, Status};

use super::panel::Level;

pub(super) fn show(ui: &mut egui::Ui) {
    graphics::watch();
    let view = graphics::view();

    let fps = view.fps.map_or_else(|| "-".to_owned(), |f| format!("{f:.0}"));
    ui.label(egui::RichText::new(format!("Game FPS: {fps}")).strong());
    let h = &view.hachimi;
    if !h.found {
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
            .checkbox(&mut hollow, "Hollow 3D models")
            .on_hover_text(
                "Works with the 3D cameras on or off. With them on, only the characters disappear and the scenery stays; \
                 a new character can show for up to half a second. \
                 Turns off character renderers, face/eye/shadow/effect updates and \
                 hair & cloth physics (CySpring); animators only keep their state machine running. \
                 Pauses by itself while first person runs. \
                 Sound, race logic and motion timing stay. Untick to give everything back (within half a second).",
            )
            .changed()
        {
            graphics::set_hollow_models(hollow);
        }
        if view.hollow_paused {
            ui.label(egui::RichText::new("paused: first person is on").color(Level::Wait.color()));
        } else if view.hollow_models {
            ui.label(
                egui::RichText::new(format!("{} model(s) hollowed", view.hollowed)).color(Level::Wait.color()),
            );
        }
    });
    ui.horizontal(|ui| {
        let mut skip = view.skip_textures;
        if ui
            .checkbox(&mut skip, "Skip character textures")
            .on_hover_text(
                "Works with the 3D cameras on or off. Characters that are still drawn get white bodies and tails: \
                 use it with Hollow 3D models or Low render mode to not see them. Character textures (body, tail, bib, wet/dirt, crowd faces) are not loaded; \
                 a plain white texture is used instead. Saves memory and loading. \
                 Applies from the next scene change (e.g. going to Race, Live, Story, Career or back to Title), \
                 so characters in one scene never mix.",
            )
            .changed()
        {
            graphics::set_skip_textures(skip);
        }
        if view.skip_textures != view.textures_effective {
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

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("●").color(level(row.status).color()));
        ui.label(status_text(row));
    });
    ui.end_row();
}

fn level(status: Status) -> Level {
    match status {
        Status::Unknown | Status::Missing | Status::Game => Level::Off,
        Status::NoInstance | Status::Pending | Status::Locked => Level::Wait,
        Status::Applied => Level::Ok,
        Status::Failed => Level::Error,
    }
}
