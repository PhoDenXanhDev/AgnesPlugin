//! Account tab: Mihono's local account store and account switching.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::panel::Level;

const REPLY_TIMEOUT: Duration = Duration::from_secs(300);
const STALE_AFTER: Duration = Duration::from_secs(30);

static TAB: Mutex<Option<Tab>> = Mutex::new(None);

#[derive(Default)]
struct Form {
    label: String,
    trainer_id: String,
    password: String,
}

#[derive(Default)]
struct Tab {
    data: Option<Value>,
    fetched: Option<Instant>,
    message: Option<(bool, String)>,
    pending: Option<(String, Receiver<Value>, Instant)>,
    passphrase: String,
    passphrase2: String,
    add: Option<Form>,
    edit: Option<(String, Form)>,
    confirm_switch: Option<String>,
    confirm_delete: Option<String>,
    confirm_reset: bool,
    force: bool,
    show_ids: bool,
}

impl Tab {
    fn busy(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.0 != "accounts_state")
    }

    fn send(&mut self, command: Value) {
        if self.busy() {
            return;
        }

        let kind = command["type"].as_str().unwrap_or_default().to_owned();
        match crate::link::call_mihono_local(command) {
            Ok(rx) => self.pending = Some((kind, rx, Instant::now())),
            Err(e) => self.message = Some((false, e)),
        }
    }

    fn poll(&mut self) {
        let Some((kind, rx, started)) = &self.pending else {
            return;
        };
        let reply = match rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) if started.elapsed() < REPLY_TIMEOUT => return,
            Err(TryRecvError::Empty) => json!({ "ok": false, "error": "Mihono did not answer in time." }),
            Err(TryRecvError::Disconnected) => json!({ "ok": false, "error": "Mihono disconnected." }),
        };
        let kind = kind.clone();
        self.pending = None;
        if reply["ok"] != json!(true) {
            let error = reply["error"].as_str().unwrap_or("Mihono returned an error.").to_owned();
            self.message = Some((false, error));

            self.fetched = None;
            return;
        }
        let data = &reply["data"];
        if kind == "accounts_switch" {
            let label = data["label"].as_str().unwrap_or("the account");
            self.message = Some((true, format!("Switched to {label}. The game is at the title screen.")));
            self.fetched = None;
            return;
        }
        self.data = Some(data.clone());
        self.fetched = Some(Instant::now());
        match kind.as_str() {
            "accounts_create" => self.message = Some((true, "Vault created and unlocked.".into())),
            "accounts_unlock" => self.message = Some((true, "Vault unlocked.".into())),
            "accounts_lock" => self.message = Some((true, "Vault locked.".into())),
            "accounts_reset" => self.message = Some((true, "Vault deleted.".into())),
            "accounts_add" => self.message = Some((true, "Account saved.".into())),
            "accounts_update" => self.message = Some((true, "Account updated.".into())),
            "accounts_delete" => self.message = Some((true, "Account removed.".into())),
            _ => {}
        }
    }
}

fn wipe(s: &mut String) {
    // SAFETY: Zero bytes keep the string valid UTF-8.
    unsafe { s.as_bytes_mut().fill(0) };
    s.clear();
}

fn mask(id: &str) -> String {
    let keep = id.len().min(3);
    format!("{}{}", "*".repeat(id.len() - keep), &id[id.len() - keep..])
}

pub(super) fn show(ui: &mut egui::Ui) {
    let mut guard = TAB.lock().unwrap_or_else(|e| e.into_inner());
    let tab = guard.get_or_insert_with(Tab::default);
    tab.poll();
    if tab.pending.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    if crate::link::mihono_link().is_none() {
        ui.label(egui::RichText::new("Mihono is not connected. Start Mihono to use the account vault.")
            .color(Level::Off.color()));
        tab.data = None;
        tab.fetched = None;
        return;
    }
    let stale = tab.fetched.is_none_or(|t| t.elapsed() > STALE_AFTER);
    if stale && tab.pending.is_none() {
        tab.send(json!({ "type": "accounts_state" }));
    }

    ui.label(
        egui::RichText::new(
            "Accounts are stored only on this PC, encrypted by Mihono with your passphrase. \
             The vault locks again when the game closes.",
        )
        .weak(),
    );
    if let Some((ok, text)) = &tab.message {
        let level = if *ok { Level::Ok } else { Level::Error };
        ui.label(egui::RichText::new(text).color(level.color()));
    }
    if tab.busy() {
        let what = match tab.pending.as_ref().map(|p| p.0.as_str()) {
            Some("accounts_switch") => "Switching account… do not touch the game.",
            Some("accounts_create" | "accounts_unlock") => "Working on the vault…",
            _ => "Waiting for Mihono…",
        };
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(what);
        });
    }
    ui.separator();

    let Some(data) = tab.data.clone() else {
        return;
    };
    if data["exists"] != json!(true) {
        create_view(ui, tab);
    } else if data["unlocked"] != json!(true) {
        unlock_view(ui, tab);
    } else {
        accounts_view(ui, tab, &data);
    }
}

fn passphrase_field(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    ui.add(egui::TextEdit::singleline(value).password(true).hint_text(hint).desired_width(260.0))
}

fn create_view(ui: &mut egui::Ui, tab: &mut Tab) {
    ui.heading("Create the account vault");
    ui.label("Choose a passphrase (8+ characters). It cannot be recovered: if you forget it, the vault must be deleted.");
    passphrase_field(ui, &mut tab.passphrase, "Passphrase");
    passphrase_field(ui, &mut tab.passphrase2, "Repeat passphrase");
    let long_enough = tab.passphrase.chars().count() >= 8;
    let ready = long_enough && !tab.passphrase2.is_empty() && !tab.busy();
    if !tab.passphrase.is_empty() && !long_enough {
        ui.label(egui::RichText::new("At least 8 characters.").color(Level::Wait.color()));
    }
    if ui.add_enabled(ready, egui::Button::new("Create vault")).clicked() {
        if tab.passphrase != tab.passphrase2 {
            tab.message = Some((false, "The two passphrases do not match.".into()));
        } else {
            let cmd = json!({ "type": "accounts_create", "passphrase": tab.passphrase });
            tab.send(cmd);
        }
        wipe(&mut tab.passphrase);
        wipe(&mut tab.passphrase2);
    }
}

fn unlock_view(ui: &mut egui::Ui, tab: &mut Tab) {
    ui.heading("Vault locked");
    let mut submit = false;
    ui.horizontal(|ui| {
        let field = passphrase_field(ui, &mut tab.passphrase, "Passphrase");
        submit |= field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        submit |= ui
            .add_enabled(!tab.passphrase.is_empty() && !tab.busy(), egui::Button::new("Unlock"))
            .clicked();
    });
    if submit && !tab.passphrase.is_empty() {
        let cmd = json!({ "type": "accounts_unlock", "passphrase": tab.passphrase });
        tab.send(cmd);
        wipe(&mut tab.passphrase);
    }
    ui.add_space(12.0);
    ui.collapsing("Forgot the passphrase?", |ui| {
        ui.label("The vault cannot be opened without it. You can delete it and start again (saved accounts are lost).");
        ui.checkbox(&mut tab.confirm_reset, "I understand, delete the vault");
        if ui.add_enabled(tab.confirm_reset && !tab.busy(), egui::Button::new("Delete vault")).clicked() {
            tab.send(json!({ "type": "accounts_reset", "confirm": true }));
            tab.confirm_reset = false;
        }
    });
}

fn form_fields(ui: &mut egui::Ui, id: &str, form: &mut Form, password_hint: &str) {
    egui::Grid::new(id).num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut form.label).hint_text("optional").desired_width(220.0));
        ui.end_row();
        ui.label("Trainer ID");
        ui.add(egui::TextEdit::singleline(&mut form.trainer_id).desired_width(220.0));
        ui.end_row();
        ui.label("Password");
        ui.add(
            egui::TextEdit::singleline(&mut form.password)
                .password(true)
                .hint_text(password_hint)
                .desired_width(220.0),
        );
        ui.end_row();
    });
}

fn accounts_view(ui: &mut egui::Ui, tab: &mut Tab, data: &Value) {
    let busy = tab.busy();
    let current = data["current_trainer_id"].as_str().map(str::to_owned);
    let accounts = data["accounts"].as_array().cloned().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.heading("Accounts");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(!busy, egui::Button::new("Lock")).clicked() {
                tab.send(json!({ "type": "accounts_lock" }));
            }
            if ui.add_enabled(!busy, egui::Button::new("Refresh")).clicked() {
                tab.send(json!({ "type": "accounts_state" }));
            }
            ui.checkbox(&mut tab.show_ids, "Show IDs");
        });
    });
    match &current {
        Some(id) if accounts.iter().any(|a| a["trainer_id"] == json!(id)) => {}
        Some(_) => {
            ui.label(
                egui::RichText::new(
                    "The signed-in account is not in the vault. Save it (with its data transfer password) \
                     before switching, or it may be lost.",
                )
                .color(Level::Wait.color()),
            );
        }
        None => {
            ui.label(egui::RichText::new("Signed-in account unknown (open Home to read it).").weak());
        }
    }

    if accounts.is_empty() {
        ui.label(egui::RichText::new("No accounts yet.").weak());
    }
    egui::Grid::new("accounts_list").num_columns(3).striped(true).spacing([12.0, 6.0]).show(ui, |ui| {
        for a in &accounts {
            let id = a["id"].as_str().unwrap_or_default().to_owned();
            let tid = a["trainer_id"].as_str().unwrap_or_default();
            let label = a["label"].as_str().filter(|l| !l.is_empty()).unwrap_or("(no name)");
            let is_current = current.as_deref() == Some(tid);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(label).strong());
                if is_current {
                    ui.label(egui::RichText::new("signed in").color(Level::Ok.color()));
                }
            });
            ui.label(if tab.show_ids { tid.to_owned() } else { mask(tid) });
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy && !is_current, egui::Button::new("Switch")).clicked() {
                    tab.confirm_switch = Some(id.clone());
                    tab.force = false;
                }
                if ui.add_enabled(!busy, egui::Button::new("Edit")).clicked() {
                    let form = Form { label: a["label"].as_str().unwrap_or_default().to_owned(), trainer_id: tid.to_owned(), password: String::new() };
                    tab.edit = Some((id.clone(), form));
                    tab.add = None;
                }
                if ui.add_enabled(!busy, egui::Button::new("Delete")).clicked() {
                    tab.confirm_delete = Some(id.clone());
                }
            });
            ui.end_row();
        }
    });

    let name_of = |id: &str| {
        accounts
            .iter()
            .find(|a| a["id"] == json!(id))
            .map(|a| {
                let l = a["label"].as_str().unwrap_or_default();
                if l.is_empty() { mask(a["trainer_id"].as_str().unwrap_or_default()) } else { l.to_owned() }
            })
            .unwrap_or_default()
    };

    if let Some(id) = tab.confirm_switch.clone() {
        ui.separator();
        ui.label(egui::RichText::new(format!("Switch to {}?", name_of(&id))).strong());
        ui.label("The plugin will open Trainer info, enter the ID and password, confirm, and the game will return to the title screen.");
        ui.checkbox(&mut tab.force, "Force switch (skip all safety checks)")
            .on_hover_text("Switch even if the signed-in account is not saved in the vault or cannot be read. An account without a data transfer password can be lost.");
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Switch now")).clicked() {
                tab.send(json!({ "type": "accounts_switch", "id": id, "force": tab.force }));
                tab.confirm_switch = None;
            }
            if ui.button("Cancel").clicked() {
                tab.confirm_switch = None;
            }
        });
    }
    if let Some(id) = tab.confirm_delete.clone() {
        ui.separator();
        ui.label(egui::RichText::new(format!("Remove {} from the vault?", name_of(&id))).strong());
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Remove")).clicked() {
                tab.send(json!({ "type": "accounts_delete", "id": id }));
                tab.confirm_delete = None;
            }
            if ui.button("Cancel").clicked() {
                tab.confirm_delete = None;
            }
        });
    }

    ui.separator();
    if let Some((id, mut form)) = tab.edit.take() {
        ui.label(egui::RichText::new("Edit account").strong());
        form_fields(ui, "account_edit", &mut form, "leave empty to keep");
        let mut keep = true;
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Save")).clicked() {
                let mut cmd = json!({ "type": "accounts_update", "id": id, "label": form.label, "trainer_id": form.trainer_id });
                if !form.password.is_empty() {
                    cmd["password"] = json!(form.password);
                }
                tab.send(cmd);
                keep = false;
            }
            if ui.button("Cancel").clicked() {
                keep = false;
            }
        });
        if keep {
            tab.edit = Some((id, form));
        } else {
            wipe(&mut form.password);
        }
    } else if let Some(mut form) = tab.add.take() {
        ui.label(egui::RichText::new("Add account").strong());
        ui.label(egui::RichText::new("Use the trainer ID and the data transfer password set in the game.").weak());
        form_fields(ui, "account_add", &mut form, "data transfer password");
        let mut keep = true;
        ui.horizontal(|ui| {
            let ready = !busy && !form.trainer_id.trim().is_empty() && !form.password.is_empty();
            if ui.add_enabled(ready, egui::Button::new("Save")).clicked() {
                tab.send(json!({ "type": "accounts_add", "label": form.label, "trainer_id": form.trainer_id, "password": form.password }));
                keep = false;
            }
            if ui.button("Cancel").clicked() {
                keep = false;
            }
        });
        if keep {
            tab.add = Some(form);
        } else {
            wipe(&mut form.password);
        }
    } else {
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Add account")).clicked() {
                tab.add = Some(Form::default());
            }
            if let Some(cur) = current.clone().filter(|c| !accounts.iter().any(|a| a["trainer_id"] == json!(c))) {
                if ui.add_enabled(!busy, egui::Button::new("Add signed-in account")).clicked() {
                    tab.add = Some(Form { trainer_id: cur, ..Form::default() });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
