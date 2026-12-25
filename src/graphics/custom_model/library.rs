use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::skin::{self, Info, Skin, INFO};
use crate::telemetry::{debug_log, output_path};

const FOLDER: &str = "skins";
const SECTION: &str = "skins";
const MAX_INFO: u64 = 1024 * 1024;
const MAX_ONE: u64 = 64 * 1024 * 1024;
const MAX_ALL: u64 = 160 * 1024 * 1024;

static LIBRARY: Mutex<Library> = Mutex::new(Library {
    busy: false,
    entries: Vec::new(),
    settings: Settings { loaded: Vec::new(), parts_off: BTreeMap::new() },
    error: None,
    save_error: None,
});
static SAVE_PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    pub(super) loaded: Vec<String>,
    pub(super) parts_off: BTreeMap<String, Vec<String>>,
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) folder: String,
    pub(crate) info: Option<Info>,
    pub(crate) wanted: bool,
    pub(crate) skin: Option<Arc<Skin>>,
    pub(crate) error: Option<String>,
}

struct Library {
    busy: bool,
    entries: Vec<Entry>,
    settings: Settings,
    error: Option<String>,
    save_error: Option<String>,
}

pub(crate) struct View {
    pub(crate) busy: bool,
    pub(crate) entries: Vec<Entry>,
    pub(crate) error: Option<String>,
}

pub(crate) fn folder() -> PathBuf {
    output_path(FOLDER)
}

fn with<T>(f: impl FnOnce(&mut Library) -> T) -> T {
    f(&mut LIBRARY.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(crate) fn view() -> View {
    with(|l| View { busy: l.busy, entries: l.entries.clone(), error: l.error.clone().or(l.save_error.clone()) })
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let size = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?.len();
    if size > limit {
        return Err(format!("{name} is over {} MB", limit >> 20));
    }
    std::fs::read(path).map_err(|e| format!("{name}: {e}"))
}

fn names(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for file in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let file = file.map_err(|e| e.to_string())?;
        if file.path().is_file() {
            names.push(file.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn read_info(dir: &Path) -> Result<Info, String> {
    let path = dir.join(INFO);
    if !path.is_file() {
        return Err("no skin.json in this folder".to_owned());
    }
    Info::read(&read_file(&path, MAX_INFO)?)
}

pub(super) fn read_skin(dir: &Path) -> Result<Skin, String> {
    let info = read_info(dir)?;
    let (mut files, mut unused, mut total) = (Vec::new(), Vec::new(), 0);
    for name in names(dir)? {
        if !info.needs(&name) {
            if name.to_ascii_lowercase().ends_with(".png") {
                unused.push(name);
            }
            continue;
        }
        let bytes = read_file(&dir.join(&name), MAX_ONE)?;
        total += bytes.len() as u64;
        if total > MAX_ALL {
            return Err(format!("the files are over {} MB together", MAX_ALL >> 20));
        }
        files.push((name, bytes));
    }
    let mut skin = Skin::new(info, &files)?;
    skin.unused = unused;
    Ok(skin)
}

pub(super) fn scan(dir: &Path) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for file in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let file = file.map_err(|e| e.to_string())?;
        if !file.path().is_dir() {
            continue;
        }
        let (info, error) = match read_info(&file.path()) {
            Ok(info) => (Some(info), None),
            Err(e) => (None, Some(e)),
        };
        entries.push(Entry { folder: file.file_name().to_string_lossy().into_owned(), info, wanted: false, skin: None, error });
    }
    entries.sort_by_key(|e| e.folder.to_lowercase());
    Ok(entries)
}

pub(super) fn put(entries: &mut [Entry], settings: &mut Settings, folder: &str, read: Result<Skin, String>) {
    let Some(at) = entries.iter().position(|e| e.folder == folder) else { return };
    let skin = match read {
        Ok(skin) => skin,
        Err(e) => {
            entries[at].error = Some(e);
            return;
        }
    };
    skin.turn_off(settings.parts_off.get(folder).map_or(&[][..], Vec::as_slice));
    for other in entries.iter_mut().filter(|e| e.folder != folder && e.wanted) {
        if other.info.as_ref().is_some_and(|i| i.meets(&skin.info)) {
            (other.wanted, other.skin) = (false, None);
        }
    }
    let info = Some(skin.info.clone());
    entries[at] = Entry { folder: folder.to_owned(), info, wanted: true, skin: Some(Arc::new(skin)), error: None };
    settings.loaded = entries.iter().filter(|e| e.wanted).map(|e| e.folder.clone()).collect();
}

pub(super) fn read_all(dir: &Path, settings: &Settings) -> Result<Vec<Entry>, String> {
    let mut entries = scan(dir)?;
    for folder in &settings.loaded {
        let Some(at) = entries.iter().position(|e| e.folder == *folder) else {
            let error = Some("this folder is gone".to_owned());
            entries.push(Entry { folder: folder.clone(), info: None, wanted: true, skin: None, error });
            continue;
        };
        if entries[at].wanted {
            continue;
        }
        let taken = entries
            .iter()
            .find(|e| e.wanted && e.info.as_ref().zip(entries[at].info.as_ref()).is_some_and(|(a, b)| a.meets(b)))
            .map(|e| e.folder.clone());
        if let Some(other) = taken {
            entries[at].error = Some(format!("{other} is loaded for the same character"));
            continue;
        }
        if entries[at].info.is_some() {
            put(&mut entries, &mut settings.clone(), folder, read_skin(&dir.join(folder)));
        }
        entries[at].wanted = true;
    }
    Ok(entries)
}

fn publish(l: &Library) {
    super::set_skins(l.entries.iter().filter_map(|e| e.skin.clone()).collect());
}

fn log_errors(l: &Library) {
    l.error.iter().for_each(|e| debug_log(&format!("[custom] skins: {e}")));
    for e in &l.entries {
        if let Some(error) = &e.error {
            debug_log(&format!("[custom] skin {}: {error}", e.folder));
        }
    }
}

fn run(job: impl FnOnce() + Send + 'static) {
    if with(|l| std::mem::replace(&mut l.busy, true)) {
        return;
    }
    let spawned = std::thread::Builder::new().name("agnes-skin".into()).spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        with(|l| {
            l.busy = false;
            if done.is_err() {
                l.error = Some("The skins cannot be read.".to_owned());
            }
            log_errors(l);
        });
    });
    if spawned.is_err() {
        with(|l| l.busy = false);
    }
}

pub(crate) fn start() {
    let section = crate::config::get().config.skins.clone();
    match serde_json::from_value(section) {
        Ok(settings) => with(|l| l.settings = settings),
        Err(e) => debug_log(&format!("[custom] \"skins\" in config.json cannot be used: {e}")),
    }
    reload();
}

pub(crate) fn reload() {
    run(|| {
        let dir = folder();
        let _ = std::fs::create_dir_all(&dir);
        let settings = with(|l| l.settings.clone());
        let read = read_all(&dir, &settings);
        with(|l| match read {
            Ok(mut entries) => {
                for e in entries.iter_mut().filter(|e| e.wanted && !l.settings.loaded.contains(&e.folder)) {
                    (e.wanted, e.skin) = (false, None);
                }
                for skin in entries.iter().filter_map(|e| Some((e.skin.as_ref()?, l.settings.parts_off.get(&e.folder)?))) {
                    skin.0.turn_off(skin.1);
                }
                l.entries = entries;
                l.error = None;
                publish(l);
            }
            Err(e) => l.error = Some(format!("{}: {e}", dir.display())),
        });
    });
}

pub(crate) fn load(name: String) {
    run(move || {
        let read = read_skin(&folder().join(&name));
        with(|l| {
            put(&mut l.entries, &mut l.settings, &name, read);
            publish(l);
        });
        save();
    });
}

pub(crate) fn unload(name: Option<&str>) {
    with(|l| {
        let chosen = |folder: &str| name.is_none_or(|n| n == folder);
        l.settings.loaded.retain(|f| !chosen(f));
        l.entries.retain(|e| !(chosen(&e.folder) && e.wanted && e.info.is_none() && !folder().join(&e.folder).is_dir()));
        for e in l.entries.iter_mut().filter(|e| chosen(&e.folder)) {
            (e.wanted, e.skin) = (false, None);
        }
        publish(l);
    });
    save();
}

pub(crate) fn turn(folder: &str, skin: &Skin, group: usize, on: bool) {
    skin.turn(group, on);
    with(|l| {
        let off = skin.off();
        if off.is_empty() {
            l.settings.parts_off.remove(folder);
        } else {
            l.settings.parts_off.insert(folder.to_owned(), off);
        }
    });
    super::look_changed();
    save();
}

fn save() {
    SAVE_PENDING.store(true, Ordering::Release);
    super::super::wake();
}

pub(crate) fn save_if_pending() {
    if !SAVE_PENDING.swap(false, Ordering::AcqRel) {
        return;
    }
    let saved = serde_json::to_value(with(|l| l.settings.clone()))
        .map_err(|e| e.to_string())
        .and_then(|v| crate::config::update_section(SECTION, v));
    let error = saved.err().map(|e| format!("The settings are not saved: {e}"));
    error.iter().for_each(|e| debug_log(&format!("[custom] {e}")));
    with(|l| l.save_error = error);
}

pub(super) fn characters() -> Vec<String> {
    with(|l| l.entries.iter().filter_map(|e| Some(e.info.as_ref()?.character.clone())).collect())
}

pub(crate) fn target(info: &Info) -> String {
    let (who, dress) = super::label(&info.character);
    let code = if info.all_outfits { skin::who(&info.character).to_owned() } else { skin::code(&info.character) };
    match (who, info.all_outfits) {
        (Some(who), true) => format!("{who}, every outfit ({code})"),
        (None, true) => format!("{code}, every outfit"),
        (Some(who), false) => format!("{who} {} ({code})", dress.unwrap_or_default()),
        (None, false) => code,
    }
}
