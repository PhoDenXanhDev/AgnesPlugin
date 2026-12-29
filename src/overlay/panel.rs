use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use crate::link::ControlState;

const TAB_STATUS: u8 = 0;
const TAB_GRAPHICS: u8 = 1;
const TAB_ACCOUNTS: u8 = 2;
const TAB_CAMERA: u8 = 3;
const TAB_SKIN: u8 = 4;
const TAB_UTILITIES: u8 = 5;

static LINK_INPUT: Mutex<String> = Mutex::new(String::new());
static LINK_MESSAGE: Mutex<Option<(bool, String)>> = Mutex::new(None);

static REFRESH: AtomicBool = AtomicBool::new(false);
static TAB: AtomicU8 = AtomicU8::new(TAB_STATUS);

pub(super) struct Snapshot {
    #[cfg(feature = "debug-api")]
    api_enabled: bool,
    #[cfg(feature = "debug-api")]
    api_port: u16,
    link_port: u16,

    mihono: Option<(String, String, &'static str)>,
    control: crate::link::ControlStatus,

    control_settings: Option<(bool, bool)>,
}

impl Snapshot {
    pub(super) fn current() -> Self {
        Self {
            #[cfg(feature = "debug-api")]
            api_enabled: crate::config::get().config.backend,
            #[cfg(feature = "debug-api")]
            api_port: crate::debug_api::server::bound_port(),
            link_port: crate::link::link_port(),
            mihono: crate::link::mihono_link(),
            control: crate::link::control_status(),
            control_settings: crate::link::control_settings()
                .map(|c| (c.enabled, !c.url.trim().is_empty())),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Level {
    Ok,
    Wait,
    Off,
    Error,
}

impl Level {
    pub(super) fn color(self) -> egui::Color32 {
        match self {
            Level::Ok => egui::Color32::from_rgb(0x4c, 0xc3, 0x6a),
            Level::Wait => egui::Color32::from_rgb(0xe0, 0xb0, 0x3a),
            Level::Off => egui::Color32::from_rgb(0x9a, 0x9a, 0x9a),
            Level::Error => egui::Color32::from_rgb(0xe5, 0x5b, 0x5b),
        }
    }
}

pub(super) fn new_context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.set_visuals(egui::Visuals::dark());
    ctx
}

pub(super) fn take_refresh() -> bool {
    REFRESH.swap(false, Ordering::Relaxed)
}

fn set_link_message(ok: bool, text: String) {
    *LINK_MESSAGE.lock().unwrap_or_else(|e| e.into_inner()) = Some((ok, text));
    REFRESH.store(true, Ordering::Relaxed);
}

pub(super) fn show(ctx: &egui::Context, s: &Snapshot, open: &mut bool) {
    egui::Window::new("Agnes Plugin")
        .open(open)
        .default_pos([24.0, 24.0])
        .default_size([600.0, 640.0])
        .min_width(480.0)
        .resizable(true)
        .collapsible(true)
        .show(ctx, |ui| {
            let mut tab = TAB.load(Ordering::Relaxed);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut tab, TAB_STATUS, "Status");
                ui.selectable_value(&mut tab, TAB_GRAPHICS, "Graphics");
                ui.selectable_value(&mut tab, TAB_CAMERA, "Camera");
                ui.selectable_value(&mut tab, TAB_SKIN, "Change skin");
                ui.selectable_value(&mut tab, TAB_UTILITIES, "Utilities");
                ui.selectable_value(&mut tab, TAB_ACCOUNTS, "Account manager");
            });
            TAB.store(tab, Ordering::Relaxed);
            ui.separator();
            if tab == TAB_SKIN {
                super::skin_tab::show(ui);
            } else if tab == TAB_GRAPHICS {
                super::graphics_tab::show(ui);
            } else if tab == TAB_CAMERA {
                super::camera_tab::show(ui);
            } else if tab == TAB_UTILITIES {
                super::utilities_tab::show(ui);
            } else if tab == TAB_ACCOUNTS {
                super::account_tab::show(ui);
            } else {
                status_tab(ui, s);
            }
        });
}

fn status_tab(ui: &mut egui::Ui, s: &Snapshot) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Build").weak());
        ui.label(format!("{} ({})", env!("CARGO_PKG_VERSION"), crate::BUILD_KIND));
    });
    #[cfg(feature = "debug-api")]
    debug_api_section(ui, s);
    ui.separator();
    ui.heading("Agnes Link (Mihono)");
    egui::Grid::new("agnes_link")
        .num_columns(2)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            if s.link_port > 0 {
                row_status(
                    ui,
                    "Socket",
                    Level::Ok,
                    &format!("Listening on 127.0.0.1:{}", s.link_port),
                );
            } else {
                row_status(ui, "Socket", Level::Error, "Not open (see AgnesPlugin.log)");
            }
            match &s.mihono {
                Some((client, version, run_state)) => {
                    let name = [client.as_str(), version.as_str()]
                        .iter()
                        .filter(|p| !p.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let text = if name.is_empty() {
                        "Connected".to_owned()
                    } else {
                        format!("Connected ({name})")
                    };
                    row_status(ui, "Mihono", Level::Ok, &text);
                    row_text(ui, "Run", run_state);
                }
                None => row_status(ui, "Mihono", Level::Wait, "Not connected"),
            }
        });

    ui.separator();
    ui.heading("Control link");
    control_inputs(ui, s);
    egui::Grid::new("agnes_control")
        .num_columns(2)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            let (level, text) = control_text(&s.control.state, s.control.since);
            row_status(ui, "Status", level, &text);
            row_text(
                ui,
                "For",
                &format_duration(s.control.since.elapsed().as_secs()),
            );
            if let Some(host) = &s.control.host {
                row_text(ui, "Server", host);
            }
        });
    if let ControlState::Retrying { error, .. } = &s.control.state {
        ui.add(egui::Label::new(egui::RichText::new(error).small().weak()).wrap());
    }
}

fn control_inputs(ui: &mut egui::Ui, s: &Snapshot) {
    let (enabled, has_url) = s.control_settings.unwrap_or((false, false));
    let mut on = enabled;
    let toggle = ui
        .add_enabled(has_url, egui::Checkbox::new(&mut on, "Connect to Control"))
        .on_disabled_hover_text("Enter a link below first.");
    if toggle.changed() {
        match crate::link::control_set_enabled(on) {
            Ok(()) => *LINK_MESSAGE.lock().unwrap_or_else(|e| e.into_inner()) = None,
            Err(e) => set_link_message(false, e),
        }
        REFRESH.store(true, Ordering::Relaxed);
    }

    let mut input = LINK_INPUT.lock().unwrap_or_else(|e| e.into_inner());
    let mut submit = false;
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(&mut *input)
                .hint_text("localhost:5173/ws/device@PAIRCODE")
                .desired_width((ui.available_width() - 90.0).max(120.0)),
        );
        submit |= field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        submit |= ui
            .add_enabled(!input.trim().is_empty(), egui::Button::new("Connect"))
            .clicked();
    });
    if submit {
        match crate::link::control_set_link(&input) {
            Ok(host) => {
                input.clear();
                set_link_message(true, format!("Saved. Connecting to {host}."));
            }
            Err(e) => set_link_message(false, e),
        }
    }
    drop(input);

    let message = LINK_MESSAGE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match message {
        Some((ok, text)) => {
            let level = if ok { Level::Ok } else { Level::Error };
            ui.label(egui::RichText::new(text).small().color(level.color()));
        }
        None => {
            ui.label(
                egui::RichText::new(
                    "Paste the link from AgnesControl (Devices > Add a device), then press Connect.",
                )
                .small()
                .weak(),
            );
        }
    }
}

fn control_text(state: &ControlState, since: Instant) -> (Level, String) {
    match state {
        ControlState::Starting => (Level::Wait, "Starting".to_owned()),
        ControlState::Disabled => (Level::Off, "Off".to_owned()),
        ControlState::BadUrl(e) => (Level::Error, format!("Invalid url: {e}")),
        ControlState::WaitingSteam => (Level::Wait, "Waiting for the Steam ID".to_owned()),
        ControlState::NotPaired => (
            Level::Wait,
            "Not paired: paste a link with a pair code".to_owned(),
        ),
        ControlState::Connecting => (Level::Wait, "Connecting".to_owned()),
        ControlState::Connected => (Level::Ok, "Connected".to_owned()),
        ControlState::Retrying { retry_secs, .. } => {
            let left = retry_secs.saturating_sub(since.elapsed().as_secs());
            if left > 0 {
                (Level::Error, format!("Disconnected, retry in {left} s"))
            } else {
                (Level::Error, "Disconnected, retrying".to_owned())
            }
        }
        ControlState::Rejected { code, message } => {
            (Level::Error, format!("Rejected ({code}): {message}"))
        }
        ControlState::Stopped => (Level::Off, "Stopped (game is closing)".to_owned()),
    }
}

fn row_text(ui: &mut egui::Ui, label: &str, text: &str) {
    ui.label(egui::RichText::new(label).weak());
    ui.label(text);
    ui.end_row();
}

#[cfg(feature = "debug-api")]
fn debug_api_section(ui: &mut egui::Ui, s: &Snapshot) {
    ui.separator();
    ui.heading("HTTP debug");
    egui::Grid::new("agnes_api")
        .num_columns(2)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            let (level, text) = if !s.api_enabled {
                (Level::Off, "Disabled (backend = false in config.json)")
            } else if s.api_port > 0 {
                (Level::Ok, "Listening (localhost only, no key)")
            } else {
                (Level::Error, "Not listening (see AgnesPlugin.log)")
            };
            row_status(ui, "Status", level, text);
            if s.api_port > 0 {
                row_text(ui, "API", &format!("http://127.0.0.1:{}/api/v1/", s.api_port));
                row_text(ui, "Dashboard", &format!("http://127.0.0.1:{}/html", s.api_port));
            }
        });
}

fn row_status(ui: &mut egui::Ui, label: &str, level: Level, text: &str) {
    ui.label(egui::RichText::new(label).weak());
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("●").color(level.color()));
        ui.label(text);
    });
    ui.end_row();
}

pub(super) fn format_duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min {:02} s", secs / 60, secs % 60),
        _ => format!("{} h {:02} min", secs / 3600, secs % 3600 / 60),
    }
}

#[cfg(test)]
mod tests;
