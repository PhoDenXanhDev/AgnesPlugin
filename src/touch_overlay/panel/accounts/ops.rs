use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::account_vault::{mask, wipe, Account, Vault};
use crate::runtime::run_on_main;
use crate::telemetry::{debug_log, il2cpp_lookup};

static VAULT: Mutex<Option<Vault>> = Mutex::new(None);
static SWITCH_CHECKED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Snapshot {
    pub(super) exists: bool,
    pub(super) unlocked: bool,
    pub(super) accounts: Vec<Account>,
    pub(super) current: Option<String>,
}

pub(super) enum Op {
    Refresh,
    Create(String),
    Unlock(String),
    Lock,
    Reset,
    Add { label: String, trainer_id: String, password: String },
    Update { id: i64, label: String, trainer_id: String, password: String },
    Delete(i64),
    Switch { id: i64, force: bool },
}

fn vault_path() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        crate::host::plugin_dir().join("accounts.db")
    }
    #[cfg(not(target_os = "android"))]
    {
        std::env::temp_dir().join("agnes-accounts-test.db")
    }
}

fn with_vault<T>(f: impl FnOnce(&mut Vault) -> T) -> T {
    let mut guard: MutexGuard<Option<Vault>> = VAULT.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(|| Vault::new(vault_path())))
}

fn current_trainer() -> Option<String> {
    run_on_main(|| unsafe { crate::screen::current_viewer_id() }, 5000)
        .ok()
        .flatten()
        .map(|id| id.to_string())
}

pub(super) fn snapshot() -> Snapshot {
    let mut snap = with_vault(|v| Snapshot {
        exists: v.exists(),
        unlocked: v.unlocked(),
        accounts: v.accounts().to_vec(),
        current: None,
    });
    if snap.unlocked {
        snap.current = current_trainer();
        if !SWITCH_CHECKED.swap(true, Ordering::Relaxed) {
            debug_log(&match crate::game_ui::account_switch_ready() {
                Ok(()) => "[account] the game's transfer form is available".to_owned(),
                Err(e) => format!("[account] switching will not work: {e}"),
            });
        }
    }
    snap
}

pub(super) fn run(op: Op) -> Result<Option<String>, String> {
    let done = |text: &str| Ok(Some(text.to_owned()));
    match op {
        Op::Refresh => Ok(None),
        Op::Create(mut passphrase) => {
            let result = with_vault(|v| v.create(&passphrase));
            wipe(&mut passphrase);
            result.and_then(|()| done("Vault created and unlocked."))
        }
        Op::Unlock(mut passphrase) => {
            let result = with_vault(|v| v.unlock(&passphrase));
            wipe(&mut passphrase);
            result.and_then(|()| done("Vault unlocked."))
        }
        Op::Lock => {
            with_vault(Vault::lock);
            done("Vault locked.")
        }
        Op::Reset => with_vault(Vault::reset).and_then(|()| done("Vault deleted.")),
        Op::Add { label, trainer_id, mut password } => {
            let result = with_vault(|v| v.add(&label, &trainer_id, &password));
            wipe(&mut password);
            result.and_then(|()| done("Account saved."))
        }
        Op::Update { id, label, trainer_id, mut password } => {
            let result = with_vault(|v| v.update(id, &label, &trainer_id, &password));
            wipe(&mut password);
            result.and_then(|()| done("Account updated."))
        }
        Op::Delete(id) => with_vault(|v| v.delete(id)).and_then(|()| done("Account removed.")),
        Op::Switch { id, force } => switch(id, force).map(Some),
    }
}

pub(super) fn switch_refusal(target: &str, current: Option<&str>, saved: bool, force: bool) -> Option<&'static str> {
    match current {
        Some(id) if id == target => Some("This account is already signed in."),
        _ if force => None,
        None => Some("Cannot read the signed-in account. Go to Home first, or tick \"Force switch\" to switch anyway."),
        Some(_) if !saved => Some(
            "The signed-in account is not in the vault. Save it first (with its data transfer password), or tick \
             \"Force switch\" to switch anyway.",
        ),
        Some(_) => None,
    }
}

fn switch(id: i64, force: bool) -> Result<String, String> {
    let current = current_trainer();
    let (trainer_id, mut password, title) = with_vault(|v| {
        let saved = current.as_deref().is_some_and(|c| v.find(c).is_some());
        let account = v.accounts().iter().find(|a| a.id == id).ok_or("No such account in the vault.")?;
        if let Some(why) = switch_refusal(&account.trainer_id, current.as_deref(), saved, force) {
            return Err(why.to_owned());
        }
        let title = account.title();
        let (trainer_id, password) = v.secret(id)?;
        Ok((trainer_id, password, title))
    })?;
    if let Err(e) = crate::game_ui::account_switch_ready() {
        wipe(&mut password);
        return Err(format!("Switching is not possible in this game version: {e}"));
    }
    debug_log(&format!("[account] switch to {} asked from the menu (force={force})", mask(&trainer_id)));
    match crate::game_ui::switch_account(trainer_id, password) {
        Ok(_) => {
            crate::touch_overlay::notify("Account switched. The game is at the title screen.");
            Ok(format!("Switched to {title}. The game is at the title screen."))
        }
        Err(e) => {
            crate::touch_overlay::notify("The account switch failed. Open Account Manager to see why.");
            Err(format!("Switch failed: {e}"))
        }
    }
}

pub(super) fn clipboard() -> Result<String, String> {
    type ResolveIcallFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type GetTextFn = unsafe extern "C" fn() -> *const u8;
    let text = run_on_main(
        || unsafe {
            let api = crate::telemetry::API;
            let api = api.as_ref().ok_or("The game is not ready.")?;
            let resolve = il2cpp_lookup(api, "il2cpp_resolve_icall");
            if resolve.is_null() {
                return Err("The clipboard cannot be read in this game version.");
            }
            let resolve: ResolveIcallFn = std::mem::transmute(resolve);
            let get = resolve(c"UnityEngine.GUIUtility::get_systemCopyBuffer()".as_ptr());
            if get.is_null() {
                return Err("The clipboard cannot be read in this game version.");
            }
            let string = std::mem::transmute::<*mut c_void, GetTextFn>(get)();
            if string.is_null() {
                return Ok(String::new());
            }
            let len = (*(string.add(0x10) as *const i32)).clamp(0, 512) as usize;
            Ok(String::from_utf16_lossy(std::slice::from_raw_parts(string.add(0x14) as *const u16, len)))
        },
        5000,
    )??;
    let line = text.lines().next().unwrap_or_default().trim().to_owned();
    if line.is_empty() {
        Err("The clipboard is empty.".to_owned())
    } else {
        Ok(line)
    }
}
