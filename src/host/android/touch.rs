use std::ffi::CStr;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use jni::objects::{GlobalRef, JClass, JObject, JValue};
use jni::sys::{jboolean, jclass, jint, jobject, JNINativeMethod, JNI_TRUE};
use jni::JNIEnv;

use super::interceptor::INTERCEPTOR;
use crate::telemetry::debug_log;
use crate::touch_overlay::{self, gesture::Finger, Phase};

const ACTION_DOWN: jint = 0;
const ACTION_UP: jint = 1;
const ACTION_MOVE: jint = 2;
const ACTION_CANCEL: jint = 3;
const ACTION_POINTER_DOWN: jint = 5;
const ACTION_POINTER_UP: jint = 6;
const ACTION_MASK: jint = 0xff;
const ACTION_POINTER_INDEX_MASK: jint = 0xff00;
const ACTION_POINTER_INDEX_SHIFT: jint = 8;
const KEYCODE_BACK: jint = 4;
const KEYCODE_UNKNOWN: jint = 0;
const ACTION_MULTIPLE: jint = 2;

type RawEnv = jni::sys::JNIEnv;
type RegisterNativesFn = unsafe extern "system" fn(*mut RawEnv, jclass, *const JNINativeMethod, jint) -> jint;
type InjectEventFn = unsafe extern "system" fn(*mut RawEnv, jobject, jobject, jint) -> jboolean;

static INJECT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CAPTURED: AtomicBool = AtomicBool::new(false);
static BACK_TAKEN: AtomicBool = AtomicBool::new(false);
static NOT_A_VIEW: AtomicBool = AtomicBool::new(false);
static MOTION_EVENT: OnceLock<GlobalRef> = OnceLock::new();
static KEY_EVENT: OnceLock<GlobalRef> = OnceLock::new();

unsafe extern "system" fn register_natives_hook(
    env: *mut RawEnv,
    class: jclass,
    methods: *const JNINativeMethod,
    count: jint,
) -> jint {
    if !methods.is_null() && count > 0 {
        for method in std::slice::from_raw_parts(methods, count as usize) {
            if method.name.is_null() || CStr::from_ptr(method.name).to_bytes() != b"nativeInjectEvent" {
                continue;
            }
            let signature = if method.signature.is_null() {
                String::new()
            } else {
                CStr::from_ptr(method.signature).to_string_lossy().into_owned()
            };
            hook_inject_event(method.fnPtr as usize, &signature);
            INTERCEPTOR.unhook(register_natives_hook as usize);
        }
    }
    let original: RegisterNativesFn = std::mem::transmute(INTERCEPTOR.original(register_natives_hook as usize));
    original(env, class, methods, count)
}

fn hook_inject_event(addr: usize, signature: &str) {
    match INTERCEPTOR.hook(addr, inject_event_hook as usize) {
        Ok(trampoline) => {
            INJECT_ORIGINAL.store(trampoline, Ordering::Release);
            debug_log(&format!("[overlay] hooked UnityPlayer.nativeInjectEvent {signature}"));
        }
        Err(e) => debug_log(&format!("[overlay] cannot read touches (nativeInjectEvent: {e})")),
    }
}

unsafe extern "system" fn inject_event_hook(env: *mut RawEnv, this: jobject, event: jobject, extra: jint) -> jboolean {
    let mut original = INJECT_ORIGINAL.load(Ordering::Acquire);
    if original == 0 {
        original = INTERCEPTOR.original(inject_event_hook as usize);
    }
    let original: InjectEventFn = std::mem::transmute(original);
    let taken = std::panic::catch_unwind(AssertUnwindSafe(|| handle(env, this, event))).unwrap_or(false);
    if taken {
        JNI_TRUE
    } else {
        original(env, this, event, extra)
    }
}

unsafe fn handle(raw: *mut RawEnv, this: jobject, event: jobject) -> bool {
    let Ok(mut env) = JNIEnv::from_raw(raw) else {
        return false;
    };
    let this = JObject::from_raw(this);
    let event = JObject::from_raw(event);
    let result = (|| {
        let motion_class = class(&mut env, &MOTION_EVENT, "android/view/MotionEvent")?;
        if env.is_instance_of(&event, motion_class)? {
            return motion(&mut env, &this, &event);
        }
        let key_class = class(&mut env, &KEY_EVENT, "android/view/KeyEvent")?;
        if env.is_instance_of(&event, key_class)? {
            key(&mut env, &event)
        } else {
            Ok(false)
        }
    })();
    result.unwrap_or_else(|_| {
        clear_exception(&mut env);
        false
    })
}

fn class<'a>(
    env: &mut JNIEnv,
    cache: &'a OnceLock<GlobalRef>,
    name: &str,
) -> jni::errors::Result<&'a JClass<'static>> {
    if cache.get().is_none() {
        let local = env.find_class(name)?;
        let _ = cache.set(env.new_global_ref(local)?);
    }
    Ok(<&JClass>::from(cache.get().expect("cached above").as_obj()))
}

fn clear_exception(env: &mut JNIEnv) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

fn int(env: &mut JNIEnv, obj: &JObject, name: &str, sig: &str, args: &[JValue]) -> jni::errors::Result<jint> {
    env.call_method(obj, name, sig, args)?.i()
}

fn float(env: &mut JNIEnv, obj: &JObject, name: &str, index: jint) -> jni::errors::Result<f32> {
    env.call_method(obj, name, "(I)F", &[JValue::Int(index)])?.f()
}

fn motion(env: &mut JNIEnv, this: &JObject, event: &JObject) -> jni::errors::Result<bool> {
    let action = int(env, event, "getAction", "()I", &[])?;
    let masked = action & ACTION_MASK;
    if masked == ACTION_DOWN {
        refresh_view_size(env, this);
        if !NOT_A_VIEW.load(Ordering::Relaxed) && super::keyboard::set_view(env, this).is_err() {
            clear_exception(env);
        }
    }
    if !touch_overlay::bubble_enabled() {
        let fingers = fingers_down(env, event, action)?;
        touch_overlay::fingers(&fingers, Instant::now());
    }

    let primary = |env: &mut JNIEnv| -> jni::errors::Result<(f32, f32)> {
        Ok((float(env, event, "getX", 0)?, float(env, event, "getY", 0)?))
    };
    Ok(match masked {
        ACTION_DOWN => {
            let (x, y) = primary(env)?;
            let mine = touch_overlay::hits(x, y);
            CAPTURED.store(mine, Ordering::Release);
            if mine {
                touch_overlay::pointer(Phase::Down, x, y);
            }
            mine
        }
        ACTION_MOVE => {
            let mine = CAPTURED.load(Ordering::Acquire);
            if mine {
                let (x, y) = primary(env)?;
                touch_overlay::pointer(Phase::Move, x, y);
            }
            mine
        }
        ACTION_UP | ACTION_CANCEL => {
            let mine = CAPTURED.swap(false, Ordering::AcqRel);
            if mine {
                let (x, y) = primary(env)?;
                let phase = if masked == ACTION_UP { Phase::Up } else { Phase::Cancel };
                touch_overlay::pointer(phase, x, y);
            }
            mine
        }
        ACTION_POINTER_DOWN | ACTION_POINTER_UP => CAPTURED.load(Ordering::Acquire),
        _ => false,
    })
}

fn fingers_down(env: &mut JNIEnv, event: &JObject, action: jint) -> jni::errors::Result<Vec<Finger>> {
    let masked = action & ACTION_MASK;
    if matches!(masked, ACTION_UP | ACTION_CANCEL) {
        return Ok(Vec::new());
    }
    let index = (action & ACTION_POINTER_INDEX_MASK) >> ACTION_POINTER_INDEX_SHIFT;
    let count = int(env, event, "getPointerCount", "()I", &[])?;
    let lifted = |i: jint| masked == ACTION_POINTER_UP && i == index;
    let down: Vec<jint> = (0..count).filter(|&i| !lifted(i)).collect();
    let mut fingers = Vec::with_capacity(down.len());
    for &i in &down {
        fingers.push(if down.len() == 2 {
            Finger {
                id: int(env, event, "getPointerId", "(I)I", &[JValue::Int(i)])?,
                x: float(env, event, "getX", i)?,
                y: float(env, event, "getY", i)?,
            }
        } else {
            Finger { id: i, x: 0.0, y: 0.0 }
        });
    }
    Ok(fingers)
}

fn refresh_view_size(env: &mut JNIEnv, this: &JObject) {
    if NOT_A_VIEW.load(Ordering::Relaxed) || this.is_null() {
        return;
    }
    let size = (|| -> jni::errors::Result<(jint, jint)> {
        Ok((
            int(env, this, "getWidth", "()I", &[])?,
            int(env, this, "getHeight", "()I", &[])?,
        ))
    })();
    match size {
        Ok((w, h)) if w > 0 && h > 0 => {
            touch_overlay::set_view_size((w as u32, h as u32));
        }
        Ok(_) => {}
        Err(_) => {
            clear_exception(env);
            NOT_A_VIEW.store(true, Ordering::Relaxed);
            debug_log("[overlay] UnityPlayer has no view size: touches are taken as rendered pixels");
        }
    }
}

fn key(env: &mut JNIEnv, event: &JObject) -> jni::errors::Result<bool> {
    let code = int(env, event, "getKeyCode", "()I", &[])?;
    let action = int(env, event, "getAction", "()I", &[])?;
    if code != KEYCODE_BACK {
        return if touch_overlay::is_typing() {
            typed(env, event, code, action)
        } else {
            Ok(false)
        };
    }
    Ok(match action {
        ACTION_DOWN if touch_overlay::is_visible() => {
            BACK_TAKEN.store(true, Ordering::Release);
            true
        }
        ACTION_UP if BACK_TAKEN.swap(false, Ordering::AcqRel) => {
            touch_overlay::set_visible(false);
            true
        }
        _ => false,
    })
}

fn typed(env: &mut JNIEnv, event: &JObject, code: jint, action: jint) -> jni::errors::Result<bool> {
    if code == KEYCODE_UNKNOWN && action == ACTION_MULTIPLE {
        let text = env.call_method(event, "getCharacters", "()Ljava/lang/String;", &[])?.l()?;
        if text.is_null() {
            return Ok(false);
        }
        let text: String = env.get_string(&text.into())?.into();
        touch_overlay::text(&text);
        return Ok(true);
    }
    let pressed = action == ACTION_DOWN;
    if let Some(key) = editing_key(code) {
        touch_overlay::key(key, pressed);
        return Ok(true);
    }
    let character = u32::try_from(int(env, event, "getUnicodeChar", "()I", &[])?).ok().and_then(char::from_u32);
    match character {
        Some(c) if !c.is_control() => {
            if pressed {
                touch_overlay::text(c.encode_utf8(&mut [0; 4]));
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn editing_key(code: jint) -> Option<egui::Key> {
    Some(match code {
        21 => egui::Key::ArrowLeft,
        22 => egui::Key::ArrowRight,
        61 => egui::Key::Tab,
        66 | 160 => egui::Key::Enter,
        67 => egui::Key::Backspace,
        112 => egui::Key::Delete,
        122 => egui::Key::Home,
        123 => egui::Key::End,
        _ => return None,
    })
}

pub(super) unsafe fn init(env: *mut RawEnv) {
    let register = (**env).RegisterNatives.map(|f| f as usize).unwrap_or(0);
    if let Err(e) = INTERCEPTOR.hook(register, register_natives_hook as usize) {
        debug_log(&format!("[overlay] cannot read touches (RegisterNatives: {e})"));
    }
}
