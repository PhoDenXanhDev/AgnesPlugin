use crate::graphics::custom_model::{self, face_log, library, skin, Line};
use crate::graphics::skeleton;

use super::panel::Level;

fn colored(ui: &mut egui::Ui, text: impl Into<String>, level: Level) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(level.color())).wrap());
}

fn outcome(ui: &mut egui::Ui, result: Option<Result<String, String>>) {
    match result {
        Some(Ok(text)) => colored(ui, text, Level::Ok),
        Some(Err(e)) => colored(ui, e, Level::Error),
        None => {}
    }
}

pub(super) fn show(ui: &mut egui::Ui) {
    custom_model::watch();
    let list = library::view();
    ui.label(egui::RichText::new("Only you see a skin, and no game file is changed. Loaded skins stay loaded the next time.").weak());
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!list.busy, egui::Button::new("Reload"))
            .on_hover_text("Reads the folder again, with every loaded skin.")
            .clicked()
        {
            library::reload();
        }
        let loaded = list.entries.iter().any(|e| e.wanted);
        if ui.add_enabled(!list.busy && loaded, egui::Button::new("Unload all")).clicked() {
            library::unload(None);
        }
        if list.busy {
            colored(ui, "Working...", Level::Wait);
        }
    });
    ui.add(egui::Label::new(egui::RichText::new(format!("One folder per skin in {}", library::folder().display())).weak()).wrap());
    if let Some(e) = &list.error {
        colored(ui, e, Level::Error);
    }
    ui.separator();

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let status = custom_model::status();
        status_lines(ui, &status, "");
        if list.entries.is_empty() && !list.busy {
            ui.label(egui::RichText::new("No skins in the folder.").weak());
        }
        for e in &list.entries {
            ui.push_id(&e.folder, |ui| entry(ui, e, list.busy, &status));
            ui.separator();
        }
        egui::CollapsingHeader::new("Tools for making a skin").default_open(false).show(ui, tools);
    });
}

fn status_lines(ui: &mut egui::Ui, status: &[custom_model::Status], character: &str) {
    let mut outfit = "";
    for s in status.iter().filter(|s| s.character == character) {
        if s.outfit != outfit {
            outfit = &s.outfit;
            ui.label(skin::code(outfit));
        }
        let (text, level) = match &s.line {
            Line::Waiting(t) => (t, Level::Wait),
            Line::Shown(t) => (t, Level::Ok),
            Line::Error(t) => (t, Level::Error),
        };
        let part = s.part.trim_start_matches("M_");
        colored(ui, if part.is_empty() { text.clone() } else { format!("{part}: {text}") }, level);
    }
}

fn entry(ui: &mut egui::Ui, e: &library::Entry, busy: bool, status: &[custom_model::Status]) {
    ui.horizontal(|ui| {
        if e.wanted {
            if ui.add_enabled(!busy, egui::Button::new("Unload")).on_hover_text("Gives the character its own look back.").clicked() {
                library::unload(Some(&e.folder));
            }
        } else if ui
            .add_enabled(!busy && e.info.is_some(), egui::Button::new("Load"))
            .on_hover_text("One skin per character: another one for it is unloaded.")
            .clicked()
        {
            library::load(e.folder.clone());
        }
        ui.label(egui::RichText::new(e.info.as_ref().map_or(e.folder.as_str(), |i| i.name.as_str())).strong());
        if let Some(i) = &e.info {
            let by = if i.author.is_empty() { String::new() } else { format!("by {}, ", i.author) };
            ui.label(egui::RichText::new(format!("{by}folder {}", e.folder)).weak());
        }
    });
    if let Some(i) = &e.info {
        ui.label(library::target(i));
    }
    if let Some(error) = &e.error {
        colored(ui, error, Level::Error);
    }
    let Some(s) = &e.skin else { return };
    ui.horizontal(|ui| {
        ui.label("Parts");
        for (group, name, mut on) in s.groups() {
            let switch = ui
                .add_enabled(s.usable(group), egui::Checkbox::new(&mut on, name))
                .on_hover_text("Off: the character keeps its own, as the game loads it.")
                .on_disabled_hover_text("With Head off the whole head is the character's own.");
            if switch.changed() {
                library::turn(&e.folder, s, group, on);
            }
        }
    });
    if !s.unused.is_empty() {
        colored(ui, format!("Not used: {}", s.unused.join(", ")), Level::Wait);
    }
    status_lines(ui, status, &s.info.character);
}

fn tools(ui: &mut egui::Ui) {
    let subject = custom_model::subject();
    match &subject {
        Ok(key) => {
            let name = match custom_model::label(key) {
                (Some(who), Some(dress)) => format!("{who} {dress} ({})", skin::code(key)),
                _ => skin::code(key),
            };
            colored(ui, format!("Character: {name}"), Level::Ok);
        }
        Err(e) => colored(ui, e, Level::Wait),
    }
    export_row(ui, subject.is_ok());
    measure_row(ui, subject.is_ok());
}

fn export_row(ui: &mut egui::Ui, ready: bool) {
    ui.horizontal(|ui| {
        let busy = skeleton::busy();
        if ui
            .add_enabled(!busy && ready, egui::Button::new("Export skeleton (.glb)"))
            .on_hover_text(format!(
                "Saves the bones of this character for Blender, with a .json list of its meshes, \
                 materials and textures. No game mesh or picture is saved, and no game file is changed. Folder: {}",
                skeleton::folder().display()
            ))
            .clicked()
        {
            skeleton::start();
        }
        if busy {
            colored(ui, "Exporting...", Level::Wait);
        }
    });
    if !skeleton::busy() {
        outcome(ui, skeleton::result());
    }
}

fn measure_row(ui: &mut egui::Ui, ready: bool) {
    let left = face_log::left();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(left.is_none() && ready, egui::Button::new("Measure face (60 s)"))
            .on_hover_text(
                "Writes down how far the bones of this character's face move, for making a face that blinks and talks. \
                 Reads numbers only. Keep the character on screen and let it blink, talk and smile.",
            )
            .clicked()
        {
            face_log::start();
        }
        if let Some(left) = left {
            colored(ui, format!("Measuring, {left} s left: let the character blink, talk and smile."), Level::Wait);
        }
    });
    let result = face_log::result();
    if left.is_some() || matches!(result, Some(Ok(_))) {
        let (yes, no) = face_log::seen();
        if !yes.is_empty() {
            colored(ui, format!("Measured: {}", yes.join(", ")), Level::Ok);
        }
        if !no.is_empty() {
            colored(ui, format!("Did not move yet: {}", no.join(", ")), Level::Wait);
        }
    }
    outcome(ui, result);
}
