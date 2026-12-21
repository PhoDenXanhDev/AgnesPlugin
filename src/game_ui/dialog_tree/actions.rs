//! UI actions on a node: click, toggle, text, value and scroll, run on the main thread.

use super::*;

pub(super) const MAX_INPUT_CHARS: usize = 1000;

#[cfg(feature = "debug-api")]
pub(super) const ACTION_TIMEOUT_MS: u64 = 5_000;

pub(super) static ACTIONS: Mutex<Vec<ActionRequest>> = Mutex::new(Vec::new());

pub(super) struct ActionRequest {
    pub(super) dialog: usize,
    pub(super) data: usize,
    pub(super) title: String,

    pub(super) path: Vec<usize>,

    pub(super) names: Vec<String>,
    pub(super) kind: ActionKind,
    pub(super) reply: std::sync::mpsc::Sender<Result<String, String>>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ActionKind {
    Click,
    Toggle,

    SetText(String),

    SetValue(f32),

    Scroll(f32),
}

impl ActionKind {
    pub(crate) fn parse(s: &str, value: Option<&Value>) -> Option<Self> {
        match s {
            "click" => Some(Self::Click),
            "toggle" => Some(Self::Toggle),
            "set_text" => {
                let text = value?.as_str()?;
                (text.chars().count() <= MAX_INPUT_CHARS).then(|| Self::SetText(text.to_owned()))
            }
            "set_value" => {
                let v = value?.as_f64()? as f32;
                v.is_finite().then_some(Self::SetValue(v))
            }
            "scroll" => {
                let v = value?.as_f64()? as f32;
                (v.is_finite() && v != 0.0).then_some(Self::Scroll(v.clamp(-100.0, 100.0)))
            }
            _ => None,
        }
    }
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Toggle => "toggle",
            Self::SetText(_) => "set_text",
            Self::SetValue(_) => "set_value",
            Self::Scroll(_) => "scroll",
        }
    }
    pub(super) fn target_class(&self) -> &'static str {
        match self {
            Self::Click => "UnityEngine.UI.Button",
            Self::Toggle => "UnityEngine.UI.Toggle",
            Self::SetText(_) => "UnityEngine.UI.InputField",
            Self::SetValue(_) => "UnityEngine.UI.Slider",
            Self::Scroll(_) => "UnityEngine.UI.ScrollRect",
        }
    }
}

/// Runs a UI action on the main thread and waits for the result.
pub(super) unsafe extern "C" fn run_on_main() {
    let _timer = crate::telemetry::perf::DIALOG_TRACE.time();
    let actions: Vec<ActionRequest> =
        std::mem::take(&mut *ACTIONS.lock().unwrap_or_else(|e| e.into_inner()));
    for req in actions {
        let result = if !crate::game_ui::dialogs::dialog_is_open(req.dialog) {
            Err("dialog closed".to_string())
        } else {
            debug_log(&format!(
                "[dialog-trace] action start {} {:?}",
                req.kind.as_str(),
                req.names.last()
            ));
            let r = std::panic::catch_unwind(|| unsafe { perform_action(&req) })
                .unwrap_or_else(|_| Err("panic during the action".into()));
            debug_log(&format!("[dialog-trace] action end ok={}", r.is_ok()));
            r
        };
        if let Ok(label) = &result {
            queue_capture(Pending {
                source: "Action",
                dialog: req.dialog,
                data: req.data,
                title: req.title.clone(),
                text: String::new(),
                action: Some(format!("{} {}", req.kind.as_str(), label)),
            });
        }
        let _ = req.reply.send(result);
    }

    let batch: Vec<Pending> = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()));
    for pending in batch {
        if pending.action.is_none() && !recording() {
            continue;
        }

        if !crate::game_ui::dialogs::dialog_is_open(pending.dialog) {
            with_store(|s| s.stats.skipped_closed += 1);
            if let Some(action) = &pending.action {
                push_closed_after_action(&pending, action);
            }
            continue;
        }
        debug_log(&format!(
            "[dialog-trace] capture start {} {:#x}",
            pending.source, pending.dialog
        ));
        let result = std::panic::catch_unwind(|| unsafe { capture(&pending) });
        debug_log("[dialog-trace] capture end");
        match result {
            Ok(Ok((summary, body))) => {
                with_store(|s| s.push(summary, body, pending.dialog, pending.data))
            }
            Ok(Err(error)) => debug_log(&format!("dialog trace failed: {error}")),
            Err(_) => debug_log("dialog trace panic"),
        }
    }
}

pub(super) fn push_closed_after_action(p: &Pending, action: &str) {
    let now = now_millis();
    let summary = DialogTraceSummary {
        id: 0,
        source: "Action",
        captured_ms: now,
        title: p.title.clone(),
        text: "(dialog closed after the action)".into(),
        contents_class: None,
        buttons: Vec::new(),
        node_count: 0,
        truncated: false,
        approx_bytes: 0,
        action: Some(action.to_owned()),
        open: false,
    };
    let body = json!({
        "source": "Action",
        "captured_ms": now,
        "action": action,
        "title": p.title,
        "closed": true,
        "tree": null,
    });
    with_store(|s| s.push(summary, body, 0, 0));
}

pub(super) unsafe fn perform_action(req: &ActionRequest) -> Result<String, String> {
    let api = API.ok_or("API not ready")?;
    let mut guard = RT.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(Rt::load(&api)?);
    }
    let rt = guard.as_mut().unwrap();
    let dialog = req.dialog as *mut c_void;
    if !alive(dialog) {
        return Err("DialogCommon was destroyed".into());
    }
    let root = (rt.component_transform)(dialog);
    act_on_node(rt, root, &req.path, &req.names, &req.kind)
}

/// Follows child indexes `path` (checking `names`) from `root`, then acts on the node. Shared by
/// Dialog Trace and Controller. Main thread only.
pub(in crate::game_ui) unsafe fn act_on_node(
    rt: &mut Rt,
    root: *mut c_void,
    path: &[usize],
    names: &[String],
    kind: &ActionKind,
) -> Result<String, String> {
    if path.len() != names.len() || path.len() > MAX_DEPTH {
        return Err("path and names must have the same length".into());
    }
    let mut t = root;
    if !alive(t) {
        return Err("root was destroyed".into());
    }
    for (index, expected) in path.iter().zip(names) {
        if !alive(t) {
            return Err("node was destroyed".into());
        }
        let count = (rt.transform_child_count)(t).max(0) as usize;
        if *index >= count {
            return Err(format!("tree changed: node \"{expected}\" is gone"));
        }
        t = (rt.transform_get_child)(t, *index as i32);
        if !alive(t) {
            return Err("node was destroyed".into());
        }
        let name = rt.name_of(t);
        if &name != expected {
            return Err(format!("tree changed: expected \"{expected}\", found \"{name}\""));
        }
        let go = (rt.component_game_object)(t);
        if !alive(go) || (rt.go_active_self)(go) == 0 {
            return Err(format!("node \"{name}\" is hidden"));
        }
    }
    let go = (rt.component_game_object)(t);
    let list = (rt.go_get_components)(
        go,
        rt.component_type_object as *mut c_void,
        true,
        false,
        true,
        false,
        std::ptr::null_mut(),
    ) as *const u8;
    let wanted = kind.target_class();
    let mut target = std::ptr::null_mut();
    for i in 0..array_len(list).min(MAX_COMPONENTS_PER_NODE) {
        let c = array_item(list, i);
        if alive(c)
            && rt
                .ancestry((rt.object_get_class)(c))
                .iter()
                .any(|a| a == wanted)
        {
            target = c;
            break;
        }
    }
    if target.is_null() {
        return Err(format!("node has no {wanted}"));
    }
    let class = (rt.object_get_class)(target);
    let a = rt.find_method(class, "get_interactable", 0);
    if a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(target) == 0 {
        return Err("button is locked (interactable = false)".into());
    }
    let a = rt.find_method(class, "get_enabled", 0);
    if a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(target) == 0 {
        return Err("component is disabled".into());
    }
    let label = names.last().cloned().unwrap_or_default();
    match kind {
        ActionKind::SetText(text) => {
            let a = rt.find_method(class, "get_readOnly", 0);
            if a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(target) != 0 {
                return Err("input field is read-only".into());
            }
            let c_text =
                CString::new(text.as_str()).map_err(|_| "text contains a NUL character".to_string())?;
            let string = (rt.string_new)(c_text.as_ptr());
            if string.is_null() {
                return Err("could not create the string".into());
            }
            rt.invoke(target, "set_text", &mut [string])?;

            let a = rt.find_method(class, "get_onEndEdit", 0);
            if a != 0 {
                let event = std::mem::transmute::<usize, ObjFn0>(a)(target);
                if !event.is_null() {
                    rt.invoke(event, "Invoke", &mut [string])?;
                }
            }
            Ok(format!("{label} = \"{}\"", truncate(text, 40)))
        }
        ActionKind::SetValue(value) => {
            let read = |rt: &mut Rt, name: &'static str| -> Option<f32> {
                let a = rt.find_method(class, name, 0);
                (a != 0).then(|| std::mem::transmute::<usize, FloatFn0>(a)(target))
            };
            let min = read(rt, "get_minValue").unwrap_or(f32::MIN);
            let max = read(rt, "get_maxValue").unwrap_or(f32::MAX);
            let mut v = value.clamp(min.min(max), max.max(min));
            let a = rt.find_method(class, "get_wholeNumbers", 0);
            if a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(target) != 0 {
                v = v.round();
            }

            rt.invoke(
                target,
                "set_value",
                &mut [&mut v as *mut f32 as *mut c_void],
            )?;
            Ok(format!("{label} = {v}"))
        }
        ActionKind::Scroll(pages) => {
            let getb = |rt: &mut Rt, name: &'static str| {
                let a = rt.find_method(class, name, 0);
                a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(target) != 0
            };
            let getf = |rt: &mut Rt, name: &'static str| {
                let a = rt.find_method(class, name, 0);
                (a != 0)
                    .then(|| std::mem::transmute::<usize, FloatFn0>(a)(target))
                    .filter(|v| v.is_finite())
            };
            let geto = |rt: &mut Rt, name: &'static str| {
                let a = rt.find_method(class, name, 0);
                if a == 0 {
                    std::ptr::null_mut()
                } else {
                    std::mem::transmute::<usize, ObjFn0>(a)(target)
                }
            };
            let vertical = getb(rt, "get_vertical");
            let content = geto(rt, "get_content");
            let mut viewport = geto(rt, "get_viewport");
            if !alive(viewport) {
                viewport = t;
            }
            if !alive(content) {
                return Err("ScrollRect has no content".into());
            }
            let (Some(cr), Some(vr)) = (world_rect_raw(rt, content), world_rect_raw(rt, viewport))
            else {
                return Err("could not read the scroll area size".into());
            };
            let (c_len, v_len) = if vertical {
                (cr[3] - cr[1], vr[3] - vr[1])
            } else {
                (cr[2] - cr[0], vr[2] - vr[0])
            };
            let extra = c_len - v_len;
            if extra <= 1e-3 {
                return Ok(format!("{label}: content fits, no scrolling needed"));
            }

            let step = pages * 0.9 * v_len / extra;
            let (getter, setter, sign) = if vertical {
                (
                    "get_verticalNormalizedPosition",
                    "set_verticalNormalizedPosition",
                    -1.0,
                )
            } else {
                (
                    "get_horizontalNormalizedPosition",
                    "set_horizontalNormalizedPosition",
                    1.0,
                )
            };
            let from = getf(rt, getter).unwrap_or(0.0);
            let mut to = (from + sign * step).clamp(0.0, 1.0);
            let _ = rt.invoke(target, "StopMovement", &mut []);

            rt.invoke(target, setter, &mut [&mut to as *mut f32 as *mut c_void])?;
            Ok(format!(
                "{label}: scrolled {:.0}% → {:.0}%",
                from * 100.0,
                to * 100.0
            ))
        }
        ActionKind::Click => {
            match simulate_pointer(rt, go) {
                Ok(n) if n > 0 => return Ok(label),
                Ok(_) => {}
                Err(e) => debug_log(&format!("[action] pointer simulation failed, using onClick: {e}")),
            }
            let a = rt.find_method(class, "get_onClick", 0);
            if a == 0 {
                return Err("Button.onClick not found".into());
            }
            let event = std::mem::transmute::<usize, ObjFn0>(a)(target);
            if event.is_null() {
                return Err("onClick has no listeners".into());
            }
            rt.invoke(event, "Invoke", &mut [])?;
            Ok(label)
        }
        ActionKind::Toggle => {
            let a = rt.find_method(class, "get_isOn", 0);
            if a == 0 {
                return Err("Toggle.isOn not found".into());
            }
            let now_on = std::mem::transmute::<usize, BoolFn0>(a)(target) != 0;

            let g = rt.find_method(class, "get_group", 0);
            let in_group = g != 0 && !std::mem::transmute::<usize, ObjFn0>(g)(target).is_null();
            if in_group && now_on {
                return Ok(format!("{label} (selected)"));
            }
            let mut value: u8 = (!now_on) as u8;
            rt.invoke(
                target,
                "set_isOn",
                &mut [&mut value as *mut u8 as *mut c_void],
            )?;
            Ok(format!("{label} → {}", if now_on { "OFF" } else { "ON" }))
        }
    }
}

/// Clicks like a real user: builds a `PointerEventData` and calls Enter/Down/Up/Click/Exit on every
/// handler component of the node. Returns the number of calls made.
pub(super) unsafe fn simulate_pointer(rt: &mut Rt, go: *mut c_void) -> Result<usize, String> {
    let api = API.ok_or("API not ready")?;
    let object_new = crate::telemetry::il2cpp_lookup(&api, "il2cpp_object_new");
    if object_new.is_null() {
        return Err("missing il2cpp_object_new".into());
    }
    let es_cls = crate::telemetry::resolve_class(
        &api,
        "UnityEngine.UI",
        "UnityEngine.EventSystems",
        "EventSystem",
    )
    .ok_or("EventSystem not found")?;
    let ped_cls = crate::telemetry::resolve_class(
        &api,
        "UnityEngine.UI",
        "UnityEngine.EventSystems",
        "PointerEventData",
    )
    .ok_or("PointerEventData not found")?;
    let es = rt.call0(es_cls as *mut c_void, std::ptr::null_mut(), "get_current")?;
    if !alive(es) {
        return Err("no EventSystem.current yet".into());
    }
    let ped = std::mem::transmute::<*mut c_void, FnObjectNew>(object_new)(ped_cls as *mut c_void);
    if ped.is_null() {
        return Err("could not create PointerEventData".into());
    }
    rt.invoke(ped, ".ctor", &mut [es])?;
    for setter in [
        "set_pointerEnter",
        "set_pointerPress",
        "set_rawPointerPress",
        "set_pointerDrag",
    ] {
        let _ = rt.invoke(ped, setter, &mut [go]);
    }
    let mut yes: u8 = 1;
    let _ = rt.invoke(
        ped,
        "set_eligibleForClick",
        &mut [&mut yes as *mut u8 as *mut c_void],
    );

    let list = (rt.go_get_components)(
        go,
        rt.component_type_object as *mut c_void,
        true,
        false,
        true,
        false,
        std::ptr::null_mut(),
    ) as *const u8;
    let comps: Vec<*mut c_void> = (0..array_len(list).min(MAX_COMPONENTS_PER_NODE))
        .map(|i| array_item(list, i))
        .filter(|c| alive(*c))
        .collect();
    let mut calls = 0;
    for phase in [
        "OnPointerEnter",
        "OnPointerDown",
        "OnPointerUp",
        "OnPointerClick",
        "OnPointerExit",
    ] {
        for &c in &comps {
            if !alive(c) {
                continue;
            }
            match rt.invoke(c, phase, &mut [ped]) {
                Ok(()) => calls += 1,
                Err(e) if e.ends_with("not found") => {}
                Err(e) => return Err(format!("{phase}: {e}")),
            }
        }
        if !alive(go) {
            break;
        }
    }
    Ok(calls)
}
