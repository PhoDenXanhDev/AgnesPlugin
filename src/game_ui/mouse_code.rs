//! Mouse layer 3 (debug): decodes method machine code to follow calls, read-only.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr};
use std::sync::{Arc, Mutex, OnceLock};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};
use serde_json::{json, Value};

use super::dialog_tree::{object_readable, readable};
use crate::runtime::run_on_main as on_main;
use crate::telemetry::*;

const CHUNK_BUDGET_MS: u128 = 6;

const MAX_METHOD_BYTES: usize = 16 * 1024;
const MAX_CACHED_ANALYSES: usize = 50_000;

const MI_NAME: usize = 0x18;
const MI_KLASS: usize = 0x20;
const MI_HANDLE: usize = 0x38;

const USAGE_METHOD_DEF: u32 = 3;
const KIND_DELEGATE_CTOR: u8 = 1;
const KIND_SETTER: u8 = 2;
const KIND_ON_CLICK_GETTER: u8 = 4;
const RAX: usize = 0;
const RCX: usize = 1;
const RDX: usize = 2;
const R8: usize = 8;
const R9: usize = 9;

const VOLATILE: [usize; 7] = [0, 1, 2, 8, 9, 10, 11];

static MAP: OnceLock<Arc<MethodMap>> = OnceLock::new();
static INDEX: OnceLock<Arc<CodeIndex>> = OnceLock::new();
static STATUS: Mutex<Option<BuildStatus>> = Mutex::new(None);
static ANALYSES: Mutex<Option<HashMap<usize, Arc<Analysis>>>> = Mutex::new(None);

type DomainGetFn = unsafe extern "C" fn() -> *mut c_void;
type DomainAssembliesFn = unsafe extern "C" fn(*mut c_void, *mut usize) -> *const *const c_void;
type AssemblyImageFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
type ImageClassCountFn = unsafe extern "C" fn(*const c_void) -> usize;
type ImageClassFn = unsafe extern "C" fn(*const c_void, usize) -> *const c_void;
type ClassMethodsFn = unsafe extern "C" fn(*const c_void, *mut *mut c_void) -> *const c_void;
type ClassParentFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
type ClassNameFn = unsafe extern "C" fn(*const c_void) -> *const c_char;
type MethodNameFn = unsafe extern "C" fn(*const c_void) -> *const c_char;

pub(super) struct MethodMap {
    starts: Vec<usize>,

    by_code: HashMap<usize, Vec<usize>>,
    methods: HashSet<usize>,
    classes: HashSet<usize>,
    string_class: usize,

    by_handle: HashMap<usize, usize>,
    handle_base: usize,
    handle_stride: usize,

    special: HashMap<usize, u8>,
}

impl MethodMap {
    pub(super) fn method_at(&self, code: usize) -> Option<usize> {
        self.by_code.get(&code).and_then(|v| v.first().copied())
    }

    pub(super) fn classes(&self) -> impl Iterator<Item = usize> + '_ {
        self.classes.iter().copied()
    }

    pub(super) fn shared(&self, code: usize) -> usize {
        self.by_code.get(&code).map(Vec::len).unwrap_or(0)
    }

    pub(super) fn is_setter(&self, code: usize) -> bool {
        self.is(code, KIND_SETTER)
    }

    fn is(&self, code: usize, kind: u8) -> bool {
        self.special.get(&code).is_some_and(|k| k & kind != 0)
    }

    fn end_of(&self, code: usize) -> usize {
        let i = self.starts.partition_point(|&s| s <= code);
        self.starts
            .get(i)
            .copied()
            .unwrap_or(code + MAX_METHOD_BYTES)
            .min(code + MAX_METHOD_BYTES)
    }

    fn decode_method_def(&self, encoded: usize) -> Option<usize> {
        if self.handle_stride == 0 || encoded >> 32 != 0 {
            return None;
        }
        let v = encoded as u32;
        if v & 1 == 0 || (v >> 29) != USAGE_METHOD_DEF {
            return None;
        }
        let index = ((v & 0x1FFF_FFFE) >> 1) as usize;
        self.by_handle
            .get(&(self.handle_base + index * self.handle_stride))
            .copied()
    }
}

#[derive(Default)]
struct BuildStatus {
    state: &'static str,
    images: usize,
    classes_done: usize,
    classes_total: usize,
    methods: usize,
    error: Option<String>,
    started_ms: u64,
    elapsed_ms: u64,
    handle_stride: usize,
    index_state: &'static str,
    index_methods: usize,
    index_total: usize,
    index_bindings: usize,
    index_stores: usize,
    cold_decoded: u64,
    cold_unresolved: u64,
    index_elapsed_ms: u64,
}

#[derive(Clone, Copy)]
struct EnumApi {
    image_class_count: ImageClassCountFn,
    image_class: ImageClassFn,
    class_methods: ClassMethodsFn,
    class_parent: ClassParentFn,
    class_name: ClassNameFn,
    method_name: MethodNameFn,
}

struct MethodRec {
    code: usize,
    mi: usize,
    handle: usize,
    kind: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Origin {
    Unknown,

    This,

    Param(u8),

    Field(usize),

    Field2(usize, usize),

    Field3(usize, usize, usize),

    Ret(usize),

    RetField(usize, usize),
    Imm(i64),

    Method(usize),

    Class(usize),

    Str(usize),

    Alloc(u32),

    Delegate(usize),
}

pub(super) struct CallSite {
    pub(super) callee: usize,

    pub(super) args: [Origin; 4],
}

pub(super) struct Store {
    pub(super) base: Origin,
    pub(super) off: usize,
    pub(super) value: Origin,
}

#[derive(Default)]
pub(super) struct Analysis {
    pub(super) calls: Vec<CallSite>,

    pub(super) other_calls: Vec<[Origin; 4]>,
    pub(super) stores: Vec<Store>,

    pub(super) refs: Vec<Origin>,

    pub(super) indirect: u32,

    pub(super) unknown_direct: u32,

    pub(super) cold_decoded: u32,
    pub(super) cold_slots: u32,
    pub(super) bytes: usize,
}

enum SlotState {
    Warm,
    Decoded,
    Cold,
}

pub(super) struct Binding {
    pub(super) owner: usize,
    pub(super) button: Origin,
    pub(super) handler: usize,
    pub(super) setter: usize,

    pub(super) caller: Option<usize>,
}

pub(super) struct CallbackStore {
    pub(super) owner: usize,
    pub(super) base: Origin,
    pub(super) off: usize,
    pub(super) handler: usize,
}

#[derive(Default)]
pub(super) struct CodeIndex {
    pub(super) bindings: Vec<Binding>,
    pub(super) stores: Vec<CallbackStore>,

    pub(super) bindings_by_class: HashMap<usize, Vec<usize>>,

    pub(super) stores_by_off: HashMap<usize, Vec<usize>>,

    pub(super) passed: HashMap<usize, Vec<(u8, usize, usize)>>,
}

impl CodeIndex {
    pub(super) fn bindings_of(&self, class: usize) -> impl Iterator<Item = &Binding> + '_ {
        self.bindings_by_class
            .get(&class)
            .into_iter()
            .flatten()
            .map(|&i| &self.bindings[i])
    }

    pub(super) fn stores_at(&self, off: usize) -> impl Iterator<Item = &CallbackStore> + '_ {
        self.stores_by_off
            .get(&off)
            .into_iter()
            .flatten()
            .map(|&i| &self.stores[i])
    }

    pub(super) fn passed_to(
        &self,
        callee: usize,
        i: u8,
    ) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.passed
            .get(&callee)
            .into_iter()
            .flatten()
            .filter(move |(pi, _, _)| *pi == i)
            .map(|(_, h, c)| (*h, *c))
    }
}

pub(super) fn map() -> Option<Arc<MethodMap>> {
    MAP.get().cloned()
}

pub(super) fn index() -> Option<Arc<CodeIndex>> {
    INDEX.get().cloned()
}

pub(super) fn map_status() -> Value {
    let guard = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        None => json!({ "state": "idle" }),
        Some(s) => json!({
            "state": s.state,
            "images": s.images,
            "classes_done": s.classes_done,
            "classes_total": s.classes_total,
            "methods": s.methods,
            "error": s.error,
            "elapsed_ms": if s.state == "building" { now_millis().saturating_sub(s.started_ms) } else { s.elapsed_ms },
            "cold_slot_decoding": s.handle_stride != 0,
            "handle_stride": s.handle_stride,
            "index": {
                "state": s.index_state,
                "methods": s.index_methods,
                "total": s.index_total,
                "bindings": s.index_bindings,
                "callback_stores": s.index_stores,
                "cold_decoded": s.cold_decoded,
                "cold_unresolved": s.cold_unresolved,
                "elapsed_ms": s.index_elapsed_ms,
            },
        }),
    }
}

fn set_status(f: impl FnOnce(&mut BuildStatus)) {
    let mut guard = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(BuildStatus::default));
}

pub(super) fn ensure_map_started() {
    if MAP.get().is_some() {
        return;
    }
    {
        let mut guard = STATUS.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|s| s.state == "building") {
            return;
        }
        *guard = Some(BuildStatus {
            state: "building",
            index_state: "waiting",
            started_ms: now_millis(),
            ..Default::default()
        });
    }
    let spawned = std::thread::Builder::new()
        .name("agnes-mouse-map".into())
        .spawn(|| {
            let r = std::panic::catch_unwind(build_map)
                .unwrap_or_else(|_| Err("panic while building the method table".into()));
            let map = match r {
                Ok(map) => {
                    let methods = map.methods.len();
                    let stride = map.handle_stride;
                    let map = Arc::new(map);
                    let _ = MAP.set(map.clone());
                    set_status(|s| {
                        s.state = "ready";
                        s.methods = methods;
                        s.handle_stride = stride;
                        s.elapsed_ms = now_millis().saturating_sub(s.started_ms);
                    });
                    debug_log(&format!(
                        "[mouse] method map ready: {methods} methods, handle stride {stride}"
                    ));
                    map
                }
                Err(e) => {
                    debug_log(&format!("[mouse] method map FAILED: {e}"));
                    set_status(|s| {
                        s.state = "error";
                        s.error = Some(e);
                    });
                    return;
                }
            };

            set_status(|s| s.index_state = "building");
            let started = now_millis();
            match std::panic::catch_unwind(|| build_index(&map)) {
                Ok(index) => {
                    let (b, st) = (index.bindings.len(), index.stores.len());
                    let _ = INDEX.set(Arc::new(index));
                    set_status(|s| {
                        s.index_state = "ready";
                        s.index_bindings = b;
                        s.index_stores = st;
                        s.index_elapsed_ms = now_millis().saturating_sub(started);
                    });
                    debug_log(&format!(
                        "[mouse] code index ready: {b} bindings, {st} stores"
                    ));
                }
                Err(_) => set_status(|s| s.index_state = "error"),
            }
        });
    if let Err(e) = spawned {
        set_status(|s| {
            s.state = "error";
            s.error = Some(e.to_string());
        });
    }
}

unsafe fn sym<T: Copy>(api: &Api, name: &str) -> Result<T, String> {
    let p = il2cpp_lookup(api, name);
    if p.is_null() {
        return Err(format!("missing {name}"));
    }
    Ok(std::mem::transmute_copy(&p))
}

unsafe fn c_str_eq(p: *const c_char, s: &str) -> bool {
    !p.is_null() && CStr::from_ptr(p).to_bytes() == s.as_bytes()
}

unsafe fn c_str_starts(p: *const c_char, s: &str) -> bool {
    !p.is_null() && CStr::from_ptr(p).to_bytes().starts_with(s.as_bytes())
}

/// Builds the code address to MethodInfo map for every loaded method.
fn build_map() -> Result<MethodMap, String> {
    let api = unsafe { API }.ok_or("API not ready")?;
    let (enum_api, images, string_class) = on_main(
        move || unsafe {
            let domain_get: DomainGetFn = sym(&api, "il2cpp_domain_get")?;
            let assemblies: DomainAssembliesFn = sym(&api, "il2cpp_domain_get_assemblies")?;
            let assembly_image: AssemblyImageFn = sym(&api, "il2cpp_assembly_get_image")?;
            let e = EnumApi {
                image_class_count: sym(&api, "il2cpp_image_get_class_count")?,
                image_class: sym(&api, "il2cpp_image_get_class")?,
                class_methods: sym(&api, "il2cpp_class_get_methods")?,
                class_parent: sym(&api, "il2cpp_class_get_parent")?,
                class_name: sym(&api, "il2cpp_class_get_name")?,
                method_name: sym(&api, "il2cpp_method_get_name")?,
            };
            let domain = domain_get();
            if domain.is_null() {
                return Err("no domain".to_string());
            }
            let mut n = 0usize;
            let list = assemblies(domain, &mut n);
            if list.is_null() {
                return Err("could not read the assembly list".to_string());
            }
            let mut images = Vec::new();
            for i in 0..n {
                let asm = *list.add(i);
                if asm.is_null() {
                    continue;
                }
                let image = assembly_image(asm);
                if !image.is_null() {
                    images.push((image as usize, (e.image_class_count)(image)));
                }
            }
            let string_class = ["mscorlib", "mscorlib.dll"]
                .iter()
                .find_map(|img| resolve_class(&api, img, "System", "String"))
                .map(|c| c as usize)
                .unwrap_or(0);
            Ok((e, images, string_class))
        },
        10_000,
    )??;
    let total: usize = images.iter().map(|(_, n)| n).sum();
    set_status(|s| {
        s.images = images.len();
        s.classes_total = total;
    });

    let mut recs: Vec<MethodRec> = Vec::new();
    let mut classes: HashSet<usize> = HashSet::new();
    let (mut img_i, mut cls_i) = (0usize, 0usize);
    let mut done = 0usize;
    while img_i < images.len() {
        let images_c = images.clone();
        let (chunk, classes_chunk, next) = on_main(
            move || unsafe {
                let started = std::time::Instant::now();
                let mut out = Vec::new();
                let mut seen = Vec::new();
                let (mut ii, mut ci) = (img_i, cls_i);
                while ii < images_c.len() && started.elapsed().as_millis() < CHUNK_BUDGET_MS {
                    let (image, count) = images_c[ii];
                    if ci >= count {
                        ii += 1;
                        ci = 0;
                        continue;
                    }
                    let klass = (enum_api.image_class)(image as *const c_void, ci);
                    ci += 1;
                    if klass.is_null() {
                        continue;
                    }
                    seen.push(klass as usize);

                    let mut is_delegate = false;
                    let mut k = (enum_api.class_parent)(klass);
                    for _ in 0..4 {
                        if k.is_null() {
                            break;
                        }
                        if c_str_eq((enum_api.class_name)(k), "MulticastDelegate") {
                            is_delegate = true;
                            break;
                        }
                        k = (enum_api.class_parent)(k);
                    }
                    let mut iter: *mut c_void = std::ptr::null_mut();
                    loop {
                        let m = (enum_api.class_methods)(klass, &mut iter);
                        if m.is_null() {
                            break;
                        }
                        let code = std::ptr::read_unaligned(m as *const usize);
                        let name = (enum_api.method_name)(m);

                        let layout_ok =
                            std::ptr::read_unaligned((m as *const u8).add(MI_NAME) as *const usize)
                                == name as usize
                                && std::ptr::read_unaligned(
                                    (m as *const u8).add(MI_KLASS) as *const usize
                                ) == klass as usize;
                        let handle = if layout_ok {
                            std::ptr::read_unaligned((m as *const u8).add(MI_HANDLE) as *const usize)
                        } else {
                            0
                        };
                        let mut kind = 0u8;
                        if is_delegate && c_str_eq(name, ".ctor") {
                            kind |= KIND_DELEGATE_CTOR;
                        }
                        if c_str_starts(name, "SetOnClick")
                            || c_str_eq(name, "AddListener")
                            || c_str_starts(name, "SetOnLongTap")
                        {
                            kind |= KIND_SETTER;
                        }
                        if c_str_eq(name, "get_onClick") {
                            kind |= KIND_ON_CLICK_GETTER;
                        }
                        out.push(MethodRec {
                            code,
                            mi: m as usize,
                            handle,
                            kind,
                        });
                    }
                }
                (out, seen, (ii, ci))
            },
            10_000,
        )?;
        done += classes_chunk.len();
        recs.extend(chunk);
        classes.extend(classes_chunk);
        (img_i, cls_i) = next;
        let methods = recs.len();
        set_status(|s| {
            s.classes_done = done;
            s.methods = methods;
        });
    }

    let mut handles: Vec<usize> = recs.iter().map(|r| r.handle).filter(|h| *h != 0).collect();
    handles.sort_unstable();
    handles.dedup();
    let (mut handle_base, mut handle_stride) = (0usize, 0usize);
    if handles.len() > 1000 {
        let base = handles[0];
        let g = handles[1..].iter().fold(0usize, |g, h| gcd(g, h - base));
        let span_ok = (handles[handles.len() - 1] - base) / g.max(1) + 1 >= handles.len();
        if (16..=128).contains(&g) && span_ok {
            handle_base = base;
            handle_stride = g;
        }
    }

    let mut by_code: HashMap<usize, Vec<usize>> = HashMap::with_capacity(recs.len());
    let mut methods = HashSet::with_capacity(recs.len());
    let mut by_handle = HashMap::with_capacity(recs.len());
    let mut special: HashMap<usize, u8> = HashMap::new();
    for r in recs {
        methods.insert(r.mi);
        if r.handle != 0 && handle_stride != 0 {
            by_handle.entry(r.handle).or_insert(r.mi);
        }
        if r.code == 0 {
            continue;
        }
        by_code.entry(r.code).or_default().push(r.mi);
        if r.kind != 0 {
            *special.entry(r.code).or_default() |= r.kind;
        }
    }
    let mut starts: Vec<usize> = by_code.keys().copied().collect();
    starts.sort_unstable();
    Ok(MethodMap {
        starts,
        by_code,
        methods,
        classes,
        string_class,
        by_handle,
        handle_base,
        handle_stride,
        special,
    })
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

fn gpr_index(reg: Register) -> Option<usize> {
    if reg == Register::None {
        return None;
    }
    let full = reg.full_register();
    if !full.is_gpr64() {
        return None;
    }
    let i = full as usize - Register::RAX as usize;
    (i < 16).then_some(i)
}

unsafe fn classify_slot(map: &MethodMap, addr: usize) -> (Origin, SlotState) {
    if !readable(addr as *const c_void, 8) {
        return (Origin::Unknown, SlotState::Warm);
    }
    let v = std::ptr::read_unaligned(addr as *const usize);
    if v == 0 {
        return (Origin::Unknown, SlotState::Warm);
    }
    if map.methods.contains(&v) {
        return (Origin::Method(v), SlotState::Warm);
    }
    if map.classes.contains(&v) {
        return (Origin::Class(v), SlotState::Warm);
    }

    if v & 1 == 1 && v < (1usize << 32) {
        return match map.decode_method_def(v) {
            Some(mi) => (Origin::Method(mi), SlotState::Decoded),
            None => (Origin::Unknown, SlotState::Cold),
        };
    }
    if map.string_class != 0 && object_readable(v as *mut c_void) {
        let klass = std::ptr::read_unaligned(v as *const usize);
        if klass == map.string_class {
            return (Origin::Str(v), SlotState::Warm);
        }
    }
    (Origin::Unknown, SlotState::Warm)
}

pub(super) fn read_slot(map: &MethodMap, addr: usize) -> (Origin, &'static str) {
    let (o, state) = unsafe { classify_slot(map, addr) };
    (
        o,
        match state {
            SlotState::Warm => "warm",
            SlotState::Decoded => "decoded",
            SlotState::Cold => "cold",
        },
    )
}

pub(super) fn analyze(map: &MethodMap, code: usize) -> Arc<Analysis> {
    {
        let guard = ANALYSES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = guard.as_ref().and_then(|m| m.get(&code)) {
            return a.clone();
        }
    }
    let a = Arc::new(unsafe { analyze_uncached(map, code) });
    let mut guard = ANALYSES.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    if cache.len() >= MAX_CACHED_ANALYSES {
        cache.clear();
    }
    cache.insert(code, a.clone());
    a
}

fn is_imm(kind: OpKind) -> bool {
    matches!(
        kind,
        OpKind::Immediate8
            | OpKind::Immediate16
            | OpKind::Immediate32
            | OpKind::Immediate64
            | OpKind::Immediate8to32
            | OpKind::Immediate8to64
            | OpKind::Immediate32to64
    )
}

/// Decodes one method's machine code: direct calls, `call [rip+x]` pointers and metadata
/// references.
unsafe fn analyze_uncached(map: &MethodMap, code: usize) -> Analysis {
    let mut out = Analysis::default();
    let end = map.end_of(code);
    let len = end.saturating_sub(code);
    if len == 0 || !readable(code as *const c_void, len) {
        return out;
    }
    out.bytes = len;
    let bytes = std::slice::from_raw_parts(code as *const u8, len);
    let mut decoder = Decoder::with_ip(64, bytes, code as u64, DecoderOptions::NONE);
    let mut factory = InstructionInfoFactory::new();
    let mut ins = Instruction::default();
    let mut regs = [Origin::Unknown; 16];
    regs[RCX] = Origin::This;
    regs[RDX] = Origin::Param(1);
    regs[R8] = Origin::Param(2);
    regs[R9] = Origin::Param(3);
    let mut seen_refs: HashSet<Origin> = HashSet::new();
    let mut next_alloc = 0u32;

    while decoder.can_decode() {
        decoder.decode_out(&mut ins);
        if ins.is_invalid() {
            continue;
        }

        let mut slot = Origin::Unknown;
        if ins.is_ip_rel_memory_operand() && ins.mnemonic() != Mnemonic::Lea {
            let (o, state) = classify_slot(map, ins.ip_rel_memory_address() as usize);
            match state {
                SlotState::Decoded => out.cold_decoded += 1,
                SlotState::Cold => out.cold_slots += 1,
                SlotState::Warm => {}
            }
            slot = o;
            if matches!(o, Origin::Method(_) | Origin::Class(_) | Origin::Str(_))
                && seen_refs.insert(o)
            {
                out.refs.push(o);
            }
        }

        match ins.flow_control() {
            FlowControl::Call | FlowControl::IndirectCall => {
                let direct = ins.flow_control() == FlowControl::Call;
                let target = if direct {
                    ins.near_branch_target() as usize
                } else if ins.is_ip_rel_memory_operand() {
                    let a = ins.ip_rel_memory_address() as usize;
                    if readable(a as *const c_void, 8) {
                        std::ptr::read_unaligned(a as *const usize)
                    } else {
                        0
                    }
                } else {
                    0
                };
                let args = [regs[RCX], regs[RDX], regs[R8], regs[R9]];
                let known = target != 0 && map.by_code.contains_key(&target);
                if known {
                    out.calls.push(CallSite {
                        callee: target,
                        args,
                    });
                } else if direct {
                    out.unknown_direct += 1;

                    if args.iter().any(|a| *a != Origin::Unknown) {
                        out.other_calls.push(args);
                    }
                } else {
                    out.indirect += 1;
                }
                for r in VOLATILE {
                    regs[r] = Origin::Unknown;
                }
                if known {
                    regs[RAX] = Origin::Ret(target);

                    if map.is(target, KIND_DELEGATE_CTOR) {
                        if let (o @ Origin::Alloc(_), Origin::Method(m)) = (args[0], args[2]) {
                            for r in regs.iter_mut() {
                                if *r == o {
                                    *r = Origin::Delegate(m);
                                }
                            }
                        }
                    }

                    if map.is(target, KIND_ON_CLICK_GETTER) {
                        regs[RAX] = args[0];
                    }
                } else if direct {
                    if let (o @ Origin::Alloc(_), Origin::Method(m)) = (args[0], args[2]) {
                        for r in regs.iter_mut() {
                            if *r == o {
                                *r = Origin::Delegate(m);
                            }
                        }
                    }

                    regs[RAX] = Origin::Alloc(next_alloc);
                    next_alloc += 1;
                }
                continue;
            }
            FlowControl::UnconditionalBranch => {
                if ins.op_count() == 1 && matches!(ins.op_kind(0), OpKind::NearBranch64) {
                    let target = ins.near_branch_target() as usize;
                    if target != code && map.by_code.contains_key(&target) {
                        out.calls.push(CallSite {
                            callee: target,
                            args: [regs[RCX], regs[RDX], regs[R8], regs[R9]],
                        });
                    }
                }
                continue;
            }
            _ => {}
        }

        if ins.mnemonic() == Mnemonic::Mov
            && ins.op_count() == 2
            && ins.op_kind(0) == OpKind::Memory
            && ins.op_kind(1) == OpKind::Register
            && !ins.is_ip_rel_memory_operand()
            && ins.memory_index() == Register::None
        {
            if let (Some(b), Some(s)) =
                (gpr_index(ins.memory_base()), gpr_index(ins.op_register(1)))
            {
                let (base, value, off) = (regs[b], regs[s], ins.memory_displacement64() as usize);
                match (base, value) {
                    (o @ Origin::Alloc(_), Origin::Method(m)) => {
                        for r in regs.iter_mut() {
                            if *r == o {
                                *r = Origin::Delegate(m);
                            }
                        }
                    }
                    (
                        Origin::This | Origin::Field(_) | Origin::Ret(_) | Origin::Param(_),
                        Origin::Delegate(_) | Origin::Param(_),
                    ) => out.stores.push(Store { base, off, value }),

                    (Origin::This, Origin::Alloc(_)) => out.stores.push(Store { base, off, value }),
                    _ => {}
                }
            }
            continue;
        }

        let dst = (ins.op_count() >= 1 && ins.op_kind(0) == OpKind::Register)
            .then(|| gpr_index(ins.op_register(0)))
            .flatten();
        let handled = match (ins.mnemonic(), dst) {
            (Mnemonic::Mov, Some(d)) if ins.op_count() == 2 => {
                regs[d] = match ins.op_kind(1) {
                    OpKind::Register => gpr_index(ins.op_register(1))
                        .map(|s| regs[s])
                        .unwrap_or(Origin::Unknown),
                    OpKind::Memory => {
                        if ins.is_ip_rel_memory_operand() {
                            slot
                        } else {
                            let off = ins.memory_displacement64() as usize;
                            match (gpr_index(ins.memory_base()), ins.memory_index()) {
                                (Some(b), Register::None) => match regs[b] {
                                    Origin::This => Origin::Field(off),
                                    Origin::Field(a) => Origin::Field2(a, off),
                                    Origin::Field2(a, b) => Origin::Field3(a, b, off),
                                    Origin::Ret(c) => Origin::RetField(c, off),
                                    _ => Origin::Unknown,
                                },
                                _ => Origin::Unknown,
                            }
                        }
                    }
                    k if is_imm(k) => Origin::Imm(ins.immediate(1) as i64),
                    _ => Origin::Unknown,
                };
                true
            }
            (Mnemonic::Xor, Some(d))
                if ins.op_count() == 2
                    && ins.op_kind(1) == OpKind::Register
                    && gpr_index(ins.op_register(1)) == Some(d) =>
            {
                regs[d] = Origin::Imm(0);
                true
            }
            _ => false,
        };
        if handled {
            continue;
        }
        for used in factory.info(&ins).used_registers() {
            if matches!(
                used.access(),
                OpAccess::Write
                    | OpAccess::CondWrite
                    | OpAccess::ReadWrite
                    | OpAccess::ReadCondWrite
            ) {
                if let Some(i) = gpr_index(used.register()) {
                    regs[i] = Origin::Unknown;
                }
            }
        }
    }
    out
}

/// Indexes which methods store parameters into fields, bind parameters to buttons, and which calls
/// connect them.
fn build_index(map: &MethodMap) -> CodeIndex {
    let total = map.starts.len();
    set_status(|s| s.index_total = total);
    let mut index = CodeIndex::default();

    let mut param_stores: HashMap<usize, Vec<(u8, usize)>> = HashMap::new();

    let mut param_bindings: HashMap<usize, Vec<(u8, Origin, usize)>> = HashMap::new();

    let mut passed: Vec<(usize, u8, usize, usize)> = Vec::new();
    let (mut decoded, mut cold) = (0u64, 0u64);
    for (n, &code) in map.starts.iter().enumerate() {
        let Some(owner) = map.method_at(code) else {
            continue;
        };
        let a = unsafe { analyze_uncached(map, code) };
        decoded += a.cold_decoded as u64;
        cold += a.cold_slots as u64;
        for call in &a.calls {
            if map.is(call.callee, KIND_SETTER) {
                for arg in &call.args[1..] {
                    match *arg {
                        Origin::Delegate(h) => index.bindings.push(Binding {
                            owner,
                            button: call.args[0],
                            handler: h,
                            setter: call.callee,
                            caller: None,
                        }),
                        Origin::Param(i) => param_bindings.entry(code).or_default().push((
                            i,
                            call.args[0],
                            call.callee,
                        )),
                        _ => {}
                    }
                }
            }
            for (i, arg) in call.args.iter().enumerate().skip(1) {
                if let Origin::Delegate(h) = *arg {
                    passed.push((call.callee, i as u8, h, owner));
                }
            }
        }
        for st in &a.stores {
            match (st.base, st.value) {
                (Origin::This, Origin::Param(i)) => {
                    param_stores.entry(code).or_default().push((i, st.off));
                }
                (base, Origin::Delegate(h)) => index.stores.push(CallbackStore {
                    owner,
                    base,
                    off: st.off,
                    handler: h,
                }),
                _ => {}
            }
        }
        if n % 5000 == 0 {
            set_status(|s| {
                s.index_methods = n;
                s.cold_decoded = decoded;
                s.cold_unresolved = cold;
            });
        }
    }

    for (callee, i, h, caller) in passed {
        index.passed.entry(callee).or_default().push((i, h, caller));
        let Some(owner) = map.method_at(callee) else {
            continue;
        };
        for (pi, off) in param_stores.get(&callee).into_iter().flatten() {
            if *pi == i {
                index.stores.push(CallbackStore {
                    owner,
                    base: Origin::This,
                    off: *off,
                    handler: h,
                });
            }
        }
        for (pi, button, setter) in param_bindings.get(&callee).into_iter().flatten() {
            if *pi == i {
                index.bindings.push(Binding {
                    owner,
                    button: *button,
                    handler: h,
                    setter: *setter,
                    caller: Some(caller),
                });
            }
        }
    }

    for (i, b) in index.bindings.iter().enumerate() {
        let owner = unsafe { method_class(b.owner) };
        let caller = b.caller.map(|c| unsafe { method_class(c) }).unwrap_or(0);
        for class in [owner, caller] {
            if class != 0 {
                let v = index.bindings_by_class.entry(class).or_default();
                if v.last() != Some(&i) {
                    v.push(i);
                }
            }
        }
    }
    for (i, st) in index.stores.iter().enumerate() {
        index.stores_by_off.entry(st.off).or_default().push(i);
    }
    set_status(|s| {
        s.index_methods = total;
        s.cold_decoded = decoded;
        s.cold_unresolved = cold;
    });
    index
}

pub(super) unsafe fn method_class(mi: usize) -> usize {
    if !readable(mi as *const c_void, MI_KLASS + 8) {
        return 0;
    }
    std::ptr::read_unaligned((mi as *const u8).add(MI_KLASS) as *const usize)
}

pub(super) fn classify_effect(short_class: &str, method: &str) -> Option<&'static str> {
    let tween = short_class.starts_with("DG.")
        || short_class.contains("Tween")
        || short_class.contains("Timeline");
    if method.starts_with("ChangeView")
        || method.starts_with("ChangeScene")
        || method.starts_with("ChangeHubView")
        || (method.starts_with("Goto") && method.len() > 4 && !tween)
    {
        return Some("view");
    }
    let dialogish = short_class.starts_with("Dialog");
    if (short_class == "DialogManager" && method.starts_with("PushDialog"))
        || (dialogish
            && short_class != "DialogManager"
            && (method.starts_with("Open") || method.starts_with("Push")))
    {
        return Some("dialog_open");
    }
    if (short_class == "DialogManager"
        && (method.starts_with("PopDialog")
            || method.starts_with("Close")
            || method.starts_with("Remove")))
        || (dialogish && method.starts_with("Close"))
    {
        return Some("dialog_close");
    }
    if (short_class.ends_with("Request") && method.starts_with("Send"))
        || method.contains("SendRequest")
        || short_class.contains("HttpHelper")
    {
        return Some("request");
    }
    if short_class.contains("Sequence") && (method.contains("Next") || method.contains("Step")) {
        return Some("sequence");
    }
    None
}

#[cfg(test)]
mod tests;
