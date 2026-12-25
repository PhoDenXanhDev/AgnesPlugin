use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

pub(super) mod accounts;
mod camera;
mod graphics;

const MARGIN: f32 = 8.0;
const CHROME_X: f32 = 16.0;
const CHROME_Y: f32 = 56.0;
const MAX_WIDTH: f32 = 344.0;
const SLIDER_WIDTH: f32 = 200.0;

const OK: egui::Color32 = egui::Color32::from_rgb(110, 200, 120);
const WAIT: egui::Color32 = egui::Color32::from_rgb(230, 180, 80);
const ERROR: egui::Color32 = egui::Color32::from_rgb(235, 110, 100);

pub(super) const PAGES: [(&str, fn(&mut egui::Ui, &Info)); 4] = [
    ("Home", home),
    ("Graphics", |ui, _| graphics::show(ui)),
    ("Camera", |ui, _| camera::show(ui)),
    ("Account Manager", |ui, _| accounts::show(ui)),
];

static PAGE: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct Info {
    pub(crate) surface: (u32, u32),
    pub(crate) uptime: Duration,
}

pub(crate) fn style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.style_mut(|s| {
        s.spacing.interact_size.y = 30.0;
        s.spacing.button_padding = egui::vec2(10.0, 6.0);
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.slider_width = SLIDER_WIDTH;
    });
}

#[cfg(test)]
pub(super) fn open_page(index: usize) {
    PAGE.store(index, Ordering::Relaxed);
}

pub(crate) fn show(ctx: &egui::Context, info: &Info, open: &mut bool) {
    crate::graphics::watch();
    let screen = ctx.content_rect();
    let width = (screen.width() - 2.0 * MARGIN - CHROME_X).clamp(160.0, MAX_WIDTH);
    let room = if super::is_typing() { screen.height() / 2.0 } else { screen.height() };
    let height = (room - 2.0 * MARGIN - CHROME_Y).max(80.0);
    egui::Window::new("AgnesPlugin")
        .open(open)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, MARGIN))
        .fixed_size(egui::vec2(width, height))
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            tabs(ui);
            ui.separator();
            let page = PAGE.load(Ordering::Relaxed).min(PAGES.len() - 1);
            egui::ScrollArea::vertical()
                .id_salt(("agnes_page", page))
                .auto_shrink([false, false])
                .show(ui, |ui| PAGES[page].1(ui, info));
        });
}

fn tabs(ui: &mut egui::Ui) {
    let current = PAGE.load(Ordering::Relaxed);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = 6.0;
        for (i, (name, _)) in PAGES.iter().enumerate() {
            if ui.selectable_label(i == current, *name).clicked() {
                PAGE.store(i, Ordering::Relaxed);
            }
        }
    });
}

fn home(ui: &mut egui::Ui, info: &Info) {
    egui::Grid::new("agnes_home")
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            row(ui, "Version", &format!("{} ({})", env!("CARGO_PKG_VERSION"), crate::BUILD_KIND));
            let fps = crate::graphics::view().fps;
            row(ui, "Game FPS", &fps.map_or_else(|| "-".to_owned(), |f| format!("{f:.0}")));
            row(ui, "Rendered at", &format!("{} x {}", info.surface.0, info.surface.1));
            row(ui, "Running for", &format_uptime(info.uptime.as_secs()));
        });
    ui.add_space(8.0);
    let mut bubble = super::bubble_enabled();
    if ui.checkbox(&mut bubble, "Floating bubble").changed() {
        super::set_bubble_enabled(bubble);
    }
    note(ui, super::how_to_open());
}

fn row(ui: &mut egui::Ui, label: &str, text: &str) {
    ui.label(egui::RichText::new(label).weak());
    ui.add(egui::Label::new(text).wrap());
    ui.end_row();
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).small().weak()).wrap());
}

fn colored(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(color)).wrap());
}

fn format_uptime(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min {:02} s", secs / 60, secs % 60),
        _ => format!("{} h {:02} min", secs / 3600, secs % 3600 / 60),
    }
}
