//! Dialog Trace and shared UI tree access (`Rt`): read and act on Unity UI nodes.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{json, Value};

use super::dialogs::read_dialog_string;
use crate::telemetry::*;

mod rt;
pub(super) use rt::*;
use rt::FnObjectNew;

mod actions;
pub(crate) use actions::*;

const MAX_RECORDS: usize = 200;

const MAX_NODES: usize = 4000;
const MAX_INACTIVE_NODES: usize = 3000;

const MAX_TOTAL_BYTES: usize = 96 * 1024 * 1024;
const MAX_DEPTH: usize = 40;
const MAX_COMPONENTS_PER_NODE: usize = 24;
const MAX_FIELDS_PER_OBJECT: usize = 80;

const CAPTURE_DELAY_MS: u64 = 600;

const DEDUPE_MS: u64 = 3_000;

const FIELD_ATTRIBUTE_STATIC: i32 = 0x0010;

const OFF_CONTENTS_OBJECT: usize = 0x20;

static STORE: Mutex<Option<Store>> = Mutex::new(None);
static QUEUE: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
static SCHEDULED: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Clone, Debug)]
pub(crate) struct DialogTraceSummary {
    pub(crate) id: u64,
    pub(crate) source: &'static str,
    pub(crate) captured_ms: u64,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) contents_class: Option<String>,

    pub(crate) buttons: Vec<String>,
    pub(crate) node_count: usize,
    pub(crate) truncated: bool,
    pub(crate) approx_bytes: usize,

    pub(crate) action: Option<String>,

    pub(crate) open: bool,
}

#[derive(Clone, Debug)]

#[cfg_attr(not(feature = "debug-api"), allow(dead_code))]
struct DialogTraceRecord {
    summary: DialogTraceSummary,

    json: String,

    dialog: usize,
    data: usize,
}

#[derive(Serialize, Clone, Debug, Default)]
pub(crate) struct DialogTraceStats {
    pub(crate) records: usize,
    pub(crate) max_records: usize,
    pub(crate) approx_bytes: usize,
    pub(crate) captured: u64,

    pub(crate) skipped_closed: u64,
    pub(crate) dropped_old: u64,
    pub(crate) mode: &'static str,
}

#[derive(Default)]
struct Store {
    next_id: u64,
    records: Vec<DialogTraceRecord>,
    stats: DialogTraceStats,
    recent: HashMap<usize, u64>,
}

impl Store {
    fn push(
        &mut self,
        mut summary: DialogTraceSummary,
        mut body: Value,
        dialog: usize,
        data: usize,
    ) {
        self.next_id += 1;
        summary.id = self.next_id;
        if let Some(obj) = body.as_object_mut() {
            obj.insert("id".into(), json!(summary.id));
        }
        let json = serde_json::to_string(&body).unwrap_or_else(|_| "{}".into());
        summary.approx_bytes = json.len();
        let mut total: usize =
            self.records.iter().map(|r| r.json.len()).sum::<usize>() + json.len();
        while !self.records.is_empty()
            && (self.records.len() >= MAX_RECORDS || total > MAX_TOTAL_BYTES)
        {
            total -= self.records[0].json.len();
            self.records.remove(0);
            self.stats.dropped_old += 1;
        }
        self.records.push(DialogTraceRecord {
            summary,
            json,
            dialog,
            data,
        });
        self.stats.captured += 1;
    }

    #[cfg(feature = "debug-api")]
    fn stats(&self) -> DialogTraceStats {
        DialogTraceStats {
            records: self.records.len(),
            max_records: MAX_RECORDS,
            approx_bytes: self.records.iter().map(|r| r.json.len()).sum(),
            mode: crate::telemetry::uma_api_test::trace_mode().as_str(),
            ..self.stats.clone()
        }
    }
}

#[derive(Clone)]
struct Pending {
    source: &'static str,
    dialog: usize,
    data: usize,
    title: String,
    text: String,

    action: Option<String>,
}

struct Walk {
    nodes: usize,
    hidden_nodes: usize,
    truncated: bool,
    visited: HashSet<usize>,
}

fn with_store<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Store::default))
}

fn recording() -> bool {
    crate::telemetry::uma_api_test::trace_mode() == crate::config::TraceMode::Enable
        && !crate::telemetry::uma_api_test::trace_suspended()
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialog_trace_list() -> (Vec<DialogTraceSummary>, DialogTraceStats) {
    let (mut list, stats, ptrs) = with_store(|s| {
        (
            s.records
                .iter()
                .map(|r| r.summary.clone())
                .collect::<Vec<_>>(),
            s.stats(),
            s.records.iter().map(|r| r.dialog).collect::<Vec<_>>(),
        )
    });
    for (summary, dialog) in list.iter_mut().zip(ptrs) {
        summary.open = super::dialogs::dialog_is_open(dialog);
    }
    (list, stats)
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialog_trace_get(id: u64) -> Option<String> {
    with_store(|s| {
        s.records
            .iter()
            .find(|r| r.summary.id == id)
            .map(|r| r.json.clone())
    })
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialog_trace_stats() -> DialogTraceStats {
    with_store(|s| s.stats())
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialog_trace_delete(ids: &[u64]) -> usize {
    with_store(|s| {
        let before = s.records.len();
        s.records.retain(|r| !ids.contains(&r.summary.id));
        before - s.records.len()
    })
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialog_trace_clear() -> usize {
    with_store(|s| {
        let n = s.records.len();
        s.records.clear();
        n
    })
}

pub(crate) fn dialog_trace_push_toast(text: &str, display_time: f32) {
    if !recording() || text.trim().is_empty() {
        return;
    }
    let now = now_millis();
    let summary = DialogTraceSummary {
        id: 0,
        source: "Toast",
        captured_ms: now,
        title: String::new(),
        text: truncate(text, 400),
        contents_class: Some("Gallop.Notification".into()),
        buttons: Vec::new(),
        node_count: 1,
        truncated: false,
        approx_bytes: 0,
        action: None,
        open: false,
    };
    let display = if display_time.is_finite() {
        json!(display_time)
    } else {
        Value::Null
    };
    let body = json!({
        "source": "Toast",
        "captured_ms": now,
        "dialog_class": "Gallop.Notification",
        "contents_class": "Gallop.Notification",
        "title": "",
        "text": text,
        "display_time_sec": display,
        "visible_texts": [text],
        "buttons": [],
        "node_count": 1,
        "truncated": false,
        "tree": {
            "name": "Notification",
            "active": true,

            "rect": [0.0, 0.0, 10.0, 1.0],
            "components": [{ "type": "Gallop.Notification", "text": text, "align": 4 }]
        },
    });
    with_store(|s| s.push(summary, body, 0, 0));
}

#[cfg(feature = "debug-api")]
pub(crate) fn dialog_trace_action(
    id: u64,
    path: Vec<usize>,
    names: Vec<String>,
    kind: ActionKind,
) -> Result<String, String> {
    if path.len() != names.len() || path.is_empty() || path.len() > MAX_DEPTH {
        return Err("path and names must have the same non-zero length".into());
    }
    let (dialog, data, title) = with_store(|s| {
        s.records
            .iter()
            .find(|r| r.summary.id == id)
            .map(|r| (r.dialog, r.data, r.summary.title.clone()))
    })
    .ok_or("no such snapshot (it may have been deleted)")?;
    if dialog == 0 {
        return Err("this snapshot is not tied to a dialog (e.g. a toast)".into());
    }
    if !super::dialogs::dialog_is_open(dialog) {
        return Err("the dialog of this snapshot has closed".into());
    }
    let api = unsafe { API }.ok_or("plugin not ready")?;
    let (tx, rx) = std::sync::mpsc::channel();
    ACTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(ActionRequest {
            dialog,
            data,
            title,
            path,
            names,
            kind,
            reply: tx,
        });
    unsafe { schedule_on_main(&api) };
    rx.recv_timeout(std::time::Duration::from_millis(ACTION_TIMEOUT_MS))
        .map_err(|_| "main thread did not respond in time (game loading?)".to_string())?
}

fn queue_capture(pending: Pending) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(CAPTURE_DELAY_MS));
        QUEUE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(pending);
        SCHEDULED.fetch_add(1, Ordering::Relaxed);
        if let Some(api) = unsafe { API } {
            unsafe { schedule_on_main(&api) };
        }
    });
}

pub(crate) fn dialog_trace_schedule(
    source: &'static str,
    dialog: usize,
    data: usize,
    title: &str,
    text: &str,
) {
    if dialog < 0x10000 || !recording() {
        return;
    }
    let now = now_millis();
    let fresh = with_store(|s| {
        s.recent.retain(|_, t| now.saturating_sub(*t) < DEDUPE_MS);
        if s.recent.contains_key(&dialog) {
            false
        } else {
            s.recent.insert(dialog, now);
            true
        }
    });
    if !fresh {
        return;
    }
    queue_capture(Pending {
        source,
        dialog,
        data,
        title: title.to_owned(),
        text: text.to_owned(),
        action: None,
    });
}

unsafe fn schedule_on_main(api: &Api) {
    crate::runtime::schedule_fn(api, run_on_main);
}

unsafe fn shallow_fields(rt: &mut Rt, obj: *mut c_void, stop_at_engine: bool) -> Value {
    let mut out = serde_json::Map::new();
    let mut class = (rt.object_get_class)(obj);
    let mut depth = 0;
    while !class.is_null() && depth < 16 && out.len() < MAX_FIELDS_PER_OBJECT {
        let full = rt.class_full_name(class);
        if stop_at_engine
            && (full.starts_with("UnityEngine.")
                || full.starts_with("System.")
                || full == "System.Object")
        {
            break;
        }
        let mut iter: *mut c_void = std::ptr::null_mut();
        loop {
            let field = (rt.class_get_fields)(class, &mut iter);
            if field.is_null() || out.len() >= MAX_FIELDS_PER_OBJECT {
                break;
            }
            if (rt.field_get_flags)(field) & FIELD_ATTRIBUTE_STATIC != 0 {
                continue;
            }
            let name = Rt::cstr((rt.field_get_name)(field));
            if out.contains_key(&name) {
                continue;
            }
            let offset = (rt.field_get_offset)(field);
            let ty = (rt.field_get_type)(field);
            let value = read_field(rt, obj as *const u8, offset, ty);
            out.insert(name, value);
        }
        class = (rt.class_get_parent)(class);
        depth += 1;
    }
    Value::Object(out)
}

/// Reads one field by IL2CPP type. Value-type generic instances are inline data, not pointers.
unsafe fn read_field(rt: &mut Rt, base: *const u8, offset: usize, ty: *const c_void) -> Value {
    if ty.is_null() || offset == 0 {
        return Value::Null;
    }
    let p = base.add(offset);
    macro_rules! rd {
        ($t:ty) => {
            std::ptr::read_unaligned(p as *const $t)
        };
    }
    match (rt.type_get_type)(ty) {
        0x02 => json!(rd!(u8) != 0),
        0x03 => json!(char::from_u32(rd!(u16) as u32)
            .map(String::from)
            .unwrap_or_default()),
        0x04 => json!(rd!(i8)),
        0x05 => json!(rd!(u8)),
        0x06 => json!(rd!(i16)),
        0x07 => json!(rd!(u16)),
        0x08 => json!(rd!(i32)),
        0x09 => json!(rd!(u32)),
        0x0a => json!(rd!(i64)),
        0x0b => json!(rd!(u64)),
        0x0c => finite_json(rd!(f32) as f64),
        0x0d => finite_json(rd!(f64)),
        0x0e => json!(read_dialog_string(rd!(*const u8))),
        0x11 => {
            let class = (rt.class_from_type)(ty);
            if !class.is_null() && (rt.class_is_enum)(class) {
                return json!(rd!(i32));
            }
            let name = if class.is_null() {
                String::new()
            } else {
                rt.class_full_name(class)
            };
            match name.as_str() {
                "UnityEngine.Vector2" => vec_json(p, 2),
                "UnityEngine.Vector3" => vec_json(p, 3),
                "UnityEngine.Vector4" | "UnityEngine.Color" | "UnityEngine.Quaternion" => {
                    vec_json(p, 4)
                }
                _ => json!({ "$struct": name }),
            }
        }
        0x12 | 0x15 | 0x1c | 0x1d | 0x14 => {
            // SAFETY: GENERICINST can be a struct (Nullable, ValueTuple, KeyValuePair): the field
            // then holds inline data, and reading it as a pointer crashes the game.
            let declared = (rt.class_from_type)(ty);
            if !declared.is_null() && (rt.class_is_valuetype)(declared) {
                return json!({ "$struct": rt.class_full_name(declared) });
            }
            let target = rd!(*mut c_void);
            if !object_readable(target) {
                return Value::Null;
            }
            let class = (rt.object_get_class)(target);
            if class.is_null() {
                return Value::Null;
            }
            let class_name = rt.class_full_name(class);
            let ancestry = rt.ancestry(class);
            if ancestry.iter().any(|a| a == "UnityEngine.Object") {
                if !alive(target) {
                    return json!({ "$ref": class_name, "destroyed": true });
                }
                return json!({ "$ref": class_name, "name": rt.name_of(target) });
            }
            if class_name == "System.String" {
                return json!(read_dialog_string(target as *const u8));
            }
            let mut v = json!({ "$ref": class_name });
            if class_name.ends_with("[]") || (rt.type_get_type)(ty) == 0x1d {
                v["length"] = json!(array_len(target as *const u8));
            }
            v
        }
        _ => Value::Null,
    }
}

fn finite_json(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        Value::Null
    }
}

unsafe fn vec_json(p: *const u8, n: usize) -> Value {
    let items: Vec<Value> = (0..n)
        .map(|i| finite_json(std::ptr::read_unaligned(p.add(i * 4) as *const f32) as f64))
        .collect();
    Value::Array(items)
}

/// Serializes one component's readable fields.
unsafe fn component_json(rt: &mut Rt, component: *mut c_void) -> Value {
    let class = (rt.object_get_class)(component);
    let full = rt.class_full_name(class);
    let ancestry = rt.ancestry(class);
    let has = |n: &str| ancestry.iter().any(|a| a == n);
    let mut v = json!({ "type": full });

    if has("UnityEngine.Behaviour") {
        let a = rt.find_method(class, "get_enabled", 0);
        if a != 0 {
            let f: BoolFn0 = std::mem::transmute(a);
            v["enabled"] = json!(f(component) != 0);
        }
    }
    if has("UnityEngine.UI.Text") || has("TMPro.TMP_Text") || has("UnityEngine.UI.InputField") {
        let a = rt.find_method(class, "get_text", 0);
        if a != 0 {
            let f: ObjFn0 = std::mem::transmute(a);
            v["text"] = json!(read_dialog_string(f(component) as *const u8));
        }
    }
    if has("UnityEngine.UI.Text") {
        let a = rt.find_method(class, "get_fontSize", 0);
        if a != 0 {
            let f: IntFn0 = std::mem::transmute(a);
            v["font_size"] = json!(f(component));
        }

        let a = rt.find_method(class, "get_alignment", 0);
        if a != 0 {
            let f: IntFn0 = std::mem::transmute(a);
            v["align"] = json!(f(component));
        }
    }
    if has("UnityEngine.UI.Graphic") {
        let offset = rt.field_offset(class, "m_Color");
        if offset != 0 {
            v["color"] = vec_json((component as *const u8).add(offset), 4);
        }
    }
    if has("UnityEngine.UI.Image") {
        let a = rt.find_method(class, "get_sprite", 0);
        if a != 0 {
            let f: ObjFn0 = std::mem::transmute(a);
            let sprite = f(component);
            if alive(sprite) {
                v["sprite"] = json!(rt.name_of(sprite));
            }
        }
    }
    if has("UnityEngine.UI.RawImage") {
        let a = rt.find_method(class, "get_texture", 0);
        if a != 0 {
            let f: ObjFn0 = std::mem::transmute(a);
            let tex = f(component);
            if alive(tex) {
                v["texture"] = json!(rt.name_of(tex));
            }
        }
    }
    if has("UnityEngine.UI.Selectable") {
        let a = rt.find_method(class, "get_interactable", 0);
        if a != 0 {
            let f: BoolFn0 = std::mem::transmute(a);
            v["interactable"] = json!(f(component) != 0);
        }
    }
    if has("UnityEngine.UI.Slider") {
        for (getter, key) in [
            ("get_value", "value"),
            ("get_minValue", "min"),
            ("get_maxValue", "max"),
        ] {
            let a = rt.find_method(class, getter, 0);
            if a != 0 {
                let f: FloatFn0 = std::mem::transmute(a);
                v[key] = finite_json(f(component) as f64);
            }
        }
        let a = rt.find_method(class, "get_wholeNumbers", 0);
        if a != 0 {
            let f: BoolFn0 = std::mem::transmute(a);
            v["whole_numbers"] = json!(f(component) != 0);
        }
    }
    if has("UnityEngine.UI.Toggle") {
        let a = rt.find_method(class, "get_isOn", 0);
        if a != 0 {
            let f: BoolFn0 = std::mem::transmute(a);
            v["is_on"] = json!(f(component) != 0);
        }
    }

    let is_game_dialog = full.starts_with("Gallop.") && full.contains("Dialog");
    if is_game_dialog {
        v["fields"] = shallow_fields(rt, component, true);
    }
    v
}

pub(super) unsafe fn world_rect(rt: &mut Rt, transform: *mut c_void) -> Option<Value> {
    let [x0, y0, x1, y1] = world_rect_raw(rt, transform)?;
    let r = |v: f32| (v as f64 * 10_000.0).round() / 10_000.0;
    Some(json!([r(x0), r(y0), r(x1), r(y1)]))
}

pub(super) unsafe fn world_rect_raw(rt: &mut Rt, transform: *mut c_void) -> Option<[f32; 4]> {
    let class = (rt.object_get_class)(transform);
    if !rt
        .ancestry(class)
        .iter()
        .any(|a| a == "UnityEngine.RectTransform")
    {
        return None;
    }
    let array = if rt.corners != 0 {
        rt.corners as *mut c_void
    } else {
        let a = (rt.array_new)(rt.vector3_class as *mut c_void, 4);
        if a.is_null() {
            return None;
        }

        if let Some(pin) = rt.gchandle_new {
            if pin(a, false) != 0 {
                rt.corners = a as usize;
            }
        }
        a
    };
    (rt.rect_world_corners)(transform, array);
    let base = (array as *const u8).add(0x20);
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for i in 0..4 {
        let x = std::ptr::read_unaligned(base.add(i * 12) as *const f32);
        let y = std::ptr::read_unaligned(base.add(i * 12 + 4) as *const f32);
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    Some([x0, y0, x1, y1])
}

/// Recursive capture of a UI subtree.
unsafe fn walk(
    rt: &mut Rt,
    transform: *mut c_void,
    depth: usize,
    parent_hidden: bool,
    st: &mut Walk,
) -> Value {
    if !alive(transform) || !st.visited.insert(transform as usize) {
        return Value::Null;
    }
    let go = (rt.component_game_object)(transform);
    let active = alive(go) && (rt.go_active_self)(go) != 0;
    let hidden = parent_hidden || !active;

    let budget_left = if hidden {
        st.hidden_nodes < MAX_INACTIVE_NODES
    } else {
        st.nodes < MAX_NODES
    };
    if !budget_left {
        st.truncated = true;
        return json!({ "name": rt.name_of(transform), "active": active, "omitted": true });
    }
    if hidden {
        st.hidden_nodes += 1;
    } else {
        st.nodes += 1;
    }
    let mut node = json!({
        "name": rt.name_of(transform),
        "active": active,
    });
    if let Some(rect) = world_rect(rt, transform) {
        node["rect"] = rect;
    }
    if alive(go) {
        let list = (rt.go_get_components)(
            go,
            rt.component_type_object as *mut c_void,
            true,
            false,
            true,
            false,
            std::ptr::null_mut(),
        ) as *const u8;
        let mut components = Vec::new();
        let n = array_len(list);
        for i in 0..n.min(MAX_COMPONENTS_PER_NODE) {
            let c = array_item(list, i);
            if !alive(c) {
                continue;
            }
            let class = (rt.object_get_class)(c);
            let name = rt.class_full_name(class);

            if matches!(
                name.as_str(),
                "UnityEngine.Transform"
                    | "UnityEngine.RectTransform"
                    | "UnityEngine.CanvasRenderer"
            ) {
                continue;
            }
            components.push(component_json(rt, c));
        }
        if n > MAX_COMPONENTS_PER_NODE {
            st.truncated = true;
        }
        if !components.is_empty() {
            node["components"] = Value::Array(components);
        }
    }
    let count = (rt.transform_child_count)(transform).max(0) as usize;
    if count > 0 {
        if depth >= MAX_DEPTH {
            node["children_omitted"] = json!(count);
            st.truncated = true;
        } else {
            let mut children = Vec::new();
            for i in 0..count {
                let child = (rt.transform_get_child)(transform, i as i32);
                let mut v = walk(rt, child, depth + 1, hidden, st);
                if !v.is_null() {
                    v["i"] = json!(i);
                    children.push(v);
                }
            }
            node["children"] = Value::Array(children);
        }
    }
    node
}

fn button_component(node: &Value) -> Option<(&Value, bool)> {
    node.get("components")?.as_array()?.iter().find_map(|c| {
        c.get("interactable")?;
        let t = c.get("type")?.as_str()?;
        if t.contains("InputField") {
            Some((c, true))
        } else if t.contains("Button") {
            Some((c, false))
        } else {
            None
        }
    })
}

fn is_input_block(node: &Value) -> bool {
    node.get("name").and_then(|v| v.as_str()) == Some("InputBlock")
}

fn collect_parts(node: &Value, texts: &mut Vec<String>, buttons: &mut Vec<String>) {
    if node.get("active").and_then(|v| v.as_bool()) == Some(false) {
        return;
    }
    if is_input_block(node) {
        return;
    }
    if let Some((button, is_input)) = button_component(node) {
        let mut label = Vec::new();
        collect_texts(node, &mut label);
        let mut name = if is_input {
            "[input] ".to_owned()
        } else {
            String::new()
        };
        name += &if label.is_empty() {
            node.get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned()
        } else {
            label.join(" ")
        };
        if button.get("interactable").and_then(|v| v.as_bool()) == Some(false) {
            name.push_str(" (locked)");
        }
        if buttons.len() < 32 {
            buttons.push(name);
        }
        return;
    }
    if let Some(cs) = node.get("components").and_then(|v| v.as_array()) {
        for c in cs {
            if let Some(t) = c.get("text").and_then(|v| v.as_str()) {
                let t = t.trim();
                if !t.is_empty() && texts.len() < 64 {
                    texts.push(t.to_owned());
                }
            }
        }
    }
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for child in children {
            collect_parts(child, texts, buttons);
        }
    }
}

fn collect_texts(node: &Value, out: &mut Vec<String>) {
    if node.get("active").and_then(|v| v.as_bool()) == Some(false) {
        return;
    }
    if let Some(cs) = node.get("components").and_then(|v| v.as_array()) {
        for c in cs {
            if let Some(t) = c.get("text").and_then(|v| v.as_str()) {
                let t = t.trim();
                if !t.is_empty() && out.len() < 64 {
                    out.push(t.to_owned());
                }
            }
        }
    }
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for child in children {
            collect_texts(child, out);
        }
    }
}

/// Captures the full tree of one open dialog and stores it as JSON.
unsafe fn capture(p: &Pending) -> Result<(DialogTraceSummary, Value), String> {
    let api = API.ok_or("API not ready")?;
    let mut guard = RT.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(Rt::load(&api)?);
    }
    let rt = guard.as_mut().unwrap();

    let dialog = p.dialog as *mut c_void;
    if !alive(dialog) {
        return Err("DialogCommon was destroyed".into());
    }
    let dialog_class = rt.class_full_name((rt.object_get_class)(dialog));

    let mut data_json = Value::Null;
    let mut contents_class = None;
    let data = p.data as *mut c_void;
    if p.data >= 0x10000 {
        data_json = json!({
            "type": rt.class_full_name((rt.object_get_class)(data)),
            "fields": shallow_fields(rt, data, false),
        });
        let contents = std::ptr::read_unaligned(
            (data as *const u8).add(OFF_CONTENTS_OBJECT) as *const *mut c_void
        );
        if alive(contents) {
            let list = (rt.go_get_components)(
                contents,
                rt.component_type_object as *mut c_void,
                true,
                false,
                true,
                false,
                std::ptr::null_mut(),
            ) as *const u8;
            for i in 0..array_len(list).min(MAX_COMPONENTS_PER_NODE) {
                let c = array_item(list, i);
                if !alive(c) {
                    continue;
                }
                let name = rt.class_full_name((rt.object_get_class)(c));
                if name.starts_with("Gallop.") {
                    contents_class = Some(name);
                    break;
                }
            }
            if contents_class.is_none() {
                contents_class = Some(format!("GameObject:{}", rt.name_of(contents)));
            }
        }
    }

    let mut st = Walk {
        nodes: 0,
        hidden_nodes: 0,
        truncated: false,
        visited: HashSet::new(),
    };
    let root = (rt.component_transform)(dialog);
    let tree = walk(rt, root, 0, false, &mut st);
    st.nodes += st.hidden_nodes;

    let mut texts = Vec::new();
    let mut buttons = Vec::new();
    collect_parts(&tree, &mut texts, &mut buttons);
    let text = if p.text.is_empty() {
        texts.join(" · ")
    } else {
        p.text.clone()
    };
    let title = if p.title.is_empty() {
        texts.first().cloned().unwrap_or_default()
    } else {
        p.title.clone()
    };
    let now = now_millis();

    let summary = DialogTraceSummary {
        id: 0,
        source: p.source,
        captured_ms: now,
        title: title.clone(),
        text: truncate(&text, 400),
        contents_class: contents_class.clone(),
        buttons: buttons.clone(),
        node_count: st.nodes,
        truncated: st.truncated,
        approx_bytes: 0,
        action: p.action.clone(),
        open: false,
    };
    let body = json!({
        "source": p.source,
        "action": p.action,
        "captured_ms": now,
        "dialog_class": dialog_class,
        "contents_class": contents_class,
        "title": p.title,
        "text": p.text,
        "visible_texts": texts,
        "buttons": buttons,
        "data": data_json,
        "node_count": st.nodes,
        "truncated": st.truncated,
        "tree": tree,
    });
    Ok((summary, body))
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(max).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests;
