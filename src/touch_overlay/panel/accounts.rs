mod ops;

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{colored, note, ERROR, OK, WAIT};
use crate::account_vault::{mask, wipe, Account};
use ops::{Op, Snapshot};

const STALE_AFTER: Duration = Duration::from_secs(10);
const MIN_PASSPHRASE: usize = 8;

static TAB: Mutex<Option<Tab>> = Mutex::new(None);

#[derive(Default)]
struct Form {
    id: Option<i64>,
    label: String,
    trainer_id: String,
    password: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Passphrase,
    Repeat,
    Label,
    TrainerId,
    Password,
}

#[derive(Clone, Copy, PartialEq)]
enum Busy {
    Refresh,
    Vault,
    Save,
    Switch,
}

enum Reply {
    Done(Result<Option<String>, String>, Snapshot),
    Pasted(Field, Result<String, String>),
}

#[derive(Default)]
struct Tab {
    data: Option<Snapshot>,
    fetched: Option<Instant>,
    message: Option<(bool, String)>,
    pending: Option<(Busy, Receiver<Reply>)>,
    pasting: Option<Receiver<Reply>>,
    passphrase: String,
    repeat: String,
    form: Option<Form>,
    confirm_switch: Option<i64>,
    confirm_delete: Option<i64>,
    confirm_reset: bool,
    force: bool,
    show_ids: bool,
}

fn spawn(job: impl FnOnce() -> Reply + Send + 'static) -> Option<Receiver<Reply>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("agnes-accounts".into())
        .spawn(move || {
            let _ = tx.send(job());
        })
        .ok()
        .map(|_| rx)
}

impl Tab {
    fn busy(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.0 != Busy::Refresh)
    }

    fn send(&mut self, busy: Busy, op: Op) {
        if self.busy() {
            return;
        }
        match spawn(move || {
            let result = ops::run(op);
            Reply::Done(result, ops::snapshot())
        }) {
            Some(rx) => self.pending = Some((busy, rx)),
            None => self.message = Some((false, "Could not start the work.".into())),
        }
    }

    fn paste(&mut self, field: Field) {
        if self.pasting.is_none() {
            self.pasting = spawn(move || Reply::Pasted(field, ops::clipboard()));
        }
    }

    fn poll(&mut self) {
        let received = |rx: &Receiver<Reply>| match rx.try_recv() {
            Ok(reply) => Some(Some(reply)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        };
        if let Some(reply) = self.pasting.as_ref().and_then(received) {
            self.pasting = None;
            match reply {
                Some(Reply::Pasted(field, Ok(text))) => self.fill(field, text),
                Some(Reply::Pasted(_, Err(e))) => self.message = Some((false, e)),
                _ => {}
            }
        }
        if let Some(reply) = self.pending.as_ref().and_then(|p| received(&p.1)) {
            self.pending = None;
            self.fetched = Some(Instant::now());
            match reply {
                Some(Reply::Done(result, snapshot)) => {
                    match result {
                        Ok(Some(text)) => self.message = Some((true, text)),
                        Ok(None) => {}
                        Err(e) => self.message = Some((false, e)),
                    }
                    self.data = Some(snapshot);
                }
                _ => self.message = Some((false, "Something went wrong: try again.".into())),
            }
        }
    }

    fn fill(&mut self, field: Field, text: String) {
        let target = match (field, &mut self.form) {
            (Field::Passphrase, _) => &mut self.passphrase,
            (Field::Repeat, _) => &mut self.repeat,
            (Field::Label, Some(form)) => &mut form.label,
            (Field::TrainerId, Some(form)) => &mut form.trainer_id,
            (Field::Password, Some(form)) => &mut form.password,
            (_, None) => return,
        };
        *target = text;
    }
}

pub(super) fn show(ui: &mut egui::Ui) {
    let mut guard = TAB.lock().unwrap_or_else(|e| e.into_inner());
    let tab = guard.get_or_insert_with(Tab::default);
    tab.poll();
    if tab.pending.is_none() && tab.fetched.is_none_or(|t| t.elapsed() > STALE_AFTER) {
        tab.send(Busy::Refresh, Op::Refresh);
    }

    note(
        ui,
        "Accounts are stored only on this device, encrypted with your passphrase. The vault locks again when the \
         game closes. Uninstalling the game or clearing its data deletes it.",
    );
    if let Some((ok, text)) = &tab.message {
        colored(ui, text, if *ok { OK } else { ERROR });
    }
    if let Some((busy, _)) = tab.pending.as_ref().filter(|p| p.0 != Busy::Refresh) {
        let what = match busy {
            Busy::Switch => "Switching account... do not touch the game.",
            Busy::Vault => "Working on the vault...",
            _ => "Saving...",
        };
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(what);
        });
    }
    ui.separator();

    let Some(data) = tab.data.clone() else {
        ui.label("Reading the vault...");
        return;
    };
    if !data.exists {
        create_view(ui, tab);
    } else if !data.unlocked {
        unlock_view(ui, tab);
    } else {
        accounts_view(ui, tab, &data);
    }
}

fn text_field(ui: &mut egui::Ui, name: &str, value: &mut String, secret: bool, hint: &str) -> bool {
    ui.label(name);
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(value)
                .id_salt(("agnes_account", name))
                .password(secret)
                .hint_text(hint)
                .margin(egui::vec2(8.0, 8.0))
                .desired_width(ui.available_width() - 88.0),
        );
        if edit.has_focus() {
            edit.scroll_to_me(Some(egui::Align::Center));
        }
        ui.button("Paste").clicked()
    })
    .inner
}

fn create_view(ui: &mut egui::Ui, tab: &mut Tab) {
    ui.strong("Create the account vault");
    note(ui, "Choose a passphrase (8+ characters). It cannot be recovered: if you forget it, the vault must be deleted.");
    if text_field(ui, "Passphrase", &mut tab.passphrase, true, "") {
        tab.paste(Field::Passphrase);
    }
    if text_field(ui, "Repeat passphrase", &mut tab.repeat, true, "") {
        tab.paste(Field::Repeat);
    }
    let long_enough = tab.passphrase.chars().count() >= MIN_PASSPHRASE;
    if !tab.passphrase.is_empty() && !long_enough {
        colored(ui, "At least 8 characters.", WAIT);
    }
    let ready = long_enough && !tab.repeat.is_empty() && !tab.busy();
    if ui.add_enabled(ready, egui::Button::new("Create vault")).clicked() {
        if tab.passphrase == tab.repeat {
            let passphrase = std::mem::take(&mut tab.passphrase);
            tab.send(Busy::Vault, Op::Create(passphrase));
        } else {
            tab.message = Some((false, "The two passphrases do not match.".into()));
        }
        wipe(&mut tab.passphrase);
        wipe(&mut tab.repeat);
    }
}

fn unlock_view(ui: &mut egui::Ui, tab: &mut Tab) {
    ui.strong("Vault locked");
    if text_field(ui, "Passphrase", &mut tab.passphrase, true, "") {
        tab.paste(Field::Passphrase);
    }
    let ready = !tab.passphrase.is_empty() && !tab.busy();
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    if ui.add_enabled(ready, egui::Button::new("Unlock")).clicked() || (ready && enter) {
        let passphrase = std::mem::take(&mut tab.passphrase);
        tab.send(Busy::Vault, Op::Unlock(passphrase));
    }
    ui.add_space(12.0);
    ui.collapsing("Forgot the passphrase?", |ui| {
        note(ui, "The vault cannot be opened without it. You can delete it and start again (saved accounts are lost).");
        ui.checkbox(&mut tab.confirm_reset, "I understand, delete the vault");
        if ui.add_enabled(tab.confirm_reset && !tab.busy(), egui::Button::new("Delete vault")).clicked() {
            tab.confirm_reset = false;
            tab.send(Busy::Vault, Op::Reset);
        }
    });
}

fn accounts_view(ui: &mut egui::Ui, tab: &mut Tab, data: &Snapshot) {
    let busy = tab.busy();
    ui.horizontal(|ui| {
        ui.strong("Accounts");
        ui.checkbox(&mut tab.show_ids, "Show IDs");
        if ui.add_enabled(!busy, egui::Button::new("Lock")).clicked() {
            tab.form = None;
            tab.send(Busy::Vault, Op::Lock);
        }
    });
    let unsaved = data.current.as_ref().filter(|c| !data.accounts.iter().any(|a| a.trainer_id == **c));
    if data.current.is_none() {
        note(ui, "Signed-in account unknown (open Home to read it).");
    } else if unsaved.is_some() {
        colored(
            ui,
            "The signed-in account is not in the vault. Save it (with its data transfer password) before switching, \
             or it may be lost.",
            WAIT,
        );
    }
    if data.accounts.is_empty() {
        note(ui, "No accounts yet.");
    }
    for account in &data.accounts {
        ui.separator();
        account_row(ui, tab, account, data.current.as_deref());
    }

    ui.separator();
    if let Some(form) = tab.form.take() {
        form_view(ui, tab, form);
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!busy, egui::Button::new("Add account")).clicked() {
            tab.form = Some(Form::default());
        }
        if let Some(id) = unsaved {
            if ui.add_enabled(!busy, egui::Button::new("Add signed-in account")).clicked() {
                tab.form = Some(Form { trainer_id: id.clone(), ..Form::default() });
            }
        }
    });
}

fn account_row(ui: &mut egui::Ui, tab: &mut Tab, account: &Account, current: Option<&str>) {
    let busy = tab.busy();
    let signed_in = current == Some(account.trainer_id.as_str());
    let id = if tab.show_ids { account.trainer_id.clone() } else { mask(&account.trainer_id) };
    ui.horizontal_wrapped(|ui| {
        ui.strong(if account.label.is_empty() { "(no name)" } else { &account.label });
        ui.weak(id);
        if signed_in {
            ui.colored_label(OK, "signed in");
        }
    });
    ui.horizontal(|ui| {
        if ui.add_enabled(!busy && !signed_in, egui::Button::new("Switch")).clicked() {
            tab.confirm_switch = Some(account.id);
            tab.confirm_delete = None;
            tab.force = false;
        }
        if ui.add_enabled(!busy, egui::Button::new("Edit")).clicked() {
            tab.form = Some(Form {
                id: Some(account.id),
                label: account.label.clone(),
                trainer_id: account.trainer_id.clone(),
                password: String::new(),
            });
        }
        if ui.add_enabled(!busy, egui::Button::new("Delete")).clicked() {
            tab.confirm_delete = Some(account.id);
            tab.confirm_switch = None;
        }
    });

    if tab.confirm_switch == Some(account.id) {
        colored(ui, &format!("Switch to {}?", account.title()), WAIT);
        note(
            ui,
            "The plugin opens the game's Trainer info form, enters the ID and password, confirms, and the game \
             returns to the title screen.",
        );
        ui.checkbox(&mut tab.force, "Force switch (skip the checks)");
        note(ui, "Without its data transfer password saved, the account signed in now can be lost.");
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Switch now")).clicked() {
                tab.confirm_switch = None;
                let force = tab.force;
                tab.send(Busy::Switch, Op::Switch { id: account.id, force });
            }
            if ui.button("Cancel").clicked() {
                tab.confirm_switch = None;
            }
        });
    }
    if tab.confirm_delete == Some(account.id) {
        colored(ui, &format!("Remove {} from the vault?", account.title()), WAIT);
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Remove")).clicked() {
                tab.confirm_delete = None;
                tab.send(Busy::Save, Op::Delete(account.id));
            }
            if ui.button("Cancel").clicked() {
                tab.confirm_delete = None;
            }
        });
    }
}

fn form_view(ui: &mut egui::Ui, tab: &mut Tab, mut form: Form) {
    let editing = form.id.is_some();
    ui.strong(if editing { "Edit account" } else { "Add account" });
    note(ui, "Use the trainer ID and the data transfer password set in the game.");
    if text_field(ui, "Name", &mut form.label, false, "optional") {
        tab.paste(Field::Label);
    }
    if text_field(ui, "Trainer ID", &mut form.trainer_id, false, "") {
        tab.paste(Field::TrainerId);
    }
    let hint = if editing { "leave empty to keep" } else { "" };
    if text_field(ui, "Data transfer password", &mut form.password, true, hint) {
        tab.paste(Field::Password);
    }
    let ready = !tab.busy() && !form.trainer_id.trim().is_empty() && (editing || !form.password.is_empty());
    let (save, cancel) = ui
        .horizontal(|ui| {
            (
                ui.add_enabled(ready, egui::Button::new("Save")).clicked(),
                ui.button("Cancel").clicked(),
            )
        })
        .inner;
    if save {
        let Form { id, label, trainer_id, password } = form;
        tab.send(
            Busy::Save,
            match id {
                Some(id) => Op::Update { id, label, trainer_id, password },
                None => Op::Add { label, trainer_id, password },
            },
        );
    } else if cancel {
        wipe(&mut form.password);
    } else {
        tab.form = Some(form);
    }
}

#[cfg(test)]
pub(in crate::touch_overlay) mod tests {
    use super::*;

    pub(in crate::touch_overlay) fn fill() {
        let account = |id, label: &str| Account { id, label: label.into(), trainer_id: format!("12345678{id}") };
        *TAB.lock().unwrap() = Some(Tab {
            data: Some(Snapshot {
                exists: true,
                unlocked: true,
                accounts: vec![account(1, &"A long account name ".repeat(3)), account(2, "")],
                current: Some("999999999".into()),
            }),
            fetched: Some(Instant::now() + Duration::from_secs(3600)),
            message: Some((false, "Switch failed: ".repeat(6))),
            form: Some(Form::default()),
            confirm_switch: Some(1),
            confirm_delete: Some(2),
            ..Tab::default()
        });
    }

    pub(in crate::touch_overlay) fn fill_empty() {
        *TAB.lock().unwrap() = Some(Tab {
            data: Some(Snapshot::default()),
            fetched: Some(Instant::now() + Duration::from_secs(3600)),
            ..Tab::default()
        });
    }

    pub(in crate::touch_overlay) fn passphrase() -> String {
        TAB.lock().unwrap().as_ref().map(|t| t.passphrase.clone()).unwrap_or_default()
    }

    #[test]
    fn replies_reach_the_page() {
        let mut tab = Tab::default();
        let (tx, rx) = std::sync::mpsc::channel();
        tab.pending = Some((Busy::Vault, rx));
        assert!(tab.busy());
        tx.send(Reply::Done(Err("Wrong passphrase.".into()), Snapshot { exists: true, ..Default::default() })).unwrap();
        tab.poll();
        assert!(!tab.busy());
        assert_eq!(tab.message, Some((false, "Wrong passphrase.".into())));
        assert!(tab.data.as_ref().unwrap().exists);

        let (tx, rx) = std::sync::mpsc::channel();
        tab.pasting = Some(rx);
        tx.send(Reply::Pasted(Field::Password, Ok("secret".into()))).unwrap();
        tab.poll();
        assert!(tab.form.is_none() && tab.pasting.is_none());

        let (tx, rx) = std::sync::mpsc::channel::<Reply>();
        tab.pending = Some((Busy::Switch, rx));
        drop(tx);
        tab.poll();
        assert!(!tab.busy() && tab.message.as_ref().is_some_and(|m| !m.0));
    }

    #[test]
    fn a_switch_never_loses_an_unsaved_account() {
        use ops::switch_refusal;
        assert!(switch_refusal("1", Some("2"), true, false).is_none());
        assert!(switch_refusal("1", Some("2"), false, false).unwrap().contains("not in the vault"));
        assert!(switch_refusal("1", None, false, false).unwrap().contains("Go to Home"));
        assert!(switch_refusal("1", Some("2"), false, true).is_none());
        assert!(switch_refusal("1", None, false, true).is_none());
        assert!(switch_refusal("1", Some("1"), true, true).is_some());
    }
}
