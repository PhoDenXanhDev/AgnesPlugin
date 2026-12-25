use std::ffi::{c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::low_render::should_hide;
use crate::telemetry::{debug_log, find_method_addr, il2cpp_lookup, resolve_class, Api};

mod math;
pub(crate) use math::*;

mod settings;
pub(crate) use settings::*;

mod bindings;
use bindings::*;

const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];
const GAME_IMAGES: [&str; 2] = ["umamusume", "umamusume.dll"];

pub(crate) const VK_SHIFT: u16 = 0x10;
pub(crate) const VK_CONTROL: u16 = 0x11;
pub(crate) const VK_SPACE: u16 = 0x20;
pub(crate) const VK_LEFT: u16 = 0x25;
pub(crate) const VK_UP: u16 = 0x26;
pub(crate) const VK_RIGHT: u16 = 0x27;
pub(crate) const VK_DOWN: u16 = 0x28;
pub(crate) const VK_F8: u16 = 0x77;
pub(crate) const VK_LCONTROL: u16 = 0xA2;
pub(crate) const VK_RCONTROL: u16 = 0xA3;

pub(crate) const VK_OEM_4: u16 = 0xDB;
pub(crate) const VK_OEM_6: u16 = 0xDD;

pub(crate) const TOGGLE_KEY: u16 = VK_F8;
const KEY_MODE: u16 = b'F' as u16;
const KEY_RESET: u16 = b'R' as u16;
const KEY_FOV_WIDE: u16 = b'Q' as u16;
const KEY_FOV_NARROW: u16 = b'E' as u16;

pub(crate) const CONTROL_KEYS: [u16; 17] = [
    b'W' as u16,
    b'A' as u16,
    b'S' as u16,
    b'D' as u16,
    KEY_RESET,
    KEY_MODE,
    KEY_FOV_WIDE,
    KEY_FOV_NARROW,
    VK_OEM_4,
    VK_OEM_6,
    VK_UP,
    VK_DOWN,
    VK_LEFT,
    VK_RIGHT,
    VK_SPACE,
    VK_CONTROL,
    VK_LCONTROL,
];

const FREE_MODE: bool = cfg!(windows);

const NEAR_FIRST_PERSON: f32 = 0.03;
const NEAR_FREE: f32 = 0.1;
const FAR_MIN: f32 = 1500.0;

const SKIP_CAMERA_NAMES: [&str; 5] = ["Capture", "FavoriteHorse", "OwnedHorse", "CutIn", "Multi"];
const RACE_STATE_RESULT: i32 = 6;

const RACE_STATE_GATE_IN: i32 = 2;
const SCENE_RACE: i32 = 3;
const VIEW_RACE_MAIN: i32 = 400;

const GAME_FOV_MIN: f32 = 15.0;
const FOV_FALLBACK: f32 = 60.0;
const FOV_MIN: f32 = 5.0;
const FOV_MAX: f32 = 120.0;

const FOV_RATE: f32 = 30.0;

const FP_NUDGE_SPEED: f32 = 0.25;

static WANTED: AtomicBool = AtomicBool::new(false);
static MODE: AtomicU8 = AtomicU8::new(Mode::Free as u8);
static FLIP: AtomicBool = AtomicBool::new(false);
static BLOCK_HACHIMI: AtomicBool = AtomicBool::new(false);
static BLOCK_LOW_RENDER: AtomicBool = AtomicBool::new(false);

static MOVE_SPEED: AtomicU32 = AtomicU32::new(0x4000_0000);
static LOOK_SPEED: AtomicU32 = AtomicU32::new(0x42b4_0000);

static FOV_NOW: AtomicU32 = AtomicU32::new(0);
static FOV_SET: AtomicU32 = AtomicU32::new(0);

static CONTROLLED: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static HOOK_TRIED: AtomicBool = AtomicBool::new(false);
static ORIG_PRECULL: AtomicUsize = AtomicUsize::new(0);

static TARGET_LABEL: Mutex<String> = Mutex::new(String::new());

static IN_RACE: AtomicBool = AtomicBool::new(false);

static PENDING_STEP: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

static SYNC_POSTED: AtomicBool = AtomicBool::new(false);

static HIDE_HEAD: AtomicBool = AtomicBool::new(true);

static FACE_OFFSET: AtomicU32 = AtomicU32::new(0x3df5_c28f);
static ORIG_MULTI: AtomicUsize = AtomicUsize::new(0);
static MULTI_BLOCKED: AtomicUsize = AtomicUsize::new(0);
static RACE_FIRST_PERSON: AtomicBool = AtomicBool::new(false);

static AUTO_IN_RACE: AtomicBool = AtomicBool::new(false);

static AUTO_ON: AtomicBool = AtomicBool::new(false);

static WAS_IN_RACE: AtomicBool = AtomicBool::new(false);

static FP_TURN_SPEED: AtomicU32 = AtomicU32::new(0x42b4_0000);

static FAST_MULT: AtomicU32 = AtomicU32::new(0x4080_0000);

static HEAD_OFFSET: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];

static FOV_SAVED: AtomicU32 = AtomicU32::new(0);

static USE_GAME_FOV: AtomicBool = AtomicBool::new(false);

static SAVE_PENDING: AtomicBool = AtomicBool::new(false);

static SAVE_ERROR: Mutex<Option<String>> = Mutex::new(None);
static LAST_RACE_STATE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(i32::MIN);

static STATE: Mutex<State> = Mutex::new(State {
    fns: None,
    frame: -1,
    last_frame_at: None,
    last_rig_at: None,
    seen: Vec::new(),
    primary: 0,
    pose: None,
    start: None,
    fov: None,
    out: None,
    head_offset: HeadOffset { yaw: 0.0, pitch: 0.0, pos: Vec3::new(0.0, 0.0, 0.0) },
    head: Head { model: 0, head: 0, eye_l: 0, eye_r: 0 },
    target_index: 0,
    hidden_heads: Vec::new(),
    originals: Vec::new(),
    skip_cache: Vec::new(),
    race_classes: Vec::new(),
    ui: [0; 5],
    active_last_frame: false,
    keys_prev: [false; 4],
    adjusting: false,
    changing_prev: false,
    fields: Vec::new(),
});

#[cfg(windows)]
extern "system" {
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Free = 0,
    FirstPerson = 1,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct RaceActions {
    pub(crate) turn_on: bool,
    pub(crate) turn_off: bool,
    pub(crate) first_person: bool,
}

#[derive(Clone, Copy)]
struct Original {
    handle: u32,
    cam: usize,
    pos: Vec3,
    rot: Quat,
    fov: f32,
    near: f32,
    far: f32,
}

#[derive(Clone, Copy, Default)]
struct Head {
    model: usize,
    head: usize,
    eye_l: usize,
    eye_r: usize,
}

struct State {
    fns: Option<Fns>,
    frame: i32,
    last_frame_at: Option<std::time::Instant>,

    last_rig_at: Option<std::time::Instant>,

    seen: Vec<(usize, f32)>,

    primary: usize,

    pose: Option<Pose>,

    start: Option<(Pose, f32)>,
    fov: Option<f32>,

    out: Option<(Vec3, Quat, f32)>,
    head_offset: HeadOffset,

    head: Head,
    target_index: usize,

    hidden_heads: Vec<u32>,

    originals: Vec<Original>,

    skip_cache: Vec<(usize, bool)>,

    race_classes: Vec<(usize, bool)>,
    ui: [usize; 5],
    active_last_frame: bool,

    keys_prev: [bool; 4],

    adjusting: bool,
    changing_prev: bool,

    fields: Vec<((usize, &'static str), Option<usize>)>,
}

impl State {
    unsafe fn field_ptr(&mut self, f: &Fns, obj: *mut c_void, name: &'static str) -> *mut c_void {
        if obj.is_null() {
            return std::ptr::null_mut();
        }
        let class = (f.get_class)(obj) as usize;
        let offset = match self.fields.iter().find(|(k, _)| *k == (class, name)) {
            Some((_, off)) => *off,
            None => {
                let off = CString::new(name).ok().and_then(|name_c| {
                    let mut k = class as *mut c_void;
                    while !k.is_null() {
                        let info = (f.field_from_name)(k, name_c.as_ptr());
                        if !info.is_null() {
                            return Some((f.field_offset)(info));
                        }
                        k = (f.parent)(k);
                    }
                    None
                });
                self.fields.push(((class, name), off));
                off
            }
        };
        match offset {
            Some(off) => *((obj as *const u8).add(off) as *const *mut c_void),
            None => std::ptr::null_mut(),
        }
    }
}

pub(crate) fn is_control_key(vk: u16) -> bool {
    CONTROL_KEYS.contains(&vk) || vk == VK_RCONTROL
}

pub(crate) fn key_name(vk: u16) -> String {
    match vk {
        VK_UP => "Up".into(),
        VK_DOWN => "Down".into(),
        VK_LEFT => "Left".into(),
        VK_RIGHT => "Right".into(),
        VK_SPACE => "Space".into(),
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => "Ctrl".into(),
        VK_F8 => "F8".into(),
        VK_OEM_4 => "[".into(),
        VK_OEM_6 => "]".into(),
        v if (b'A' as u16..=b'Z' as u16).contains(&v) => (v as u8 as char).to_string(),
        v => format!("VK {v}"),
    }
}

pub(crate) fn wanted() -> bool {
    WANTED.load(Ordering::Relaxed)
}

fn mode_allowed(mode: Mode, free_mode: bool) -> bool {
    free_mode || mode == Mode::FirstPerson
}

pub(crate) fn effective() -> bool {
    WANTED.load(Ordering::Relaxed) && mode_allowed(mode(), FREE_MODE) && !BLOCK_HACHIMI.load(Ordering::Relaxed) && !BLOCK_LOW_RENDER.load(Ordering::Relaxed)
}

pub(crate) fn blocked_by_hachimi() -> bool {
    BLOCK_HACHIMI.load(Ordering::Relaxed)
}

pub(crate) fn blocked_by_low_render() -> bool {
    BLOCK_LOW_RENDER.load(Ordering::Relaxed)
}

pub(crate) fn hooked() -> bool {
    HOOKED.load(Ordering::Relaxed)
}

pub(crate) fn controlled() -> usize {
    CONTROLLED.load(Ordering::Relaxed)
}

pub(crate) fn mode() -> Mode {
    if MODE.load(Ordering::Relaxed) == Mode::FirstPerson as u8 {
        Mode::FirstPerson
    } else {
        Mode::Free
    }
}

pub(crate) fn hide_head() -> bool {
    HIDE_HEAD.load(Ordering::Relaxed)
}

pub(crate) fn set_hide_head(on: bool) {
    if HIDE_HEAD.swap(on, Ordering::Relaxed) != on {
        post_sync();
        save_settings();
    }
}

pub(crate) fn face_offset() -> f32 {
    f32::from_bits(FACE_OFFSET.load(Ordering::Relaxed))
}

pub(crate) fn set_face_offset(v: f32) {
    FACE_OFFSET.store(v.clamp(0.0, 0.5).to_bits(), Ordering::Relaxed);
}

pub(crate) fn multi_blocked() -> usize {
    MULTI_BLOCKED.load(Ordering::Relaxed)
}

pub(crate) fn first_person_available() -> bool {
    IN_RACE.load(Ordering::Relaxed)
}

pub(crate) fn set_mode(mode: Mode) {
    if mode == Mode::FirstPerson && !first_person_available() {
        debug_log("[freecam] first person: race only (not in Race / RaceMain)");
        return;
    }
    if MODE.swap(mode as u8, Ordering::Relaxed) != mode as u8 {
        post_sync();
        debug_log(match mode {
            Mode::Free => "[freecam] mode: free",
            Mode::FirstPerson => "[freecam] mode: first person",
        });
    }
}

pub(crate) fn step_character(step: i32) {
    PENDING_STEP.store(step, Ordering::Relaxed);
    post_sync();
}

pub(crate) fn first_person_running() -> bool {
    effective() && first_person_available() && mode() == Mode::FirstPerson
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn first_person_on() -> bool {
    wanted() && mode() == Mode::FirstPerson
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn set_first_person(on: bool) {
    if !on {
        set_wanted(false);
        set_mode(Mode::Free);
    } else if first_person_available() {
        set_mode(Mode::FirstPerson);
        set_wanted(true);
    }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn first_person_in_races() -> bool {
    auto_in_race() && race_first_person()
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn set_first_person_in_races(on: bool) {
    AUTO_IN_RACE.store(on, Ordering::Relaxed);
    RACE_FIRST_PERSON.store(on, Ordering::Relaxed);
    save_settings();
}

pub(crate) fn flip() -> bool {
    FLIP.load(Ordering::Relaxed)
}

pub(crate) fn set_flip(on: bool) {
    if FLIP.swap(on, Ordering::Relaxed) != on {
        save_settings();
    }
}

pub(crate) fn race_first_person() -> bool {
    RACE_FIRST_PERSON.load(Ordering::Relaxed)
}

pub(crate) fn set_race_first_person(on: bool) {
    if RACE_FIRST_PERSON.swap(on, Ordering::Relaxed) != on {
        save_settings();
    }
}

pub(crate) fn auto_in_race() -> bool {
    AUTO_IN_RACE.load(Ordering::Relaxed)
}

pub(crate) fn set_auto_in_race(on: bool) {
    if AUTO_IN_RACE.swap(on, Ordering::Relaxed) != on {
        save_settings();
    }
}

pub(crate) fn watching() -> bool {
    wanted() || auto_in_race()
}

pub(crate) fn save_error() -> Option<String> {
    SAVE_ERROR.lock().map(|e| e.clone()).unwrap_or_default()
}

pub(crate) fn fp_turn_speed() -> f32 {
    f32::from_bits(FP_TURN_SPEED.load(Ordering::Relaxed))
}

pub(crate) fn set_fp_turn_speed(v: f32) {
    FP_TURN_SPEED.store(v.clamp(5.0, 360.0).to_bits(), Ordering::Relaxed);
}

pub(crate) fn fast_multiplier() -> f32 {
    f32::from_bits(FAST_MULT.load(Ordering::Relaxed))
}

pub(crate) fn set_fast_multiplier(v: f32) {
    FAST_MULT.store(v.clamp(1.0, 10.0).to_bits(), Ordering::Relaxed);
}

pub(crate) fn head_offset() -> Vec3 {
    let g = |i: usize| f32::from_bits(HEAD_OFFSET[i].load(Ordering::Relaxed));
    Vec3::new(g(0), g(1), g(2))
}

pub(crate) fn set_head_offset(v: Vec3) {
    for (i, x) in [v.x, v.y, v.z].into_iter().enumerate() {
        HEAD_OFFSET[i].store(x.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

pub(crate) fn saved_fov() -> Option<f32> {
    let bits = FOV_SAVED.load(Ordering::Relaxed);
    (bits != 0).then(|| f32::from_bits(bits))
}

pub(crate) fn use_game_fov() {
    FOV_SAVED.store(0, Ordering::Relaxed);
    USE_GAME_FOV.store(true, Ordering::Relaxed);
    save_settings();
}

pub(crate) fn sane_game_fov(fov: f32) -> f32 {
    if fov.is_finite() && fov >= GAME_FOV_MIN {
        fov.min(FOV_MAX)
    } else {
        FOV_FALLBACK
    }
}

pub(crate) fn race_transition(
    was: bool,
    now: bool,
    race_first_person: bool,
    auto_in_race: bool,
    wanted: bool,
    auto_on: bool,
    finished_in_first_person: bool,
) -> RaceActions {
    let mut act = RaceActions::default();
    if now && !was {
        act.turn_on = auto_in_race && !wanted;
        act.first_person = race_first_person && (wanted || act.turn_on);
    } else if was && !now {
        act.turn_off = wanted && (auto_on || finished_in_first_person);
    }
    act
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RaceState {
    Unreadable,
    NotReady,
    At(i32),
}

pub(crate) fn race_running(in_race_view: bool, state: RaceState) -> bool {
    in_race_view
        && match state {
            RaceState::Unreadable => true,
            RaceState::NotReady => false,
            RaceState::At(s) => (RACE_STATE_GATE_IN..RACE_STATE_RESULT).contains(&s),
        }
}

fn race_state_name(state: i32) -> &'static str {
    match state {
        -1 => "Null",
        0 => "Init",
        1 => "MemberList",
        2 => "GateIn",
        3 => "WaitStartDash",
        4 => "Race",
        5 => "OverRun",
        6 => "OverRunResult",
        7 => "WinningCircleInit",
        8 => "WinningCircle",
        9 => "End",
        _ => "?",
    }
}

pub(crate) fn target_label() -> String {
    TARGET_LABEL.lock().map(|s| s.clone()).unwrap_or_default()
}

pub(crate) fn fov() -> Option<f32> {
    let bits = FOV_NOW.load(Ordering::Relaxed);
    (bits != 0).then(|| f32::from_bits(bits))
}

pub(crate) fn set_fov(fov: f32) {
    let v = fov.clamp(FOV_MIN, FOV_MAX).to_bits();
    FOV_SET.store(v, Ordering::Relaxed);
    FOV_SAVED.store(v, Ordering::Relaxed);
}

pub(crate) fn speeds() -> (f32, f32) {
    (f32::from_bits(MOVE_SPEED.load(Ordering::Relaxed)), f32::from_bits(LOOK_SPEED.load(Ordering::Relaxed)))
}

pub(crate) fn set_speeds(move_speed: f32, look_speed: f32) {
    MOVE_SPEED.store(move_speed.clamp(0.1, 50.0).to_bits(), Ordering::Relaxed);
    LOOK_SPEED.store(look_speed.clamp(5.0, 360.0).to_bits(), Ordering::Relaxed);
}

pub(crate) fn set_blocks(hachimi_free_camera: bool, low_render: bool) {
    BLOCK_HACHIMI.store(hachimi_free_camera, Ordering::Relaxed);
    if hachimi_wins() && wanted() {
        debug_log("[freecam] Hachimi's free camera is on: turning the plugin's off");
        set_wanted(false);
    }
    BLOCK_LOW_RENDER.store(low_render, Ordering::Relaxed);
}

fn hachimi_wins() -> bool {
    cfg!(not(target_os = "android")) && blocked_by_hachimi()
}

pub(crate) fn set_wanted(on: bool) {
    if on && hachimi_wins() {
        return;
    }
    if WANTED.swap(on, Ordering::Relaxed) == on {
        return;
    }
    AUTO_ON.store(false, Ordering::Relaxed);
    post_sync();
    debug_log(if on { "[freecam] on" } else { "[freecam] off" });
    if on && !HOOK_TRIED.load(Ordering::Relaxed) {
        crate::runtime::post_to_main(|| unsafe { install_once() });
    }
}

unsafe fn install_once() {
    let api = crate::telemetry::API;
    let Some(api) = api.as_ref() else { return };
    if !HOOK_TRIED.swap(true, Ordering::AcqRel) {
        install(api);
    }
}

#[cfg(windows)]
pub(super) fn need_hook() {
    if !HOOK_TRIED.load(Ordering::Relaxed) {
        crate::runtime::post_to_main(|| unsafe { install_once() });
    }
}

pub(crate) fn toggle() {
    set_wanted(!wanted());
}

pub(crate) fn swallows_key(vk: u16) -> bool {
    effective() && is_control_key(vk)
}

unsafe fn install(api: &Api) {
    let Some(fns) = resolve(api) else {
        debug_log("[freecam] Unity functions missing: free camera unavailable");
        return;
    };
    STATE.lock().unwrap_or_else(|e| e.into_inner()).fns = Some(fns);
    let Some(addr) = UNITY_IMAGES.iter().find_map(|img| find_method_addr(api, img, "UnityEngine", "Camera", "FireOnPreCull", 1))
    else {
        debug_log("[freecam] Camera.FireOnPreCull not found");
        return;
    };
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, fire_on_pre_cull as *mut c_void);
    if ret.is_null() {
        debug_log("[freecam] Camera.FireOnPreCull hook FAILED");
        return;
    }
    ORIG_PRECULL.store(ret as usize, Ordering::Release);
    HOOKED.store(true, Ordering::Relaxed);
    debug_log(&format!("[freecam] Camera.FireOnPreCull hooked at 0x{addr:x}"));
    install_multi_hook(api, interceptor);
}

unsafe fn install_multi_hook(api: &Api, interceptor: *const c_void) {
    let Some(addr) = GAME_IMAGES.iter().find_map(|img| {
        find_method_addr(api, img, "Gallop", "RaceCourseCameraEvent", "UpdateMultiCameraControlParams", 1)
    }) else {
        debug_log("[freecam] RaceCourseCameraEvent.UpdateMultiCameraControlParams not found");
        return;
    };
    let ret = (api.interceptor_hook)(interceptor, addr as *mut c_void, update_multi_camera as *mut c_void);
    if ret.is_null() {
        debug_log("[freecam] RaceCourseCameraEvent.UpdateMultiCameraControlParams hook FAILED");
        return;
    }
    ORIG_MULTI.store(ret as usize, Ordering::Release);
    debug_log(&format!("[freecam] RaceCourseCameraEvent.UpdateMultiCameraControlParams hooked at 0x{addr:x}"));
}

unsafe extern "C" fn update_multi_camera(this: *mut c_void, finished: bool, method: *const c_void) -> bool {
    let orig = ORIG_MULTI.load(Ordering::Acquire);
    if orig == 0 {
        return false;
    }
    let result = std::mem::transmute::<usize, MultiFn>(orig)(this, finished, method);
    if result && effective() && IN_RACE.load(Ordering::Relaxed) {
        if MULTI_BLOCKED.fetch_add(1, Ordering::Relaxed) == 0 {
            debug_log("[freecam] race multi camera (split view) blocked");
        }
        return false;
    }
    result
}

unsafe fn il2cpp_string(s: *mut c_void) -> String {
    if s.is_null() {
        return String::new();
    }
    let len = *((s as *const u8).add(0x10) as *const i32);
    if len <= 0 || len > 512 {
        return String::new();
    }
    String::from_utf16_lossy(std::slice::from_raw_parts((s as *const u8).add(0x14) as *const u16, len as usize))
}

unsafe fn object_name(f: &Fns, obj: *mut c_void) -> String {
    match f.name {
        Some(name_fn) if !obj.is_null() => il2cpp_string(name_fn(obj, std::ptr::null())),
        _ => String::new(),
    }
}

#[cfg(windows)]
fn key_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

#[cfg(windows)]
fn keyboard_ours() -> bool {
    if crate::overlay::is_typing() {
        return false;
    }
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid == std::process::id()
    }
}

#[cfg(windows)]
fn read_input() -> Input {
    let axis = |pos: u16, neg: u16| (key_down(pos) as i32 - key_down(neg) as i32) as f32;
    Input {
        forward: axis(b'W' as u16, b'S' as u16),
        right: axis(b'D' as u16, b'A' as u16),
        up: axis(VK_SPACE, VK_CONTROL),
        yaw: axis(VK_RIGHT, VK_LEFT),
        pitch: axis(VK_DOWN, VK_UP),
        fov: axis(KEY_FOV_WIDE, KEY_FOV_NARROW),
        fast: key_down(VK_SHIFT),
    }
}

#[cfg(not(windows))]
fn key_down(_vk: u16) -> bool {
    false
}

#[cfg(not(windows))]
fn keyboard_ours() -> bool {
    false
}

#[cfg(not(windows))]
fn read_input() -> Input {
    Input::default()
}

unsafe fn is_rig(f: &Fns, st: &mut State, cam: *mut c_void) -> bool {
    if st.ui.contains(&(cam as usize)) {
        return false;
    }
    let mask = (f.culling_mask)(cam, std::ptr::null()) as u32;
    if !should_hide(mask, true) {
        return false;
    }
    let mut rect = [0f32; 4];
    (f.get_rect)(cam, rect.as_mut_ptr() as *mut c_void, std::ptr::null());
    let full = |v: f32, want: f32| (v - want).abs() < 0.01;
    if !(full(rect[0], 0.0) && full(rect[1], 0.0) && full(rect[2], 1.0) && full(rect[3], 1.0)) {
        return false;
    }
    let key = cam as usize;
    let skip = match st.skip_cache.iter().find(|c| c.0 == key) {
        Some(c) => c.1,
        None => {
            let name = object_name(f, cam);
            let skip = SKIP_CAMERA_NAMES.iter().any(|n| name.contains(n));
            if skip {
                debug_log(&format!("[freecam] leaving camera '{name}' to the game"));
            }
            if st.skip_cache.len() > 256 {
                st.skip_cache.clear();
            }
            st.skip_cache.push((key, skip));
            skip
        }
    };
    !skip
}

unsafe fn is_race_model(f: &Fns, st: &mut State, model: usize) -> bool {
    let class = (f.get_class)(model as *mut c_void) as usize;
    if let Some(c) = st.race_classes.iter().find(|c| c.0 == class) {
        return c.1;
    }
    let mut k = class as *mut c_void;
    let mut race = false;
    while !k.is_null() {
        let name = (f.class_name)(k);
        if !name.is_null() && std::ffi::CStr::from_ptr(name).to_bytes() == b"RaceModelController" {
            race = true;
            break;
        }
        k = (f.parent)(k);
    }
    st.race_classes.push((class, race));
    race
}

unsafe fn world_pose(f: &Fns, tr: *mut c_void) -> (Vec3, Quat) {
    let mut pos = Vec3::default();
    let mut rot = Quat::default();
    (f.get_position)(tr, &mut pos as *mut Vec3 as *mut c_void, std::ptr::null());
    (f.get_rotation)(tr, &mut rot as *mut Quat as *mut c_void, std::ptr::null());
    (pos, rot)
}

unsafe fn alive(f: &Fns, obj: usize) -> bool {
    obj != 0 && (f.alive)(obj as *mut c_void, std::ptr::null())
}

unsafe fn models(f: &Fns, st: &mut State) -> Vec<usize> {
    if f.updater_class == 0 {
        return Vec::new();
    }
    let updater = (f.singleton)(f.updater_class as *mut c_void);
    if updater.is_null() {
        return Vec::new();
    }
    let arr = st.field_ptr(f, updater, "_executeArray");
    if arr.is_null() {
        return Vec::new();
    }
    let len = (*((arr as *const u8).add(0x18) as *const usize)).min(512);
    let items = (arr as *const u8).add(0x20) as *const usize;
    (0..len).map(|i| *items.add(i)).filter(|m| alive(f, *m)).collect()
}

unsafe fn find_transform(f: &Fns, model: usize, name: &str) -> usize {
    let class = (f.get_class)(model as *mut c_void);
    let mut k = class;
    let mut m: *mut c_void = std::ptr::null_mut();
    while !k.is_null() && m.is_null() {
        m = (f.method_from_name)(k, c"FindTransform".as_ptr(), 1);
        k = (f.parent)(k);
    }
    let Ok(name_c) = CString::new(name) else { return 0 };
    if m.is_null() {
        return 0;
    }
    let s = (f.string_new)(name_c.as_ptr());
    let mut args = [s];
    let mut exc: *mut c_void = std::ptr::null_mut();
    let ret = (f.invoke)(m, model as *mut c_void, args.as_mut_ptr(), &mut exc);
    if exc.is_null() {
        ret as usize
    } else {
        0
    }
}

unsafe fn show_heads(f: &Fns, st: &mut State) {
    for h in std::mem::take(&mut st.hidden_heads) {
        let go = (f.gc_target)(h);
        if alive(f, go as usize) {
            (f.set_active)(go, true, std::ptr::null());
        }
        (f.gc_free)(h);
    }
}

unsafe fn hide_heads(f: &Fns, st: &mut State, model: usize) {
    let mut owner = st.field_ptr(f, model as *mut c_void, "_ownerObject");
    if owner.is_null() {
        owner = (f.get_game_object)(model as *mut c_void, std::ptr::null());
    }
    if !alive(f, owner as usize) {
        return;
    }
    let Some(tr) = Some((f.go_transform)(owner, std::ptr::null())).filter(|t| !t.is_null()) else { return };
    let count = (f.child_count)(tr, std::ptr::null()).clamp(0, 256);
    for i in 0..count {
        let child = (f.get_child)(tr, i, std::ptr::null());
        if child.is_null() {
            continue;
        }
        let go = (f.get_game_object)(child, std::ptr::null());
        if go.is_null() || !(f.active_self)(go, std::ptr::null()) {
            continue;
        }
        let name = object_name(f, go);
        if name == "M_Hair" || name == "M_Face" {
            (f.set_active)(go, false, std::ptr::null());
            st.hidden_heads.push((f.gc_weak)(go, false));
        }
    }
}

unsafe fn update_target(f: &Fns, st: &mut State, step: i32) {
    let all = models(f, st);
    let list: Vec<usize> = all.into_iter().filter(|m| is_race_model(f, st, *m)).collect();
    if list.is_empty() {
        if st.head.model != 0 {
            show_heads(f, st);
            st.head = Head::default();
            *TARGET_LABEL.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
        }
        return;
    }
    let current = list.iter().position(|m| *m == st.head.model);
    if step == 0 && current.is_some() && alive(f, st.head.head) {
        return;
    }

    let n = list.len() as i32;
    let start = current.unwrap_or(st.target_index.min(list.len() - 1)) as i32;
    let dir = if step < 0 { -1 } else { 1 };
    let first = if step == 0 { start } else { start + dir };
    let found = (0..n).map(|k| (first + k * dir).rem_euclid(n) as usize).find_map(|i| {
        let head = find_transform(f, list[i], "Head");
        (head != 0).then_some((i, head))
    });
    let Some((index, head)) = found else {
        if st.head.model != 0 {
            show_heads(f, st);
            st.head = Head::default();
            *TARGET_LABEL.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
        }
        return;
    };
    st.target_index = index;
    let model = list[index];
    if model == st.head.model && alive(f, st.head.head) {
        return;
    }
    show_heads(f, st);

    st.head_offset.yaw = 0.0;
    st.head_offset.pitch = 0.0;
    st.head = Head { model, head, eye_l: find_transform(f, model, "Eye_L"), eye_r: find_transform(f, model, "Eye_R") };
    if hide_head() {
        hide_heads(f, st, model);
    }
    let mut owner = st.field_ptr(f, model as *mut c_void, "_ownerObject");
    if owner.is_null() {
        owner = (f.get_game_object)(model as *mut c_void, std::ptr::null());
    }
    let label = format!("{}/{} {}", index + 1, list.len(), object_name(f, owner));
    debug_log(&format!("[freecam] first person: {label}"));
    *TARGET_LABEL.lock().unwrap_or_else(|e| e.into_inner()) = label;
}

unsafe fn head_pose(f: &Fns, h: &Head) -> Option<(Vec3, Quat)> {
    if !alive(f, h.head) {
        return None;
    }
    let (head_pos, head_rot) = world_pose(f, h.head as *mut c_void);
    let eye = if alive(f, h.eye_l) && alive(f, h.eye_r) {
        world_pose(f, h.eye_l as *mut c_void).0.mid(world_pose(f, h.eye_r as *mut c_void).0)
    } else {
        head_pos
    };
    Some((eye, head_rot))
}

unsafe fn restore_all(f: &Fns, st: &mut State) {
    for o in std::mem::take(&mut st.originals) {
        let cam = (f.gc_target)(o.handle);
        if alive(f, cam as usize) {
            let tr = (f.get_transform)(cam, std::ptr::null());
            if !tr.is_null() {
                (f.set_pose)(tr, &o.pos, &o.rot, std::ptr::null());
            }
            (f.set_fov)(cam, o.fov, std::ptr::null());
            (f.set_near)(cam, o.near, std::ptr::null());
            (f.set_far)(cam, o.far, std::ptr::null());
        }
        (f.gc_free)(o.handle);
    }
    st.skip_cache.clear();
    st.pose = None;
    st.start = None;
    st.fov = None;
    st.out = None;
    st.primary = 0;
    st.seen.clear();
    CONTROLLED.store(0, Ordering::Relaxed);
    FOV_NOW.store(0, Ordering::Relaxed);
    post_sync();
}

fn post_sync() {
    if !SYNC_POSTED.swap(true, Ordering::AcqRel) {
        let posted = crate::runtime::post_to_main(|| {
            SYNC_POSTED.store(false, Ordering::Release);
            sync_on_main();
        });
        if !posted {
            SYNC_POSTED.store(false, Ordering::Release);
        }
    }
}

/// Tracks the race state, picks the first-person character and hides or shows heads. Runs outside
/// rendering: SetActive inside PreCull breaks the engine while it iterates cameras and renderers.
pub(crate) fn sync_on_main() {
    let _ = std::panic::catch_unwind(|| unsafe {
        let ids = crate::screen::scene_view_ids();
        let in_race_view = ids == Some((SCENE_RACE, VIEW_RACE_MAIN));
        if in_race_view && watching() {
            install_once();
        }
        let state = if in_race_view {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            match st.fns {
                Some(f) => race_state(&f, &mut st),
                None => RaceState::Unreadable,
            }
        } else {
            RaceState::NotReady
        };
        let logged = match state {
            RaceState::At(s) => s,
            RaceState::NotReady => i32::MIN,
            RaceState::Unreadable => i32::MAX,
        };
        if in_race_view && LAST_RACE_STATE.swap(logged, Ordering::Relaxed) != logged {
            match state {
                RaceState::At(s) => debug_log(&format!("[freecam] race state: {} ({s})", race_state_name(s))),
                RaceState::NotReady => debug_log("[freecam] race state: not ready"),
                RaceState::Unreadable => debug_log("[freecam] race state: unreadable (view only)"),
            }
        } else if !in_race_view {
            LAST_RACE_STATE.store(i32::MIN, Ordering::Relaxed);
        }
        let in_race = race_running(in_race_view, state);
        IN_RACE.store(in_race, Ordering::Relaxed);
        let was = WAS_IN_RACE.swap(in_race, Ordering::Relaxed);
        let finished_fp = in_race_view && mode() == Mode::FirstPerson;
        let act = race_transition(
            was,
            in_race,
            race_first_person(),
            auto_in_race() && !hachimi_wins(),
            wanted(),
            AUTO_ON.load(Ordering::Relaxed),
            finished_fp,
        );
        if act.turn_on {
            set_wanted(true);
            AUTO_ON.store(true, Ordering::Relaxed);
            debug_log("[freecam] race: auto on (saved setting)");
        }
        if act.first_person && MODE.swap(Mode::FirstPerson as u8, Ordering::Relaxed) != Mode::FirstPerson as u8 {
            debug_log("[freecam] race: first person (saved setting)");
        }
        if act.turn_off {
            set_wanted(false);
            debug_log(if in_race_view {
                "[freecam] race finished (results): camera back to the game"
            } else {
                "[freecam] race: auto off"
            });
        }
        if !in_race && mode() == Mode::FirstPerson {
            MODE.store(Mode::Free as u8, Ordering::Relaxed);
            let (scene, view) = ids.unwrap_or((-1, -1));
            let why = if in_race_view { "race finished" } else { "not in race" };
            debug_log(&format!("[freecam] first person: {why} ({scene}:{view}), back to free"));
        }
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(f) = st.fns else { return };
        let step = PENDING_STEP.swap(0, Ordering::Relaxed).signum();
        if effective() && in_race && mode() == Mode::FirstPerson {
            update_target(&f, &mut st, step);
            if !hide_head() && !st.hidden_heads.is_empty() {
                show_heads(&f, &mut st);
            } else if hide_head() && st.hidden_heads.is_empty() && st.head.model != 0 {
                let model = st.head.model;
                hide_heads(&f, &mut st, model);
            }
        } else if st.head.model != 0 || !st.hidden_heads.is_empty() {
            show_heads(&f, &mut st);
            st.head = Head::default();
            *TARGET_LABEL.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
        }
    });
}

unsafe fn race_state(f: &Fns, st: &mut State) -> RaceState {
    if f.race_manager_class == 0 {
        return RaceState::Unreadable;
    }
    let manager = (f.singleton)(f.race_manager_class as *mut c_void);
    if manager.is_null() || !(f.alive)(manager, std::ptr::null()) {
        return RaceState::NotReady;
    }
    if st.field_ptr(f, manager, "_fsm").is_null() {
        return RaceState::NotReady;
    }
    let mut k = (f.get_class)(manager);
    let mut m: *mut c_void = std::ptr::null_mut();
    while !k.is_null() && m.is_null() {
        m = (f.method_from_name)(k, c"get_State".as_ptr(), 0);
        k = (f.parent)(k);
    }
    if m.is_null() {
        return RaceState::Unreadable;
    }
    let mut exc: *mut c_void = std::ptr::null_mut();
    let boxed = (f.invoke)(m, manager, std::ptr::null_mut(), &mut exc);
    if !exc.is_null() || boxed.is_null() {
        return RaceState::NotReady;
    }
    let data = match f.unbox {
        Some(unbox) => unbox(boxed) as *const u8,
        None => (boxed as *const u8).add(0x10),
    };
    RaceState::At(*(data as *const i32))
}

unsafe fn changing_view(f: &Fns) -> bool {
    if f.scene_class == 0 {
        return false;
    }
    let manager = (f.singleton)(f.scene_class as *mut c_void);
    if manager.is_null() {
        return false;
    }
    let get = |g: Option<BoolFn>| g.is_some_and(|g| g(manager, std::ptr::null()));
    get(f.run_change_view) || get(f.run_change_scene)
}

/// Once per rendered frame: picks the primary camera, reads the keys, steps the pose and computes the
/// pose every camera gets in this frame.
unsafe fn new_frame(f: &Fns, st: &mut State) {
    let now = std::time::Instant::now();
    let dt = st.last_frame_at.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
    st.last_frame_at = Some(now);
    CONTROLLED.store(st.seen.len(), Ordering::Relaxed);
    if !st.seen.is_empty() {
        st.last_rig_at = Some(now);
    }
    if let Some(&(cam, _)) = st.seen.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
        st.primary = cam;
    }
    st.seen.clear();

    let changing = changing_view(f);
    let stale = st.last_rig_at.is_some_and(|t| now.duration_since(t).as_secs_f32() > 1.0);
    if (st.changing_prev && !changing) || stale {
        st.skip_cache.clear();
        st.pose = None;
        st.fov = None;
        st.last_rig_at = None;
    }
    st.changing_prev = changing;
    let api = crate::telemetry::API;
    if let Some(api) = api.as_ref() {
        st.ui = super::low_render::ui_cameras(api);
    }

    let ours = keyboard_ours();
    let input = if ours { read_input() } else { Input::default() };
    let pressed = if ours { [key_down(KEY_RESET), key_down(KEY_MODE), key_down(VK_OEM_4), key_down(VK_OEM_6)] } else { [false; 4] };
    let edge = |i: usize| pressed[i] && !st.keys_prev[i];
    let (reset, mode_key, prev_key, next_key) = (edge(0), edge(1), edge(2), edge(3));
    st.keys_prev = pressed;
    if mode_key {
        set_mode(if mode() == Mode::Free { Mode::FirstPerson } else { Mode::Free });
    }
    if (prev_key || next_key) && mode() == Mode::FirstPerson {
        step_character(if next_key { 1 } else { -1 });
    }
    let (move_speed, look_speed) = speeds();

    if USE_GAME_FOV.swap(false, Ordering::Relaxed) {
        let game = st.originals.iter().find(|o| o.cam == st.primary).map(|o| sane_game_fov(o.fov));
        if let Some(game) = game {
            st.fov = Some(game);
        }
    }
    let requested = FOV_SET.swap(0, Ordering::Relaxed);
    if let Some(fov) = st.fov.as_mut() {
        if requested != 0 {
            *fov = f32::from_bits(requested);
        }
        if input.fov != 0.0 {
            *fov = step_fov(*fov, input.fov, dt);
            FOV_SAVED.store(fov.to_bits(), Ordering::Relaxed);
        }
    }
    let nudging = mode() == Mode::FirstPerson && (input.forward != 0.0 || input.right != 0.0 || input.up != 0.0);
    let adjusting = input.fov != 0.0 || nudging;
    if st.adjusting && !adjusting {
        request_save();
    }
    st.adjusting = adjusting;
    if reset {
        if let Some((pose, game_fov)) = st.start {
            st.pose = Some(pose);
            st.fov = Some(saved_fov().unwrap_or(game_fov));
        }
        st.head_offset.yaw = 0.0;
        st.head_offset.pitch = 0.0;
        if head_offset() != Vec3::default() {
            set_head_offset(Vec3::default());
            request_save();
        }
    }

    let fov = st.fov;
    st.out = match mode() {
        Mode::Free => {
            if st.head.model != 0 {
                post_sync();
            }
            st.pose.as_mut().map(|pose| {
                pose.step(input, dt, move_speed, look_speed, fast_multiplier());
                (pose.pos, pose.rotation(), fov.unwrap_or(60.0))
            })
        }
        Mode::FirstPerson => {
            st.head_offset.pos = head_offset();
            st.head_offset.step(input, dt, fp_turn_speed());
            if nudging {
                set_head_offset(st.head_offset.pos);
            }
            let head = st.head;
            match head_pose(f, &head) {
                Some((eye, rot)) => {
                    let face = if hide_head() { 0.0 } else { face_offset() };
                    let (pos, rot) = st.head_offset.apply(eye, rot, flip(), face);
                    Some((pos, rot, fov.unwrap_or(60.0)))
                }

                None => st.pose.map(|p| (p.pos, p.rotation(), fov.unwrap_or(60.0))),
            }
        }
    };
    FOV_NOW.store(st.fov.map_or(0, f32::to_bits), Ordering::Relaxed);
}

/// Runs before a camera culls: records its original state, then applies the pose, FOV and clip planes.
unsafe fn on_pre_cull(cam: *mut c_void) {
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = st.fns else { return };
    if !effective() {
        if st.active_last_frame {
            restore_all(&f, &mut st);
            st.active_last_frame = false;
        }
        return;
    }
    st.active_last_frame = true;
    let frame = (f.frame_count)(std::ptr::null());
    if frame != st.frame {
        st.frame = frame;
        new_frame(&f, &mut st);
    }
    if cam.is_null() || !is_rig(&f, &mut st, cam) {
        return;
    }
    let depth = (f.depth)(cam, std::ptr::null());
    st.seen.push((cam as usize, depth));
    let tr = (f.get_transform)(cam, std::ptr::null());
    if tr.is_null() {
        return;
    }
    if !st.originals.iter().any(|o| o.cam == cam as usize) {
        let (pos, rot) = world_pose(&f, tr);
        let fov = (f.get_fov)(cam, std::ptr::null());
        let near = (f.get_near)(cam, std::ptr::null());
        let far = (f.get_far)(cam, std::ptr::null());
        st.originals.retain(|o| {
            let keep = !(f.gc_target)(o.handle).is_null();
            if !keep {
                (f.gc_free)(o.handle);
            }
            keep
        });
        st.originals.push(Original { handle: (f.gc_weak)(cam, false), cam: cam as usize, pos, rot, fov, near, far });
        debug_log(&format!("[freecam] controlling camera '{}' depth={depth} fov={fov:.1}", object_name(&f, cam)));
    }

    if st.pose.is_none() && (st.primary == 0 || st.primary == cam as usize || !alive(&f, st.primary)) {
        let (pos, rot) = world_pose(&f, tr);

        let game_fov = sane_game_fov(st.originals.iter().find(|o| o.cam == cam as usize).map_or(60.0, |o| o.fov));
        let fov = saved_fov().unwrap_or(game_fov);
        let pose = Pose::from_transform(pos, rot);
        st.pose = Some(pose);
        st.fov = Some(st.fov.unwrap_or(fov));
        st.start = Some((pose, game_fov));
        st.primary = cam as usize;
        FOV_NOW.store(st.fov.map_or(0, f32::to_bits), Ordering::Relaxed);
        if st.out.is_none() && mode() == Mode::Free {
            st.out = Some((pose.pos, pose.rotation(), st.fov.unwrap_or(fov)));
        }
    }
    if let Some((pos, rot, fov)) = st.out {
        (f.set_pose)(tr, &pos, &rot, std::ptr::null());
        (f.set_fov)(cam, fov, std::ptr::null());
        let near = if mode() == Mode::FirstPerson { NEAR_FIRST_PERSON } else { NEAR_FREE };
        (f.set_near)(cam, near, std::ptr::null());
        let far = (f.get_far)(cam, std::ptr::null());
        if far < FAR_MIN {
            (f.set_far)(cam, FAR_MIN, std::ptr::null());
        }
    }
}

unsafe extern "C" fn fire_on_pre_cull(cam: *mut c_void, method: *const c_void) {
    #[cfg(windows)]
    let _ = std::panic::catch_unwind(|| super::custom_model::before_draw());
    let _ = std::panic::catch_unwind(|| on_pre_cull(cam));
    let orig = ORIG_PRECULL.load(Ordering::Acquire);
    if orig != 0 {
        std::mem::transmute::<usize, CamFn>(orig)(cam, method);
    }
}

#[cfg(test)]
mod tests;
