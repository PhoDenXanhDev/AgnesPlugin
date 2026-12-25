use std::ffi::{c_void, CString};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::dialog_tree::{alive, with_rt, Rt};
use super::dialogs::{dialog_ptr_for, dialogs_active, ActiveDialog};
use crate::runtime::run_on_main as on_main;
use crate::telemetry::{debug_log, resolve_class, API};

const FORM_CLASS: &str = "DialogDataTransitionInputIdPassword";
const POLL: Duration = Duration::from_millis(200);
const FORM_TIMEOUT: Duration = Duration::from_secs(15);
const TITLE_TIMEOUT: Duration = Duration::from_secs(180);

const MAX_OK: usize = 3;
const SCENE_TITLE: i32 = 1;
const VIEW_SPLASH: i32 = 1;
const VIEW_TITLE: i32 = 2;

struct TraceOff;
impl TraceOff {
    fn new() -> Self {
        crate::telemetry::trace_suspend(true);
        TraceOff
    }
}
impl Drop for TraceOff {
    fn drop(&mut self) {
        crate::telemetry::trace_suspend(false);
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Ok,
    Fail,
    Stop,
}

fn wipe(s: &mut String) {
    unsafe { s.as_bytes_mut().fill(0) };
    s.clear();
}

fn mask(id: &str) -> String {
    let keep = id.len().min(3);
    format!("{}{}", "*".repeat(id.len() - keep), &id[id.len() - keep..])
}

pub(crate) fn check_input(trainer_id: &str, password: &str) -> Result<(), String> {
    if trainer_id.is_empty() || trainer_id.len() > 16 || !trainer_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("trainer ID must be digits".into());
    }
    if password.is_empty() || password.len() > 64 || password.contains('\0') {
        return Err("password is empty or too long".into());
    }
    Ok(())
}

pub(crate) fn ok_button(d: &ActiveDialog) -> &'static str {
    if !d.right_button.trim().is_empty() {
        "right"
    } else {
        "center"
    }
}

fn describe(d: &ActiveDialog) -> String {
    let text: String = [d.title.trim(), d.text.trim()]
        .iter()
        .filter(|t| !t.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(": ");
    if text.is_empty() {
        "the game showed an error".into()
    } else {
        text.chars().take(300).collect()
    }
}

fn newest_id() -> u64 {
    dialogs_active().iter().map(|d| d.id).max().unwrap_or(0)
}

fn new_top_dialog(after: u64) -> Option<ActiveDialog> {
    dialogs_active()
        .into_iter()
        .filter(|d| d.id > after)
        .filter(|d| dialog_ptr_for(d.id).is_some_and(|(ptr, top)| ptr != 0 && top))
        .max_by_key(|d| d.id)
}

fn wait_new_dialog(after: u64, timeout: Duration, what: &str) -> Result<ActiveDialog, String> {
    let start = Instant::now();
    loop {
        if let Some(d) = new_top_dialog(after) {
            std::thread::sleep(Duration::from_millis(400));
            return Ok(d);
        }
        if start.elapsed() > timeout {
            return Err(format!("timed out waiting for {what}"));
        }
        std::thread::sleep(POLL);
    }
}

unsafe fn gallop_class(name: &str) -> Option<*mut c_void> {
    let api = API?;
    ["umamusume", "umamusume.dll"]
        .iter()
        .find_map(|img| resolve_class(&api, img, "Gallop", name))
}

unsafe fn set_input_text(rt: &mut Rt, input: *mut c_void, text: &str) -> Result<(), String> {
    if input.is_null() || !alive(input) {
        return Err("input field is missing".into());
    }
    let c = CString::new(text).map_err(|_| "text contains NUL".to_string())?;
    let string = (rt.string_new)(c.as_ptr());
    drop(c);
    if string.is_null() {
        return Err("could not create the text".into());
    }
    rt.invoke(input, "set_text", &mut [string])?;

    let class = (rt.object_get_class)(input);
    let a = rt.find_method(class, "get_onEndEdit", 0);
    if a != 0 {
        type ObjFn0 = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
        let event = std::mem::transmute::<usize, ObjFn0>(a)(input);
        if !event.is_null() {
            rt.invoke(event, "Invoke", &mut [string])?;
        }
    }
    Ok(())
}

unsafe fn open_form_main() -> Result<(), String> {
    let cls = gallop_class("DataTransition").ok_or("Gallop.DataTransition not found")?;
    with_rt(|rt| rt.call0(cls, std::ptr::null_mut(), "PushInputIdPasswordDialog").map(|_| ()))
}

#[cfg(any(target_os = "android", test))]
pub(crate) fn check_ready() -> Result<(), String> {
    on_main(
        || unsafe {
            let api = API.ok_or("API not ready")?;
            let form = gallop_class("DataTransition").ok_or("Gallop.DataTransition not found")?;
            gallop_class(FORM_CLASS).ok_or("the Trainer info form class was not found")?;
            if (api.il2cpp_get_method_addr)(form, c"PushInputIdPasswordDialog".as_ptr(), 0).is_null() {
                return Err("DataTransition.PushInputIdPasswordDialog not found".to_owned());
            }
            let object = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"]
                .iter()
                .find_map(|image| resolve_class(&api, image, "UnityEngine", "Object"))
                .ok_or("UnityEngine.Object not found")?;
            if (api.il2cpp_get_method_addr)(object, c"FindObjectsOfType".as_ptr(), 2).is_null() {
                return Err("Object.FindObjectsOfType not found".to_owned());
            }
            with_rt(|_| Ok(()))
        },
        5000,
    )
    .and_then(|x| x)
}

unsafe fn fill_form_main(trainer_id: &str, password: &str) -> Result<(), String> {
    let api = API.ok_or("API not ready")?;
    let cls = gallop_class(FORM_CLASS).ok_or("the Trainer info form class was not found")?;
    let form = super::controller::find_objects(&api, cls as usize, 4)
        .into_iter()
        .find(|o| alive(*o))
        .ok_or("the Trainer info form is not open")?;
    with_rt(|rt| {
        let id_field = rt.object_field_ptr(form, "_viewerId");
        let pw_field = rt.object_field_ptr(form, "_password");
        set_input_text(rt, id_field, trainer_id)?;
        set_input_text(rt, pw_field, password)
    })
}

fn press_ok(d: &ActiveDialog, step: &str) -> Result<(), String> {
    super::controller::controller_click_dialog(d.id, ok_button(d))
        .map(|_| ())
        .map_err(|e| format!("{step}: could not press OK ({e})"))
}

fn error_from(d: &ActiveDialog) -> String {
    let _ = super::controller::controller_click_dialog(d.id, ok_button(d));
    describe(d)
}

pub(crate) fn switch_account(mut trainer_id: String, mut password: String) -> Result<Value, String> {
    let result = run(&trainer_id, &password);
    wipe(&mut password);
    match &result {
        Ok(_) => debug_log(&format!("[account] switched to {}", mask(&trainer_id))),
        Err(e) => debug_log(&format!("[account] switch to {} failed: {e}", mask(&trainer_id))),
    }
    wipe(&mut trainer_id);
    result
}

fn run(trainer_id: &str, password: &str) -> Result<Value, String> {
    check_input(trainer_id, password)?;
    let _trace_off = TraceOff::new();
    debug_log(&format!("[account] switching to {}", mask(trainer_id)));

    let before = newest_id();
    on_main(|| unsafe { open_form_main() }, 5000).and_then(|x| x)?;
    let form = wait_new_dialog(before, FORM_TIMEOUT, "the Trainer info form")?;
    let (mut id, mut pw) = (trainer_id.to_owned(), password.to_owned());
    on_main(
        move || {
            let r = unsafe { fill_form_main(&id, &pw) };
            wipe(&mut id);
            wipe(&mut pw);
            r
        },
        5000,
    )
    .and_then(|x| x)?;
    std::thread::sleep(Duration::from_millis(300));
    let after_form = newest_id();
    press_ok(&form, "Trainer info")?;

    let start_scene = on_main(|| unsafe { crate::screen::scene_view_ids() }, 5000).ok().flatten();
    let started = Instant::now();
    let mut left_start = false;
    let mut pressed = 0;
    let mut last_dialog = after_form;
    loop {
        if started.elapsed() > TITLE_TIMEOUT {
            return Err(if pressed == 0 {
                "no Confirmation appeared after Trainer info".into()
            } else {
                "timed out waiting for the title screen".into()
            });
        }
        let now = on_main(|| unsafe { crate::screen::scene_view_ids() }, 5000).ok().flatten();
        if now != start_scene || now.is_some_and(|(_, v)| v == VIEW_SPLASH) {
            left_start = true;
        }
        if left_start && now == Some((SCENE_TITLE, VIEW_TITLE)) {
            return Ok(json!({ "title": true, "confirmations": pressed }));
        }
        if let Some(d) = new_top_dialog(last_dialog) {
            last_dialog = d.id;
            match next_step(d.source, &d.left_button, &d.right_button, pressed) {
                Step::Fail => return Err(error_from(&d)),
                Step::Stop => return Err(format!("unexpected dialog: {}", describe(&d))),
                Step::Ok => {
                    std::thread::sleep(Duration::from_millis(400));
                    debug_log(&format!("[account] OK on \"{}\" ({})", d.title.trim(), d.source));
                    press_ok(&d, "Confirmation")?;
                    pressed += 1;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

pub(crate) fn next_step(source: &str, left: &str, right: &str, pressed: usize) -> Step {
    let single_button = left.trim().is_empty() || right.trim().is_empty();
    if source == "PushErrorCommon" || (pressed < 2 && single_button) {
        Step::Fail
    } else if pressed >= MAX_OK {
        Step::Stop
    } else {
        Step::Ok
    }
}

#[cfg(test)]
mod tests;
