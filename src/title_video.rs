mod player;

use std::ffi::c_void;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::telemetry::{debug_log, find_method_addr, read_il2cpp_string, Api};

const SECTION: &str = "title_video";
const IMAGES: [&str; 2] = ["Cute.Cri.Assembly.dll", "Cute.Cri.Assembly"];

type LoadFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, bool, *const c_void);
type SetVolume = unsafe extern "C" fn(*mut c_void, f32, *const c_void);
type PlayBgmFn = unsafe extern "C" fn(*mut c_void, i32, bool, bool, f32, f32, bool, f32, *mut c_void, i32);
type PlayBgmByNameFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, i32, bool, bool, f32, f32, f32, bool, i32);
type PlayBgmByCueFn = unsafe extern "C" fn(*mut c_void, *mut c_void, bool, f32, f32, f32, f32, bool, i32);
type VoiceCygamesFn = unsafe extern "C" fn(*mut c_void);
type VoiceTitleCommonFn = unsafe extern "C" fn(*mut c_void, i32, bool, i32);

static ORIG_VOICE_CYGAMES: AtomicUsize = AtomicUsize::new(0);
static ORIG_VOICE_COMMON: AtomicUsize = AtomicUsize::new(0);
static ORIG_LOAD: AtomicUsize = AtomicUsize::new(0);
static MUTE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PLAY_BGM: AtomicUsize = AtomicUsize::new(0);
static ORIG_PLAY_BGM_SHEET: AtomicUsize = AtomicUsize::new(0);
static ORIG_PLAY_BGM_CUE: AtomicUsize = AtomicUsize::new(0);
// AudioId.BGM_TITLE and BGM_TITLE_LATEST: the title screen music the custom video replaces.
const BGM_TITLE_IDS: [i32; 2] = [100000000, 100000001];
const TITLE_CUE: &str = "snd_bgm_title";
// The game starts the title BGM once the intro voice is over; the custom video takes over here.
pub(super) static TITLE_REACHED: AtomicBool = AtomicBool::new(false);
// The intro voice ends ~2.1s after it starts; the video begins ~1s before that, at voice start + LEAD.
const VOICE_LEAD: Duration = Duration::from_millis(1100);
pub(super) static VOICE_FIRED: Mutex<Option<Instant>> = Mutex::new(None);
static MISSING: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State {
    settings: Settings { enabled: false, file: String::new() },
    status: Status::Idle,
    error: None,
    busy: false,
});

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    enabled: bool,
    file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Status {
    Idle,
    Playing(String),
    Failed(String),
}

struct State {
    settings: Settings,
    status: Status,
    error: Option<String>,
    busy: bool,
}

pub(crate) struct View {
    pub(crate) enabled: bool,
    pub(crate) file: PathBuf,
    pub(crate) status: Status,
    pub(crate) error: Option<String>,
    pub(crate) busy: bool,
    pub(crate) missing: bool,
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

fn set_status(status: Status) {
    with(|s| s.status = status);
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub(crate) fn view() -> View {
    with(|s| View {
        enabled: s.settings.enabled,
        file: PathBuf::from(&s.settings.file),
        status: s.status.clone(),
        error: s.error.clone(),
        busy: s.busy,
        missing: MISSING.load(Ordering::Relaxed),
    })
}

fn check(path: &Path) -> Result<String, String> {
    let mut head = [0u8; 8];
    let read = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head));
    match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("The file is gone.".to_owned()),
        Err(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => Err(format!("The file cannot be read: {e}")),
        _ if &head[4..] != b"ftyp" => Err("This is not an .mp4 video.".to_owned()),
        _ => path.to_str().map(str::to_owned).ok_or_else(|| "The path of this file cannot be used.".to_owned()),
    }
}

fn run(job: impl FnOnce() + Send + 'static) {
    if with(|s| std::mem::replace(&mut s.busy, true)) {
        return;
    }
    let spawned = std::thread::Builder::new().name("agnes-title-choice".into()).spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        with(|s| {
            s.busy = false;
            if done.is_err() {
                s.error = Some("The video cannot be changed.".to_owned());
            }
        });
    });
    if spawned.is_err() {
        with(|s| s.busy = false);
    }
}

fn apply(settings: Settings) {
    let value = serde_json::to_value(&settings).map_err(|e| e.to_string());
    with(|s| (s.settings, s.error) = (settings, None));
    if let Err(e) = value.and_then(|v| crate::config::update_section(SECTION, v)) {
        debug_log(&format!("[title] settings not saved: {e}"));
        with(|s| s.error = Some(format!("The settings are not saved: {e}")));
    }
    start_video();
}

fn start_video() {
    let settings = with(|s| s.settings.clone());
    if !settings.enabled || settings.file.is_empty() {
        player::restart(None);
        return;
    }
    match check(Path::new(&settings.file)) {
        Ok(file) => player::restart(Some(file)),
        Err(e) => {
            player::restart(None);
            set_status(Status::Failed(e));
        }
    }
}

pub(crate) fn choose(pick: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static) {
    run(move || {
        let chosen = pick().and_then(|path| {
            path.map(|p| check(&p).map_err(|e| format!("{}: {e}", file_name(&p)))).transpose()
        });
        match chosen {
            Ok(Some(file)) => apply(Settings { enabled: true, file }),
            Ok(None) => {}
            Err(e) => with(|s| s.error = Some(e)),
        }
    });
}

pub(crate) fn set_enabled(enabled: bool) {
    run(move || apply(Settings { enabled, ..with(|s| s.settings.clone()) }));
}

pub(crate) fn remove() {
    run(|| {
        apply(Settings::default());
        set_status(Status::Idle);
    });
}

fn load_settings() {
    match serde_json::from_value::<Settings>(crate::config::get().config.title_video.clone()) {
        Ok(settings) => with(|s| {
            if settings.enabled && !settings.file.is_empty() {
                s.status = check(Path::new(&settings.file)).map_or_else(Status::Failed, |_| Status::Idle);
            }
            s.settings = settings;
        }),
        Err(e) => debug_log(&format!("[title] \"title_video\" in config.json cannot be used: {e}")),
    }
}

pub(crate) unsafe fn install(api: &Api) {
    load_settings();
    for _ in 0..10 {
        let addr = IMAGES
            .iter()
            .find_map(|image| find_method_addr(api, image, "Cute.Cri", "MoviePlayerBase", "Load", 3));
        if let Some(addr) = addr {
            let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
            let orig = (api.interceptor_hook)(interceptor, addr as *mut c_void, load_movie as *mut c_void);
            if orig.is_null() {
                break;
            }
            ORIG_LOAD.store(orig as usize, Ordering::Release);
            debug_log("[title] MoviePlayerBase.Load hooked");
            if let Some(vol) = IMAGES.iter().find_map(|image| find_method_addr(api, image, "Cute.Cri", "MoviePlayerBase", "SetAllAudioTrackVolume", 1)) {
                MUTE.store(vol, Ordering::Release);
            }
            hook_bgm(api);
            hook_voice(api);
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    MISSING.store(true, Ordering::Relaxed);
    debug_log("[title] MoviePlayerBase.Load cannot be hooked: the game keeps its own title video");
}

fn is_title(movie: &str) -> bool {
    let movie = movie.replace('\\', "/").to_ascii_lowercase();
    movie.contains("/title/title_movie_") && movie.ends_with(".usm")
}

unsafe fn hook_bgm(api: &Api) {
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    for (method, args, detour, slot) in [
        ("PlayBgm", 9, play_bgm as *mut c_void, &ORIG_PLAY_BGM),
        ("PlayBgmFromName", 10, play_bgm_sheet as *mut c_void, &ORIG_PLAY_BGM_SHEET),
        ("PlayBgmFromName", 8, play_bgm_cue as *mut c_void, &ORIG_PLAY_BGM_CUE),
    ] {
        let Some(addr) = find_method_addr(api, "umamusume", "Gallop", "AudioManager", method, args) else {
            debug_log(&format!("[title] AudioManager.{method}({args}) not found: title music may keep playing"));
            continue;
        };
        let orig = (api.interceptor_hook)(interceptor, addr as *mut c_void, detour);
        if orig.is_null() {
            debug_log(&format!("[title] AudioManager.{method}({args}) cannot be hooked"));
            continue;
        }
        slot.store(orig as usize, Ordering::Release);
        debug_log(&format!("[title] AudioManager.{method}({args}) hooked"));
    }
}

fn skip_bgm(audio_id: i32) -> bool {
    BGM_TITLE_IDS.contains(&audio_id) && with(|s| s.settings.enabled)
}

/// Diagnostic: log the Cygames title-voice path so the video can wait for it. Behaviour is unchanged.
unsafe fn hook_voice(api: &Api) {
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    for (method, args, detour, slot) in [
        ("PlaySystemVoice_Cygames", 0, voice_cygames as *mut c_void, &ORIG_VOICE_CYGAMES),
        ("PlaySystemVoice_TitleCommon", 3, voice_common as *mut c_void, &ORIG_VOICE_COMMON),
    ] {
        let Some(addr) = find_method_addr(api, "umamusume", "Gallop", "AudioManager", method, args) else {
            debug_log(&format!("[title] AudioManager.{method}({args}) not found: Cygames voice path unknown"));
            continue;
        };
        let orig = (api.interceptor_hook)(interceptor, addr as *mut c_void, detour);
        if orig.is_null() {
            debug_log(&format!("[title] AudioManager.{method}({args}) cannot be hooked"));
            continue;
        }
        slot.store(orig as usize, Ordering::Release);
        debug_log(&format!("[title] AudioManager.{method}({args}) hooked"));
    }
}

unsafe extern "C" fn voice_cygames(this: *mut c_void) {
    debug_log("[title] PlaySystemVoice_Cygames fired");
    let orig = ORIG_VOICE_CYGAMES.load(Ordering::Acquire);
    if orig != 0 {
        std::mem::transmute::<usize, VoiceCygamesFn>(orig)(this);
    }
}

unsafe extern "C" fn voice_common(this: *mut c_void, voice_type: i32, lottery: bool, stop_type: i32) {
    if voice_type == 0 {
        debug_log("[title] PlaySystemVoice_TitleCommon(Cygames) fired");
        *VOICE_FIRED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }
    let orig = ORIG_VOICE_COMMON.load(Ordering::Acquire);
    if orig != 0 {
        std::mem::transmute::<usize, VoiceTitleCommonFn>(orig)(this, voice_type, lottery, stop_type);
    }
}

/// True once the intro voice has run long enough for the video to take over ~1s early.
pub(super) fn voice_lead_done() -> bool {
    VOICE_FIRED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map_or(false, |t| t.elapsed() >= VOICE_LEAD)
}

unsafe fn skip_cue(cue: *mut c_void) -> bool {
    let cue = read_il2cpp_string(cue).to_ascii_lowercase();
    cue.contains(TITLE_CUE) && with(|s| s.settings.enabled)
}

unsafe extern "C" fn play_bgm(this: *mut c_void, audio_id: i32, is_loop: bool, force: bool, volume: f32, fade_in: f32, cross_fade: bool, start_time: f32, fade_curve: *mut c_void, stop_type: i32) {
    let orig = ORIG_PLAY_BGM.load(Ordering::Acquire);
    if orig == 0 {
        return;
    }
    if skip_bgm(audio_id) {
        TITLE_REACHED.store(true, Ordering::Release);
        debug_log(&format!("[title] PlayBgm({}) skipped: the custom video's audio replaces it", audio_id));
        return;
    }
    std::mem::transmute::<usize, PlayBgmFn>(orig)(this, audio_id, is_loop, force, volume, fade_in, cross_fade, start_time, fade_curve, stop_type);
}

unsafe extern "C" fn play_bgm_sheet(this: *mut c_void, sheet: *mut c_void, cue: *mut c_void, bus: i32, is_loop: bool, single: bool, fade_in: f32, fade_out: f32, start_time: f32, cross_fade: bool, curve: i32) {
    let orig = ORIG_PLAY_BGM_SHEET.load(Ordering::Acquire);
    if orig == 0 {
        return;
    }
    if skip_cue(sheet) || skip_cue(cue) {
        TITLE_REACHED.store(true, Ordering::Release);
        debug_log(&format!("[title] PlayBgmFromName({}/{}) skipped: the custom video's audio replaces it", read_il2cpp_string(sheet), read_il2cpp_string(cue)));
        return;
    }
    std::mem::transmute::<usize, PlayBgmByNameFn>(orig)(this, sheet, cue, bus, is_loop, single, fade_in, fade_out, start_time, cross_fade, curve);
}

unsafe extern "C" fn play_bgm_cue(this: *mut c_void, cue: *mut c_void, is_loop: bool, volume: f32, fade_in: f32, fade_out: f32, start_time: f32, cross_fade: bool, stop_type: i32) {
    let orig = ORIG_PLAY_BGM_CUE.load(Ordering::Acquire);
    if orig == 0 {
        return;
    }
    if skip_cue(cue) {
        TITLE_REACHED.store(true, Ordering::Release);
        debug_log(&format!("[title] PlayBgmFromName({}) skipped: the custom video's audio replaces it", read_il2cpp_string(cue)));
        return;
    }
    std::mem::transmute::<usize, PlayBgmByCueFn>(orig)(this, cue, is_loop, volume, fade_in, fade_out, start_time, cross_fade, stop_type);
}

unsafe extern "C" fn load_movie(this: *mut c_void, movie: *mut c_void, done: *mut c_void, in_memory: bool, method: *const c_void) {
    let orig = ORIG_LOAD.load(Ordering::Acquire);
    if orig == 0 {
        return;
    }
    std::mem::transmute::<usize, LoadFn>(orig)(this, movie, done, in_memory, method);
    let _ = std::panic::catch_unwind(|| {
        if is_title(&read_il2cpp_string(movie)) {
            let mute = MUTE.load(Ordering::Acquire);
            if mute != 0 {
                std::mem::transmute::<usize, SetVolume>(mute)(this, 0.0, std::ptr::null());
                debug_log("[title] original movie audio muted");
            }
            match player::opened(this) {
                Ok(()) => start_video(),
                Err(e) => {
                    debug_log(&format!("[title] {e}"));
                    set_status(Status::Failed(e));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests;
