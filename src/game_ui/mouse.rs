//! Mouse (debug): maps UI buttons to their handler methods from process memory, read-only.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::dialog_tree::{alive, array_item, array_len, object_readable, readable, with_rt, Rt};
use super::dialogs::read_dialog_string;
use super::mouse_code;
use crate::runtime::run_on_main as on_main;
use crate::telemetry::*;

mod trace;
pub(crate) use trace::*;

mod graph;
pub(crate) use graph::*;

mod atlas;
pub(crate) use atlas::*;

const MAX_NODES: usize = 30_000;
const MAX_BUTTONS: usize = 4_000;
const MAX_DEPTH: usize = 64;
const MAX_LIST_ITEMS: usize = 32;
const MAX_ARRAY_ITEMS: usize = 64;
const MAX_UNWRAP_DEPTH: usize = 3;
const MAX_LABEL_TEXTS: usize = 3;
const MAX_LABEL_CHARS: usize = 80;
const MAX_OWNER_COMPONENTS: usize = 20_000;

const MIN_INTERVAL_MS: u64 = 1_000;

const FIELD_ATTRIBUTE_STATIC: i32 = 0x0010;
const IL2CPP_TYPE_CLASS: i32 = 0x12;
const IL2CPP_TYPE_SZARRAY: i32 = 0x1d;
const IL2CPP_TYPE_GENERICINST: i32 = 0x15;
const IL2CPP_TYPE_OBJECT: i32 = 0x1c;
const FIELD_ATTRIBUTE_LITERAL: i32 = 0x0040;
const IL2CPP_TYPE_GENERICINST_U: i32 = 0x15;

static METHOD_API: Mutex<Option<MethodApi>> = Mutex::new(None);
static CLASS_NAMES: Mutex<Option<ClassNames>> = Mutex::new(None);

type MethodNameFn = unsafe extern "C" fn(*const c_void) -> *const c_char;
type MethodClassFn = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type MethodIsInstanceFn = unsafe extern "C" fn(*const c_void) -> bool;
type ClassDeclaringFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type ClassMethodsFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *const c_void;
type BoolFn0 = unsafe extern "C" fn(*mut c_void) -> u8;
type ObjFn0 = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type MethodReturnTypeFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FieldStaticValueFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type ClassTypeFn = unsafe extern "C" fn(*mut c_void) -> *const c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleA(name: *const u8) -> *mut c_void;
}

type ClassNames = std::sync::Arc<Vec<(String, usize)>>;

#[derive(Clone, Copy)]
struct MethodApi {
    get_name: MethodNameFn,
    get_class: MethodClassFn,
    is_instance: MethodIsInstanceFn,
    declaring_type: ClassDeclaringFn,
    class_methods: ClassMethodsFn,
    return_type: MethodReturnTypeFn,

    field_static_value: FieldStaticValueFn,
    class_type: ClassTypeFn,
    game_assembly: usize,
}

struct FieldInfo {
    name: String,
    declared_in: String,
    offset: usize,

    kind: i32,
}

struct Scan<'a> {
    rt: &'a mut Rt,
    mapi: MethodApi,

    offsets: HashMap<(usize, String), Option<usize>>,

    ref_fields: HashMap<usize, Vec<FieldInfo>>,
    visited: HashSet<usize>,
    nodes: usize,
    truncated: bool,
    buttons: Vec<Value>,

    button_index: HashMap<usize, usize>,

    owners: Vec<(*mut c_void, *mut c_void)>,

    field_names: HashMap<usize, HashMap<usize, (String, usize)>>,

    names: Option<std::sync::Arc<Vec<(String, usize)>>>,

    static_callbacks: HashMap<(String, usize), Vec<usize>>,
}

impl<'a> Scan<'a> {
    fn new(rt: &'a mut Rt, mapi: MethodApi) -> Self {
        Scan {
            rt,
            mapi,
            offsets: HashMap::new(),
            ref_fields: HashMap::new(),
            visited: HashSet::new(),
            nodes: 0,
            truncated: false,
            buttons: Vec::new(),
            button_index: HashMap::new(),
            owners: Vec::new(),
            field_names: HashMap::new(),
            names: None,
            static_callbacks: HashMap::new(),
        }
    }

    unsafe fn class_of(&self, obj: *mut c_void) -> *mut c_void {
        if !object_readable(obj) {
            return std::ptr::null_mut();
        }
        (self.rt.object_get_class)(obj)
    }

    unsafe fn offset(&mut self, class: *mut c_void, name: &str) -> Option<usize> {
        if class.is_null() {
            return None;
        }
        let key = (class as usize, name.to_owned());
        if let Some(o) = self.offsets.get(&key) {
            return *o;
        }
        let o = self.rt.field_offset_named(class, name);
        self.offsets.insert(key, o);
        o
    }

    unsafe fn ptr_field(&mut self, obj: *mut c_void, name: &str) -> *mut c_void {
        let class = self.class_of(obj);
        let Some(off) = self.offset(class, name) else {
            return std::ptr::null_mut();
        };
        let at = (obj as *const u8).add(off);
        if !readable(at as *const c_void, 8) {
            return std::ptr::null_mut();
        }
        std::ptr::read_unaligned(at as *const *mut c_void)
    }

    unsafe fn i32_field(&mut self, obj: *mut c_void, name: &str) -> Option<i32> {
        let class = self.class_of(obj);
        let off = self.offset(class, name)?;
        let at = (obj as *const u8).add(off);
        readable(at as *const c_void, 4).then(|| std::ptr::read_unaligned(at as *const i32))
    }

    unsafe fn list_items(&mut self, list: *mut c_void) -> Vec<*mut c_void> {
        let items = self.ptr_field(list, "_items");
        let size = self.i32_field(list, "_size").unwrap_or(0).max(0) as usize;
        if !object_readable(items) {
            return Vec::new();
        }
        let n = size.min(array_len(items as *const u8)).min(MAX_LIST_ITEMS);
        if !readable((items as *const u8).add(0x20) as *const c_void, n * 8) {
            return Vec::new();
        }
        (0..n).map(|i| array_item(items as *const u8, i)).collect()
    }

    unsafe fn class_name(&mut self, class: *mut c_void) -> String {
        if class.is_null() {
            return String::new();
        }
        let mut name = self.rt.class_full_name(class);
        let mut outer = (self.mapi.declaring_type)(class);
        let mut guard = 0;
        while !outer.is_null() && guard < 4 {
            name = format!("{}.{}", self.rt.class_full_name(outer), name);
            outer = (self.mapi.declaring_type)(outer);
            guard += 1;
        }
        name
    }

    unsafe fn is_delegate(&mut self, obj: *mut c_void) -> bool {
        let class = self.class_of(obj);
        !class.is_null()
            && self
                .rt
                .ancestry(class)
                .iter()
                .any(|a| a == "System.Delegate")
    }

    unsafe fn rva(&self, p: usize) -> Option<String> {
        (self.mapi.game_assembly != 0 && p > self.mapi.game_assembly)
            .then(|| format!("{:#x}", p - self.mapi.game_assembly))
    }

    /// Resolves a delegate to the methods it really calls, unwrapping closures.
    unsafe fn delegate_targets(
        &mut self,
        d: *mut c_void,
        depth: usize,
        via: &[Value],
    ) -> Vec<Value> {
        if !self.is_delegate(d) {
            return Vec::new();
        }

        let subs = self.ptr_field(d, "delegates");
        if object_readable(subs) {
            let n = array_len(subs as *const u8).min(MAX_ARRAY_ITEMS);
            if n > 0 && readable((subs as *const u8).add(0x20) as *const c_void, n * 8) {
                let mut out = Vec::new();
                for i in 0..n {
                    let sub = array_item(subs as *const u8, i);
                    if sub != d {
                        out.extend(self.delegate_targets(sub, depth, via));
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
        let method = self.ptr_field(d, "method");
        let method_ptr = self.ptr_field(d, "method_ptr") as usize;
        let target = self.ptr_field(d, "m_target");
        let (name, class) = if readable(method as *const c_void, 0x20) {
            let name = cstr((self.mapi.get_name)(method));
            let class = (self.mapi.get_class)(method);
            (name, self.class_name(class))
        } else {
            (String::new(), String::new())
        };
        let target_class = {
            let c = self.class_of(target);
            self.class_name(c)
        };
        let me = json!({
            "method": name,
            "class": class,
            "target": if target_class.is_empty() { Value::Null } else { json!(target_class) },
            "rva": self.rva(method_ptr),

            "_mi": method as usize,
            "_obj": target as usize,
        });

        if depth < MAX_UNWRAP_DEPTH && target_class.contains("<>c__DisplayClass") {
            let mut inner_via = via.to_vec();
            let mut shown = me.clone();
            strip_internal(&mut shown);
            inner_via.push(shown);
            let mut inner = Vec::new();
            let mut this_class = Value::Null;
            let target_cls = self.class_of(target);
            for f in self.reference_fields(target_cls) {
                let at = (target as *const u8).add(f.offset);
                if !readable(at as *const c_void, 8) {
                    continue;
                }
                let v = std::ptr::read_unaligned(at as *const *mut c_void);
                if f.name == "<>4__this" {
                    let c = self.class_of(v);
                    this_class = json!(self.class_name(c));
                } else if self.is_delegate(v) {
                    inner.extend(self.delegate_targets(v, depth + 1, &inner_via));
                }
            }
            if !inner.is_empty() {
                return inner;
            }
            let mut me = me;
            me["closure_this"] = this_class;
            me["via"] = json!(via);
            return vec![me];
        }
        let mut me = me;
        if !via.is_empty() {
            me["via"] = json!(via);
        }
        vec![me]
    }

    unsafe fn event_handlers(&mut self, ev: *mut c_void, event: &str) -> Vec<Value> {
        let mut out = Vec::new();
        if !object_readable(ev) {
            return out;
        }
        let calls = self.ptr_field(ev, "m_Calls");
        let runtime = self.ptr_field(calls, "m_RuntimeCalls");
        for call in self.list_items(runtime) {
            let d = self.ptr_field(call, "Delegate");
            for mut h in self.delegate_targets(d, 0, &[]) {
                h["event"] = json!(event);
                h["source"] = json!("runtime");
                out.push(h);
            }
        }
        let group = self.ptr_field(ev, "m_PersistentCalls");
        let defs = self.ptr_field(group, "m_Calls");
        for call in self.list_items(defs) {
            let target = self.ptr_field(call, "m_Target");
            let method = read_dialog_string(self.ptr_field(call, "m_MethodName") as *const u8);
            let target_class = {
                let c = self.class_of(target);
                self.class_name(c)
            };
            let cls = self.class_of(target);
            let mi = match std::ffi::CString::new(method.as_str()) {
                Ok(c) if !cls.is_null() => {
                    (self.rt.class_get_method_from_name)(cls, c.as_ptr(), -1)
                }
                _ => std::ptr::null_mut(),
            };
            out.push(json!({
                "event": event,
                "source": "persistent",
                "method": method,
                "class": target_class,
                "target": if alive(target) { json!(self.rt.name_of(target)) } else { Value::Null },
                "_mi": mi as usize,
                "_obj": target as usize,
            }));
        }
        out
    }

    /// Class and array fields of `class` and its bases, stopping at UnityEngine / System types.
    unsafe fn reference_fields(&mut self, class: *mut c_void) -> Vec<FieldInfo> {
        if class.is_null() {
            return Vec::new();
        }
        if let Some(v) = self.ref_fields.get(&(class as usize)) {
            return v
                .iter()
                .map(|f| FieldInfo {
                    name: f.name.clone(),
                    declared_in: f.declared_in.clone(),
                    offset: f.offset,
                    kind: f.kind,
                })
                .collect();
        }
        let mut out = Vec::new();
        let mut k = class;
        while !k.is_null() {
            let full = self.rt.class_full_name(k);
            if full.starts_with("UnityEngine.")
                || full.starts_with("System.")
                || full.starts_with("TMPro.")
            {
                break;
            }
            let mut iter: *mut c_void = std::ptr::null_mut();
            loop {
                let f = (self.rt.class_get_fields)(k, &mut iter);
                if f.is_null() {
                    break;
                }
                if (self.rt.field_get_flags)(f) & FIELD_ATTRIBUTE_STATIC != 0 {
                    continue;
                }
                let ty = (self.rt.field_get_type)(f);
                let kind = if ty.is_null() {
                    0
                } else {
                    (self.rt.type_get_type)(ty)
                };
                let offset = (self.rt.field_get_offset)(f);
                if offset == 0
                    || !matches!(
                        kind,
                        IL2CPP_TYPE_CLASS
                            | IL2CPP_TYPE_SZARRAY
                            | IL2CPP_TYPE_GENERICINST
                            | IL2CPP_TYPE_OBJECT
                    )
                {
                    continue;
                }
                out.push(FieldInfo {
                    name: cstr((self.rt.field_get_name)(f)),
                    declared_in: full.clone(),
                    offset,
                    kind,
                });
            }
            k = (self.rt.class_get_parent)(k);
        }
        let copy = out
            .iter()
            .map(|f| FieldInfo {
                name: f.name.clone(),
                declared_in: f.declared_in.clone(),
                offset: f.offset,
                kind: f.kind,
            })
            .collect();
        self.ref_fields.insert(class as usize, copy);
        out
    }

    unsafe fn method_parts(&mut self, mi: usize) -> (*mut c_void, String, String) {
        if !readable(mi as *const c_void, 0x20) {
            return (std::ptr::null_mut(), String::new(), String::new());
        }
        let class = (self.mapi.get_class)(mi as *const c_void);
        let name = cstr((self.mapi.get_name)(mi as *const c_void));
        (class, self.class_name(class), name)
    }

    unsafe fn method_label(&mut self, mi: usize) -> String {
        let (_, class, name) = self.method_parts(mi);
        format!("{}.{}", short_class(&class), name)
    }

    unsafe fn class_is_delegate(&mut self, class: *mut c_void) -> bool {
        !class.is_null()
            && self
                .rt
                .ancestry(class)
                .iter()
                .any(|a| a == "System.MulticastDelegate")
    }

    unsafe fn should_follow(&mut self, class: *mut c_void) -> bool {
        if class.is_null() {
            return false;
        }
        let ns = cstr((self.rt.class_get_namespace)(class));
        ns.is_empty() || ns == "Gallop" || ns.starts_with("Gallop.")
    }

    unsafe fn field_at(&mut self, class: *mut c_void, offset: usize) -> Option<(String, usize)> {
        if class.is_null() {
            return None;
        }
        if !self.field_names.contains_key(&(class as usize)) {
            let mut names = HashMap::new();
            let mut k = class;
            while !k.is_null() {
                let mut iter: *mut c_void = std::ptr::null_mut();
                loop {
                    let f = (self.rt.class_get_fields)(k, &mut iter);
                    if f.is_null() {
                        break;
                    }
                    if (self.rt.field_get_flags)(f) & FIELD_ATTRIBUTE_STATIC != 0 {
                        continue;
                    }
                    let ty = (self.rt.field_get_type)(f);
                    let tclass = if ty.is_null() {
                        0
                    } else {
                        (self.rt.class_from_type)(ty) as usize
                    };
                    names
                        .entry((self.rt.field_get_offset)(f))
                        .or_insert_with(|| (cstr((self.rt.field_get_name)(f)), tclass));
                }
                k = (self.rt.class_get_parent)(k);
            }
            self.field_names.insert(class as usize, names);
        }
        self.field_names[&(class as usize)].get(&offset).cloned()
    }

    unsafe fn field_name_at(&mut self, class: *mut c_void, offset: usize) -> Option<String> {
        self.field_at(class, offset).map(|(n, _)| n)
    }

    unsafe fn field_class_at(&mut self, class: *mut c_void, offset: usize) -> *mut c_void {
        self.field_at(class, offset)
            .map(|(_, c)| c as *mut c_void)
            .unwrap_or(std::ptr::null_mut())
    }

    unsafe fn return_class(&mut self, map: &mouse_code::MethodMap, code: usize) -> *mut c_void {
        let Some(mi) = map.method_at(code) else {
            return std::ptr::null_mut();
        };
        let ty = (self.mapi.return_type)(mi as *const c_void);
        if ty.is_null() {
            return std::ptr::null_mut();
        }
        (self.rt.class_from_type)(ty)
    }

    unsafe fn related(&mut self, a: *mut c_void, b: *mut c_void) -> bool {
        if a.is_null() || b.is_null() {
            return false;
        }
        if a == b {
            return true;
        }
        let na = self.rt.class_full_name(a);
        let nb = self.rt.class_full_name(b);
        self.rt.ancestry(a).contains(&nb) || self.rt.ancestry(b).contains(&na)
    }

    unsafe fn holder_of(
        &mut self,
        map: &mouse_code::MethodMap,
        origin: mouse_code::Origin,
        class: *mut c_void,
    ) -> Option<(*mut c_void, usize, String)> {
        match origin {
            mouse_code::Origin::Field(off) => {
                let n = self
                    .field_name_at(class, off)
                    .unwrap_or_else(|| format!("+{off:#x}"));
                Some((class, off, n))
            }
            mouse_code::Origin::Field2(a, off) => {
                let (an, ac) = self.field_at(class, a)?;
                let ac = ac as *mut c_void;
                let n = self
                    .field_name_at(ac, off)
                    .unwrap_or_else(|| format!("+{off:#x}"));
                Some((ac, off, format!("{an}.{n}")))
            }
            mouse_code::Origin::Field3(a, b, off) => {
                let (an, ac) = self.field_at(class, a)?;
                let (bn, bc) = self.field_at(ac as *mut c_void, b)?;
                let bc = bc as *mut c_void;
                let n = self
                    .field_name_at(bc, off)
                    .unwrap_or_else(|| format!("+{off:#x}"));
                Some((bc, off, format!("{an}.{bn}.{n}")))
            }
            mouse_code::Origin::RetField(c, off) => {
                let rc = self.return_class(map, c);
                let label = map
                    .method_at(c)
                    .map(|m| self.method_label(m))
                    .unwrap_or_default();
                let n = self
                    .field_name_at(rc, off)
                    .unwrap_or_else(|| format!("+{off:#x}"));
                Some((rc, off, format!("{label}().{n}")))
            }
            _ => None,
        }
    }

    unsafe fn origin_text(
        &mut self,
        map: &mouse_code::MethodMap,
        origin: mouse_code::Origin,
        class: *mut c_void,
    ) -> Option<String> {
        use mouse_code::Origin as O;
        Some(match origin {
            O::Imm(v) => v.to_string(),
            O::This => "this".to_string(),
            O::Param(i) => format!("parameter {i}"),
            O::Field(_) | O::Field2(..) | O::Field3(..) | O::RetField(..) => {
                format!("this.{}", self.holder_of(map, origin, class)?.2)
            }
            O::Ret(c) => format!("{}()", map.method_at(c).map(|m| self.method_label(m))?),
            O::Class(c) => {
                let n = self.class_name(c as *mut c_void);
                format!("typeof {}", short_class(&n))
            }
            O::Method(m) => format!("method {}", self.method_label(m)),
            O::Delegate(m) => format!("callback {}", self.method_label(m)),
            O::Str(s) => format!("\"{}\"", truncate(&read_dialog_string(s as *const u8), 60)),
            O::Alloc(_) => "new …".to_string(),
            O::Unknown => return None,
        })
    }

    unsafe fn static_callbacks_at(
        &mut self,
        map: &mouse_code::MethodMap,
        index: &mouse_code::CodeIndex,
        holder: *mut c_void,
        off: usize,
    ) -> Vec<usize> {
        if holder.is_null() {
            return Vec::new();
        }
        let key = (self.rt.class_full_name(holder), off);
        if let Some(v) = self.static_callbacks.get(&key) {
            return v.clone();
        }
        let mut out: Vec<usize> = Vec::new();
        for st in index.stores_at(off).take(20_000) {
            let owner_class = mouse_code::method_class(st.owner) as *mut c_void;
            let base_class = match st.base {
                mouse_code::Origin::This => owner_class,
                mouse_code::Origin::Field(a) => self.field_class_at(owner_class, a),
                mouse_code::Origin::Ret(c) => self.return_class(map, c),
                _ => std::ptr::null_mut(),
            };
            if self.related(base_class, holder) && !out.contains(&st.handler) {
                out.push(st.handler);
            }
        }
        self.static_callbacks.insert(key, out.clone());
        out
    }

    fn coroutine_class(&self, class_full: &str, name: &str) -> Option<usize> {
        let names = self.names.as_ref()?;
        let prefix = format!("{class_full}.<{name}>d__");
        let i = names.partition_point(|(n, _)| n.as_str() < prefix.as_str());
        names
            .get(i)
            .filter(|(n, _)| n.starts_with(&prefix))
            .map(|(_, c)| *c)
    }

    unsafe fn read_ptr_at(&self, obj: *mut c_void, off: usize) -> *mut c_void {
        if !object_readable(obj) {
            return std::ptr::null_mut();
        }
        let at = (obj as *const u8).add(off);
        if !readable(at as *const c_void, 8) {
            return std::ptr::null_mut();
        }
        std::ptr::read_unaligned(at as *const *mut c_void)
    }

    unsafe fn args_text(
        &mut self,
        map: &mouse_code::MethodMap,
        args: &[mouse_code::Origin; 4],
        class: *mut c_void,
        instance: bool,
    ) -> Vec<String> {
        use mouse_code::Origin as O;
        const REGS: [&str; 4] = ["rcx", "rdx", "r8", "r9"];
        let mut out = Vec::new();
        for (i, a) in args.iter().enumerate() {
            if !instance && matches!(a, O::This | O::Field(_) | O::Field2(..) | O::Field3(..)) {
                continue;
            }
            if let Some(text) = self.origin_text(map, *a, class) {
                out.push(format!("{}={}", REGS[i], text));
            }
        }
        out
    }

    /// Call tree of `mi` (on the live object when known), keeping only branches that reach an
    /// effect or callback.
    #[allow(clippy::too_many_arguments)]
    unsafe fn trace_method(
        &mut self,
        map: &mouse_code::MethodMap,
        mi: usize,
        obj: *mut c_void,
        depth: usize,
        visited: &mut HashSet<usize>,
        budget: &mut usize,
        effects: &mut Vec<Value>,
        later: bool,
        deadline: std::time::Instant,
    ) -> Value {
        let (class, class_name, name) = self.method_parts(mi);
        let mut node = json!({ "label": format!("{}.{}", short_class(&class_name), name) });
        if class.is_null() {
            return node;
        }
        let code = std::ptr::read_unaligned(mi as *const usize);
        if code == 0 {
            node["note"] = json!("no code");
            return node;
        }
        node["rva"] = json!(self.rva(code));
        if map.shared(code) > 1 {
            node["note"] = json!(format!("code shared with {} methods", map.shared(code)));
        }
        let a = mouse_code::analyze(map, code);
        let instance = (self.mapi.is_instance)(mi as *const c_void);
        let mut children: Vec<Value> = Vec::new();

        for call in &a.calls {
            if *budget == 0 || std::time::Instant::now() > deadline {
                node["truncated"] = json!(true);
                break;
            }
            *budget -= 1;
            let Some(cmi) = map.method_at(call.callee) else {
                continue;
            };
            let (cclass, cclass_name, cname) = self.method_parts(cmi);
            let short = short_class(&cclass_name).to_string();
            let label = format!("{short}.{cname}");
            let mut seq_leaf: Option<Value> = None;

            if cname == ".ctor" && self.class_is_delegate(cclass) {
                if let mouse_code::Origin::Method(target) = call.args[2] {
                    let mut child = json!({
                        "label": format!("creates callback → {}", self.method_label(target)),
                        "kind": "callback",
                    });
                    let (tclass, _, _) = self.method_parts(target);
                    if depth < MAX_TRACE_DEPTH
                        && self.should_follow(tclass)
                        && visited.insert(target)
                    {
                        let sub = self.trace_method(
                            map,
                            target,
                            std::ptr::null_mut(),
                            depth + 1,
                            visited,
                            budget,
                            effects,
                            true,
                            deadline,
                        );
                        if sub["children"].as_array().is_some_and(|c| !c.is_empty()) {
                            child["children"] = json!([sub]);
                        }
                    }
                    children.push(child);
                }
                continue;
            }

            if cname == "Invoke" && self.class_is_delegate(cclass) {
                let mut child = json!({ "kind": "callback" });
                let mut targets: Vec<(usize, *mut c_void)> = Vec::new();
                let recv = call.args[0];
                let holder = if instance {
                    self.holder_of(map, recv, class)
                } else {
                    None
                };
                if let Some((hclass, off, text)) = holder {
                    child["label"] = json!(format!("calls callback {text}"));
                    let live = matches!(recv, mouse_code::Origin::Field(_)) && object_readable(obj);
                    if live {
                        let d = self.read_ptr_at(obj, off);
                        for t in self.delegate_targets(d, 0, &[]) {
                            let tmi = t["_mi"].as_u64().unwrap_or(0) as usize;
                            let tobj = t["_obj"].as_u64().unwrap_or(0) as usize as *mut c_void;
                            if tmi != 0 {
                                targets.push((tmi, tobj));
                            }
                        }
                        child["source"] = json!("live object");
                    }
                    if targets.is_empty() {
                        if let Some(index) = mouse_code::index() {
                            for h in self.static_callbacks_at(map, &index, hclass, off) {
                                targets.push((h, std::ptr::null_mut()));
                            }
                            child["source"] = json!("code index");
                        }
                    }
                } else if let mouse_code::Origin::Param(i) = recv {
                    child["label"] = json!(format!("calls callback parameter {i}"));
                    if let Some(index) = mouse_code::index() {
                        for (h, _) in index.passed_to(code, i) {
                            if !targets.iter().any(|(t, _)| *t == h) {
                                targets.push((h, std::ptr::null_mut()));
                            }
                        }
                        child["source"] = json!("code index (passed in by the caller)");
                    }
                } else {
                    child["label"] = json!(format!("calls callback {label}"));
                }
                let mut subs = Vec::new();
                for (tmi, tobj) in targets.into_iter().take(MAX_STATIC_CALLBACKS) {
                    if depth < MAX_TRACE_DEPTH && visited.insert(tmi) {
                        subs.push(self.trace_method(
                            map,
                            tmi,
                            tobj,
                            depth + 1,
                            visited,
                            budget,
                            effects,
                            later,
                            deadline,
                        ));
                    } else {
                        subs.push(json!({ "label": self.method_label(tmi) }));
                    }
                }
                if subs.is_empty() {
                    child["note"] = json!("no method found bound to the callback");
                } else {
                    child["children"] = json!(subs);
                }
                children.push(child);
                continue;
            }

            let args = self.args_text(map, &call.args, class, instance);
            if let Some(kind) = mouse_code::classify_effect(&short, &cname) {
                let imms: Vec<i64> = call.args[1..]
                    .iter()
                    .filter_map(|a| match a {
                        mouse_code::Origin::Imm(v) => Some(*v),
                        _ => None,
                    })
                    .collect();
                let mut types: Vec<String> = Vec::new();
                for a in &call.args {
                    if let mouse_code::Origin::Class(c) = a {
                        types.push(short_class(&self.class_name(*c as *mut c_void)).to_string());
                    }
                }

                let first = usize::from((self.mapi.is_instance)(cmi as *const c_void));
                let view_id = match call.args[first] {
                    mouse_code::Origin::Imm(v) if v != 0 => Some(v),
                    _ => None,
                };
                effects.push(json!({
                    "kind": kind, "label": label, "args": args, "later": later,
                    "imms": imms, "types": types, "view_id": view_id,
                }));
                let leaf = json!({ "label": label, "kind": kind, "args": args });

                if kind != "sequence" {
                    children.push(leaf);
                    continue;
                }
                seq_leaf = Some(leaf);
            }

            if depth < MAX_TRACE_DEPTH && self.should_follow(cclass) && visited.insert(cmi) {
                let child_obj = match call.args[0] {
                    mouse_code::Origin::This if instance => obj,
                    mouse_code::Origin::Field(off) if instance => self.read_ptr_at(obj, off),
                    _ => std::ptr::null_mut(),
                };
                let sub = self.trace_method(
                    map,
                    cmi,
                    child_obj,
                    depth + 1,
                    visited,
                    budget,
                    effects,
                    later,
                    deadline,
                );
                if sub["children"].as_array().is_some_and(|c| !c.is_empty()) {
                    children.push(sub);
                    seq_leaf = None;
                }
            }
            if let Some(leaf) = seq_leaf {
                children.push(leaf);
            }
        }

        if !name.starts_with('<') && depth < MAX_TRACE_DEPTH {
            if let Some(co) = self.coroutine_class(&class_name, &name) {
                let c = std::ffi::CString::new("MoveNext").unwrap();
                let mn =
                    (self.rt.class_get_method_from_name)(co as *mut c_void, c.as_ptr(), 0) as usize;
                if mn != 0 && visited.insert(mn) {
                    let sub = self.trace_method(
                        map,
                        mn,
                        std::ptr::null_mut(),
                        depth + 1,
                        visited,
                        budget,
                        effects,
                        later,
                        deadline,
                    );
                    if sub["children"].as_array().is_some_and(|c| !c.is_empty()) {
                        children.push(json!({
                            "label": format!("coroutine {}", short_class(&self.class_name(co as *mut c_void))),
                            "kind": "coroutine",
                            "children": [sub],
                        }));
                    }
                }
            }
        }

        for r in &a.refs {
            if let mouse_code::Origin::Class(c) = *r {
                let n = self.class_name(c as *mut c_void);
                let short = short_class(&n);
                if short.starts_with("Dialog")
                    && short != "DialogManager"
                    && short != "DialogCommon"
                {
                    effects.push(json!({ "kind": "dialog_ref", "label": short, "later": later }));
                    children.push(
                        json!({ "label": format!("uses type {short}"), "kind": "dialog_ref" }),
                    );
                }
            }
        }
        if a.indirect > 0 {
            node["indirect"] = json!(a.indirect);
        }
        if a.cold_slots > 0 {
            node["cold_slots"] = json!(a.cold_slots);
        }
        node["children"] = json!(children);
        node
    }

    unsafe fn trace_buttons(
        &mut self,
        map: &mouse_code::MethodMap,
        deadline: std::time::Instant,
    ) -> usize {
        let mut skipped = 0;
        for b in 0..self.buttons.len() {
            let handlers: Vec<(usize, usize)> = self.buttons[b]["handlers"]
                .as_array()
                .map(|hs| {
                    hs.iter()
                        .map(|h| {
                            (
                                h["_mi"].as_u64().unwrap_or(0) as usize,
                                h["_obj"].as_u64().unwrap_or(0) as usize,
                            )
                        })
                        .filter(|(mi, _)| *mi != 0)
                        .collect()
                })
                .unwrap_or_default();
            if handlers.is_empty() {
                continue;
            }
            if std::time::Instant::now() > deadline {
                skipped += 1;
                continue;
            }
            let mut budget = TRACE_BUDGET_PER_BUTTON;
            let mut visited = HashSet::new();
            let mut effects = Vec::new();
            let mut trees = Vec::new();
            for (mi, obj) in handlers {
                visited.insert(mi);
                trees.push(self.trace_method(
                    map,
                    mi,
                    obj as *mut c_void,
                    0,
                    &mut visited,
                    &mut budget,
                    &mut effects,
                    false,
                    deadline,
                ));
            }
            let mut seen = HashSet::new();
            effects.retain(|e| seen.insert(format!("{}|{}|{}", e["kind"], e["label"], e["args"])));
            self.buttons[b]["effects"] = json!(effects);
            self.buttons[b]["trace"] = json!(trees);
        }
        skipped
    }

    unsafe fn getter_bool(
        &mut self,
        obj: *mut c_void,
        class: *mut c_void,
        name: &'static str,
    ) -> Option<bool> {
        let a = self.rt.find_method(class, name, 0);
        (a != 0).then(|| std::mem::transmute::<usize, BoolFn0>(a)(obj) != 0)
    }

    /// Walks the call graph from one method, following delegates and closures.
    unsafe fn walk(
        &mut self,
        t: *mut c_void,
        canvas: &str,
        path: &str,
        parent_active: bool,
        button: Option<usize>,
        depth: usize,
    ) {
        if depth > MAX_DEPTH || !alive(t) || !self.visited.insert(t as usize) {
            return;
        }
        if self.nodes >= MAX_NODES {
            self.truncated = true;
            return;
        }
        let go = (self.rt.component_game_object)(t);
        if !alive(go) {
            return;
        }
        self.nodes += 1;
        let active = parent_active && (self.rt.go_active_self)(go) != 0;
        let name = self.rt.name_of(t);
        let path = if path.is_empty() {
            name
        } else {
            format!("{path}/{name}")
        };

        let list = (self.rt.go_get_components)(
            go,
            self.rt.component_type_object as *mut c_void,
            true,
            false,
            true,
            false,
            std::ptr::null_mut(),
        ) as *const u8;
        let mut comps = Vec::new();
        for i in 0..array_len(list).min(24) {
            let c = array_item(list, i);
            if alive(c) {
                let class = (self.rt.object_get_class)(c);
                comps.push((
                    c,
                    class,
                    self.rt.class_full_name(class),
                    self.rt.ancestry(class),
                ));
            }
        }
        let has = |anc: &Vec<String>, n: &str| anc.iter().any(|a| a == n);

        let mut button_here = button;
        for (c, class, full, anc) in &comps {
            if !(full.starts_with("UnityEngine.") || full.starts_with("TMPro."))
                && self.owners.len() < MAX_OWNER_COMPONENTS
            {
                self.owners.push((*c, *class));
            }
            if !has(anc, "UnityEngine.UI.Button") || self.button_index.contains_key(&(*c as usize))
            {
                continue;
            }
            if self.buttons.len() >= MAX_BUTTONS {
                self.truncated = true;
                continue;
            }
            let mut handlers = Vec::new();
            for event in ["m_OnClick", "_onLongTap", "_onLongTapEnd"] {
                let ev = self.ptr_field(*c, event);
                let label = if event == "m_OnClick" {
                    "click"
                } else {
                    event.trim_start_matches('_')
                };
                handlers.extend(self.event_handlers(ev, label));
            }
            let interactable = self.getter_bool(*c, *class, "get_interactable");
            let enabled = self.getter_bool(*c, *class, "get_enabled");
            let idx = self.buttons.len();
            self.buttons.push(json!({
                "id": idx,
                "canvas": canvas,
                "path": path,
                "class": full,
                "active": active,
                "enabled": enabled,
                "interactable": interactable,
                "label": "",
                "owners": [],
                "handlers": handlers,
            }));
            self.button_index.insert(*c as usize, idx);
            button_here = Some(idx);
        }

        if let Some(b) = button_here {
            for (c, class, _, anc) in &comps {
                if !(has(anc, "UnityEngine.UI.Text") || has(anc, "TMPro.TMP_Text")) {
                    continue;
                }
                let label = self.buttons[b]["label"].as_str().unwrap_or("").to_owned();
                if !label.is_empty() && label.matches(" · ").count() + 1 >= MAX_LABEL_TEXTS {
                    break;
                }
                let a = self.rt.find_method(*class, "get_text", 0);
                if a == 0 {
                    continue;
                }
                let text =
                    read_dialog_string(std::mem::transmute::<usize, ObjFn0>(a)(*c) as *const u8);
                let text = truncate(text.trim(), MAX_LABEL_CHARS);
                if text.is_empty() {
                    continue;
                }
                self.buttons[b]["label"] = json!(if label.is_empty() {
                    text
                } else {
                    format!("{label} · {text}")
                });
            }
        }

        let count = (self.rt.transform_child_count)(t).max(0);
        for i in 0..count {
            let child = (self.rt.transform_get_child)(t, i);
            self.walk(child, canvas, &path, active, button_here, depth + 1);
        }
    }

    unsafe fn resolve_owners(&mut self) {
        let owners = std::mem::take(&mut self.owners);
        for (obj, class) in owners {
            if !alive(obj) {
                continue;
            }
            let owner_class = self.rt.class_full_name(class);
            for f in self.reference_fields(class) {
                let at = (obj as *const u8).add(f.offset);
                if !readable(at as *const c_void, 8) {
                    continue;
                }
                let v = std::ptr::read_unaligned(at as *const *mut c_void) as usize;
                if v == 0 {
                    continue;
                }
                let mut hits: Vec<(usize, String)> = Vec::new();
                if f.kind != IL2CPP_TYPE_SZARRAY {
                    if let Some(&b) = self.button_index.get(&v) {
                        hits.push((b, f.name.clone()));
                    }
                } else if object_readable(v as *mut c_void) {
                    let n = array_len(v as *const u8).min(MAX_ARRAY_ITEMS);
                    if n > 0 && readable((v as *const u8).add(0x20) as *const c_void, n * 8) {
                        for i in 0..n {
                            let item = array_item(v as *const u8, i) as usize;
                            if let Some(&b) = self.button_index.get(&item) {
                                hits.push((b, format!("{}[{i}]", f.name)));
                            }
                        }
                    }
                }
                for (b, field) in hits {
                    if let Some(list) = self.buttons[b]["owners"].as_array_mut() {
                        list.push(json!({
                            "class": owner_class,
                            "field": field,
                            "declared_in": f.declared_in,
                        }));
                    }
                }
            }
        }
    }
}

unsafe fn method_api(api: &Api) -> Result<MethodApi, String> {
    let mut guard = METHOD_API.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = *guard {
        return Ok(m);
    }
    let get = |name: &str| -> Result<*mut c_void, String> {
        let p = il2cpp_lookup(api, name);
        if p.is_null() {
            Err(format!("missing {name}"))
        } else {
            Ok(p)
        }
    };
    let m = MethodApi {
        get_name: std::mem::transmute::<*mut c_void, MethodNameFn>(get("il2cpp_method_get_name")?),
        get_class: std::mem::transmute::<*mut c_void, MethodClassFn>(get(
            "il2cpp_method_get_class",
        )?),
        is_instance: std::mem::transmute::<*mut c_void, MethodIsInstanceFn>(get(
            "il2cpp_method_is_instance",
        )?),
        declaring_type: std::mem::transmute::<*mut c_void, ClassDeclaringFn>(get(
            "il2cpp_class_get_declaring_type",
        )?),
        class_methods: std::mem::transmute::<*mut c_void, ClassMethodsFn>(get(
            "il2cpp_class_get_methods",
        )?),
        return_type: std::mem::transmute::<*mut c_void, MethodReturnTypeFn>(get(
            "il2cpp_method_get_return_type",
        )?),
        field_static_value: std::mem::transmute::<*mut c_void, FieldStaticValueFn>(get(
            "il2cpp_field_static_get_value",
        )?),
        class_type: std::mem::transmute::<*mut c_void, ClassTypeFn>(get("il2cpp_class_get_type")?),
        game_assembly: GetModuleHandleA(b"GameAssembly.dll\0".as_ptr()) as usize,
    };
    *guard = Some(m);
    Ok(m)
}

fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

fn short_class(full: &str) -> &str {
    full.strip_prefix("Gallop.").unwrap_or(full)
}

fn strip_internal(v: &mut Value) {
    if let Some(o) = v.as_object_mut() {
        o.remove("_mi");
        o.remove("_obj");
        if let Some(via) = o.get_mut("via").and_then(Value::as_array_mut) {
            via.iter_mut().for_each(strip_internal);
        }
    }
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

unsafe fn scan_main() -> Result<Value, String> {
    let api = API.ok_or("API not ready")?;
    let started = std::time::Instant::now();
    let (lines, busy) = super::controller::screen_and_loading_main()?;
    if !busy.is_empty() {
        return Err(format!("loading ({}), scan later", busy.join(", ")));
    }
    let mapi = method_api(&api)?;
    mouse_code::ensure_map_started();
    let code_map = mouse_code::map();
    let mut value = with_rt(|rt| {
        let roots = super::controller::canvas_roots_for_click(rt);
        let mut scan = Scan::new(rt, mapi);
        scan.names = CLASS_NAMES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut canvases = Vec::new();
        for (name, obj) in roots {
            if !alive(obj) {
                continue;
            }
            let before = scan.buttons.len();
            let t = (scan.rt.component_transform)(obj);
            scan.walk(t, &name, "", true, None, 0);
            canvases.push(json!({ "name": name, "buttons": scan.buttons.len() - before }));
        }
        scan.resolve_owners();
        let mut trace_skipped = 0;
        if let Some(map) = &code_map {
            let deadline =
                std::time::Instant::now() + std::time::Duration::from_millis(TRACE_DEADLINE_MS);
            trace_skipped = scan.trace_buttons(map, deadline);
        }
        for b in scan.buttons.iter_mut() {
            if let Some(hs) = b["handlers"].as_array_mut() {
                hs.iter_mut().for_each(strip_internal);
            }
        }
        let with_effects = scan
            .buttons
            .iter()
            .filter(|b| b["effects"].as_array().is_some_and(|e| !e.is_empty()))
            .count();
        let with_handler = scan
            .buttons
            .iter()
            .filter(|b| b["handlers"].as_array().is_some_and(|h| !h.is_empty()))
            .count();
        Ok(json!({
            "captured_ms": now_millis(),
            "screen": lines,
            "canvases": canvases,
            "node_count": scan.nodes,
            "truncated": scan.truncated,
            "button_count": scan.buttons.len(),
            "with_handler": with_handler,
            "with_effects": with_effects,
            "trace_skipped": trace_skipped,
            "buttons": scan.buttons,
        }))
    })?;
    let dialogs: Vec<Value> = super::dialogs::dialogs_active()
        .iter()
        .map(|d| json!({ "id": d.id, "source": d.source, "title": d.title }))
        .collect();
    value["dialogs"] = json!(dialogs);
    value["code_map"] = mouse_code::map_status();
    value["elapsed_ms"] = json!(started.elapsed().as_millis() as u64);
    Ok(value)
}

pub(crate) fn mouse_scan() -> Result<Value, String> {
    static LAST: Mutex<Option<(std::time::Instant, Value)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, v)) = last.as_ref() {
        if at.elapsed() < std::time::Duration::from_millis(MIN_INTERVAL_MS) {
            return Ok(v.clone());
        }
    }
    let r = on_main(
        || {
            let r = std::panic::catch_unwind(|| unsafe { scan_main() })
                .unwrap_or_else(|_| Err("panic during the scan".into()));
            match &r {
                Ok(v) => debug_log(&format!(
                    "[mouse] scan {} ms, {} nodes, {} buttons",
                    v["elapsed_ms"].as_u64().unwrap_or(0),
                    v["node_count"].as_u64().unwrap_or(0),
                    v["button_count"].as_u64().unwrap_or(0)
                )),
                Err(e) => debug_log(&format!("[mouse] scan FAILED: {e}")),
            }
            r
        },
        10_000,
    )?;
    if let Ok(v) = &r {
        *last = Some((std::time::Instant::now(), v.clone()));
    }
    r
}

unsafe fn class_names(scan: &mut Scan, map: &mouse_code::MethodMap) -> ClassNames {
    let names = {
        let mut guard = CLASS_NAMES.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let mut v: Vec<(String, usize)> = map
                .classes()
                .map(|c| (scan.class_name(c as *mut c_void), c))
                .collect();
            v.sort();
            *guard = Some(std::sync::Arc::new(v));
        }
        guard.as_ref().unwrap().clone()
    };
    scan.names = Some(names.clone());
    names
}

fn find_class(names: &[(String, usize)], wanted: &str) -> Option<usize> {
    let exact = |w: &str| {
        let i = names.partition_point(|(n, _)| n.as_str() < w);
        names.get(i).filter(|(n, _)| n == w).map(|(_, c)| *c)
    };
    exact(wanted)
        .or_else(|| exact(&format!("Gallop.{wanted}")))
        .or_else(|| {
            names
                .iter()
                .find(|(n, _)| short_class(n) == wanted)
                .map(|(_, c)| *c)
        })
}

fn map_or_building() -> Result<std::sync::Arc<mouse_code::MethodMap>, String> {
    mouse_code::ensure_map_started();
    mouse_code::map().ok_or_else(|| {
        let s = mouse_code::map_status();
        format!(
            "method table not ready ({} {}/{} classes), try again later",
            s["state"].as_str().unwrap_or("?"),
            s["classes_done"],
            s["classes_total"]
        )
    })
}

fn write_output(name: &str, value: &Value) -> Result<String, String> {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = output_path(&format!("mouse/{safe}.json"));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

pub(crate) fn mouse_classes(q: &str, limit: usize) -> Result<Value, String> {
    let map = map_or_building()?;
    let q = q.to_lowercase();
    on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            let mapi = method_api(&api)?;
            with_rt(|rt| {
                let mut scan = Scan::new(rt, mapi);
                let names = class_names(&mut scan, &map);
                let hits: Vec<&String> = names
                    .iter()
                    .map(|(n, _)| n)
                    .filter(|n| n.to_lowercase().contains(&q))
                    .collect();
                Ok(json!({
                    "total": hits.len(),
                    "classes": hits.iter().take(limit).collect::<Vec<_>>(),
                }))
            })
        },
        20_000,
    )?
}

pub(crate) fn mouse_scan_to_file() -> Result<Value, String> {
    let v = mouse_scan()?;
    let path = write_output(&format!("scan-{}", now_millis()), &v)?;
    Ok(json!({
        "path": path,
        "screen": v["screen"],
        "dialogs": v["dialogs"],
        "button_count": v["button_count"],
        "with_handler": v["with_handler"],
        "with_effects": v["with_effects"],
        "code_map": v["code_map"],
    }))
}

#[cfg(test)]
mod tests;
