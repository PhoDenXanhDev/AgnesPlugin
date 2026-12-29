use crate::title_video::{self, Status};

use super::panel::Level;

fn colored(ui: &mut egui::Ui, text: impl Into<String>, level: Level) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(level.color())).wrap());
}

pub(super) fn show(ui: &mut egui::Ui) {
    let view = title_video::view();
    ui.heading("Title video");
    ui.label(egui::RichText::new("Plays your own .mp4 video on the title screen, without its sound. Only you see it, and no game file is changed.").weak());
    if view.missing {
        colored(ui, "Not available in this game build: the game keeps its own title video.", Level::Error);
        return;
    }
    let chosen = !view.file.as_os_str().is_empty();
    ui.horizontal(|ui| {
        if ui.add_enabled(!view.busy, egui::Button::new("Browse...")).clicked() {
            let owner = super::input::game_window();
            title_video::choose(move || super::file_dialog::pick_mp4(owner));
        }
        if ui
            .add_enabled(!view.busy && chosen, egui::Button::new("Remove"))
            .on_hover_text("Gives the game its own title video back. Your file is not deleted.")
            .clicked()
        {
            title_video::remove();
        }
    });
    if let Some(e) = &view.error {
        colored(ui, e, Level::Error);
    }
    if !chosen {
        ui.label(egui::RichText::new("No video chosen.").weak());
        return;
    }
    let mut on = view.enabled;
    let name = title_video::file_name(&view.file);
    if ui
        .add_enabled(!view.busy, egui::Checkbox::new(&mut on, format!("Use {name}")))
        .on_hover_text(view.file.display().to_string())
        .changed()
    {
        title_video::set_enabled(on);
    }
    match &view.status {
        Status::Playing(text) => colored(ui, format!("Playing: {text}"), Level::Ok),
        Status::Failed(e) => colored(ui, format!("{e} The game keeps its own title video."), Level::Error),
        Status::Idle if view.enabled => colored(ui, "Starts when the title screen opens.", Level::Wait),
        Status::Idle => {}
    }
}
