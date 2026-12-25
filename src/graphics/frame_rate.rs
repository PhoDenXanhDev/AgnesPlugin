#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

use crate::telemetry::{debug_log, il2cpp_lookup, Api};

pub(crate) const GAME: i32 = 0;
pub(crate) const CHOICES: [(i32, &str); 4] = [(GAME, "Game default"), (60, "60"), (90, "90"), (120, "120")];

static WANTED: AtomicI32 = AtomicI32::new(GAME);
static APPLIED: AtomicI32 = AtomicI32::new(GAME);
static GAME_RATE: AtomicI32 = AtomicI32::new(-1);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static FAILED: AtomicBool = AtomicBool::new(false);
static POSTED: AtomicBool = AtomicBool::new(false);

type SetRateFn = unsafe extern "C" fn(i32);
type GetRateFn = unsafe extern "C" fn() -> i32;
type ResolveIcallFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;

fn valid(fps: i32) -> bool {
    CHOICES.iter().any(|(v, _)| *v == fps)
}

pub(super) fn parse(json: Option<&serde_json::Value>) -> i32 {
    json.and_then(serde_json::Value::as_i64)
        .and_then(|v| i32::try_from(v).ok())
        .filter(|v| valid(*v))
        .unwrap_or(GAME)
}

pub(crate) fn wanted() -> i32 {
    WANTED.load(Ordering::Relaxed)
}

pub(crate) fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

pub(super) fn set(fps: i32) -> bool {
    valid(fps) && WANTED.swap(fps, Ordering::Relaxed) != fps
}

fn effective(wanted: i32, game: i32) -> i32 {
    if wanted == GAME {
        game
    } else {
        wanted
    }
}

unsafe extern "C" fn set_target_frame_rate_hook(value: i32) {
    GAME_RATE.store(value, Ordering::Relaxed);
    set_rate(effective(wanted(), value));
}

unsafe fn set_rate(value: i32) {
    let original = ORIGINAL.load(Ordering::Acquire);
    if original != 0 {
        std::mem::transmute::<usize, SetRateFn>(original)(value);
    }
}

pub(super) fn apply_if_needed() {
    if failed() || wanted() == APPLIED.load(Ordering::Relaxed) || POSTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let posted = crate::runtime::post_to_main(|| {
        POSTED.store(false, Ordering::Release);
        unsafe { apply_on_main() };
    });
    if !posted {
        POSTED.store(false, Ordering::Release);
    }
}

unsafe fn apply_on_main() {
    let api = crate::telemetry::API;
    let Some(api) = api.as_ref() else { return };
    if ORIGINAL.load(Ordering::Acquire) == 0 {
        if let Err(e) = install(api) {
            FAILED.store(true, Ordering::Relaxed);
            debug_log(&format!("[fps] frame rate stays with the game: {e}"));
            return;
        }
    }
    let wanted = wanted();
    let game = GAME_RATE.load(Ordering::Relaxed);
    let rate = effective(wanted, game);
    set_rate(rate);
    APPLIED.store(wanted, Ordering::Relaxed);
    debug_log(&format!("[fps] target frame rate {rate} (the game asks for {game})"));
}

unsafe fn install(api: &Api) -> Result<(), String> {
    let resolve = il2cpp_lookup(api, "il2cpp_resolve_icall");
    if resolve.is_null() {
        return Err("il2cpp_resolve_icall not found".to_owned());
    }
    let resolve: ResolveIcallFn = std::mem::transmute(resolve);
    let get = resolve(c"UnityEngine.Application::get_targetFrameRate()".as_ptr());
    let set = resolve(c"UnityEngine.Application::set_targetFrameRate(System.Int32)".as_ptr());
    if get.is_null() || set.is_null() {
        return Err("Application.targetFrameRate not found".to_owned());
    }
    GAME_RATE.store(std::mem::transmute::<*mut c_void, GetRateFn>(get)(), Ordering::Relaxed);
    let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
    let original = (api.interceptor_hook)(interceptor, set, set_target_frame_rate_hook as *mut c_void);
    if original.is_null() {
        return Err("Application.set_targetFrameRate hook failed".to_owned());
    }
    ORIGINAL.store(original as usize, Ordering::Release);
    debug_log("[fps] hooked Application.set_targetFrameRate");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_menu_choices_are_loaded() {
        assert_eq!(parse(Some(&json!(120))), 120);
        assert_eq!(parse(Some(&json!(90))), 90);
        for bad in [json!(240), json!(-1), json!("60"), json!(null)] {
            assert_eq!(parse(Some(&bad)), GAME, "{bad}");
        }
        assert_eq!(parse(None), GAME);
    }

    #[test]
    fn the_choice_replaces_the_game_rate_and_the_default_gives_it_back() {
        assert_eq!(effective(120, 30), 120);
        assert_eq!(effective(GAME, 30), 30);
        assert_eq!(effective(GAME, -1), -1);
    }
}
