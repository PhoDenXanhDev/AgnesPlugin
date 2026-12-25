pub(super) mod glb;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::telemetry::{debug_log, il2cpp_lookup, output_path, resolve_class, Api};
use glb::{Mat4, Node, Skin};

const UNITY_IMAGES: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];
const GAME_IMAGES: [&str; 2] = ["umamusume", "umamusume.dll"];
pub(super) const FOLDER: &str = "models";
const DRESS_CHANGE: i32 = 5227;
const PAGE_CHARACTER: i32 = 1;
const MAX_ITEMS: usize = 4096;
const MAX_NUMBERS: usize = 1 << 20;
const MAX_DEPTH: usize = 256;
const CONTROLLER_MINI: i32 = 13;
const VERTEX_ATTRIBUTES: [&str; 8] = ["position", "normal", "tangent", "color", "uv0", "uv1", "uv2", "uv3"];

static BUSY: AtomicBool = AtomicBool::new(false);
static RESULT: Mutex<Option<Result<String, String>>> = Mutex::new(None);

pub(super) type Obj = *mut c_void;
type ObjFn = unsafe extern "C" fn(Obj, *const c_void) -> Obj;
type I32Fn = unsafe extern "C" fn(Obj, *const c_void) -> i32;
type BoolFn = unsafe extern "C" fn(Obj, *const c_void) -> bool;
type HasFn = unsafe extern "C" fn(Obj, i32, *const c_void) -> bool;
type OutFn = unsafe extern "C" fn(Obj, Obj, *const c_void);
type ByIdFn = unsafe extern "C" fn(Obj, i32) -> Obj;
type IcallFn = unsafe extern "C" fn(Obj) -> Obj;
type ClassFn = unsafe extern "C" fn(Obj) -> Obj;
type NameFn = unsafe extern "C" fn(Obj) -> *const c_char;
type FieldFn = unsafe extern "C" fn(Obj, *const c_char) -> Obj;
type OffsetFn = unsafe extern "C" fn(Obj) -> usize;
type ResolveFn = unsafe extern "C" fn(*const c_char) -> Obj;
type GcNewFn = unsafe extern "C" fn(Obj, bool) -> u32;
type GcFreeFn = unsafe extern "C" fn(u32);

pub(super) struct Fns {
    updater_class: Obj,
    singleton: ClassFn,
    get_class: ClassFn,
    class_name: NameFn,
    parent_class: ClassFn,
    field: FieldFn,
    offset: OffsetFn,
    pub(super) gc_new: GcNewFn,
    pub(super) gc_free: GcFreeFn,
    pub(super) alive: BoolFn,
    pub(super) name: ObjFn,
    pub(super) transform: ObjFn,
    parent: ObjFn,
    local_position: OutFn,
    local_rotation: OutFn,
    local_scale: OutFn,
    pub(super) local_to_world: OutFn,
    pub(super) world_to_local: OutFn,
    pub(super) bones: ObjFn,
    pub(super) mesh: ObjFn,
    pub(super) bindposes: ObjFn,
    pub(super) vertex_count: I32Fn,
    pub(super) sub_meshes: I32Fn,
    readable: BoolFn,
    has_attribute: HasFn,
    materials: ObjFn,
    pub(super) shader: ObjFn,
    width: I32Fn,
    height: I32Fn,
    texture_names: Option<(IcallFn, IcallFn, ByIdFn)>,
}

pub(super) unsafe fn resolve(api: &Api) -> Result<Fns, String> {
    let class = |name: &str| {
        UNITY_IMAGES
            .iter()
            .find_map(|img| resolve_class(api, img, "UnityEngine", name))
            .ok_or_else(|| format!("UnityEngine.{name} not found"))
    };
    let sym = |name: &str| {
        let p = il2cpp_lookup(api, name);
        if p.is_null() { Err(format!("{name} not found")) } else { Ok(p as usize) }
    };
    let method = |class: Obj, name: &str, args: i32| {
        let name_c = CString::new(name).map_err(|e| e.to_string())?;
        let p = (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args) as usize;
        if p == 0 { Err(format!("{name} not found")) } else { Ok(p) }
    };
    let updater_class = GAME_IMAGES
        .iter()
        .find_map(|img| resolve_class(api, img, "Gallop", "ModelControllerUpdater"))
        .ok_or("Gallop.ModelControllerUpdater not found")?;
    let (object, component, transform) = (class("Object")?, class("Component")?, class("Transform")?);
    let (renderer, skinned, mesh) = (class("Renderer")?, class("SkinnedMeshRenderer")?, class("Mesh")?);
    let (material, texture) = (class("Material")?, class("Texture")?);

    let resolve_icall: ResolveFn = std::mem::transmute(sym("il2cpp_resolve_icall")?);
    let icall = |name: &CStr| Some(resolve_icall(name.as_ptr()) as usize).filter(|p| *p != 0);
    let texture_names = match (
        icall(c"UnityEngine.Material::GetTexturePropertyNames"),
        icall(c"UnityEngine.Material::GetTexturePropertyNameIDs"),
        icall(c"UnityEngine.Material::GetTextureImpl"),
    ) {
        (Some(a), Some(b), Some(c)) => Some((
            std::mem::transmute::<usize, IcallFn>(a),
            std::mem::transmute::<usize, IcallFn>(b),
            std::mem::transmute::<usize, ByIdFn>(c),
        )),
        _ => {
            debug_log("[skeleton] Unity does not list texture names: the export has no textures");
            None
        }
    };
    macro_rules! f {
        ($e:expr) => {
            std::mem::transmute::<usize, _>($e?)
        };
    }
    Ok(Fns {
        updater_class,
        singleton: f!(sym("il2cpp_get_singleton_like_instance")),
        get_class: f!(sym("il2cpp_object_get_class")),
        class_name: f!(sym("il2cpp_class_get_name")),
        parent_class: f!(sym("il2cpp_class_get_parent")),
        field: f!(sym("il2cpp_class_get_field_from_name")),
        offset: f!(sym("il2cpp_field_get_offset")),
        gc_new: f!(sym("il2cpp_gchandle_new")),
        gc_free: f!(sym("il2cpp_gchandle_free")),
        alive: f!(method(object, "op_Implicit", 1)),
        name: f!(method(object, "get_name", 0)),
        transform: f!(method(component, "get_transform", 0)),
        parent: f!(method(transform, "get_parent", 0)),
        local_position: f!(method(transform, "get_localPosition_Injected", 1)),
        local_rotation: f!(method(transform, "get_localRotation_Injected", 1)),
        local_scale: f!(method(transform, "get_localScale_Injected", 1)),
        local_to_world: f!(method(transform, "get_localToWorldMatrix_Injected", 1)),
        world_to_local: f!(method(transform, "get_worldToLocalMatrix_Injected", 1)),
        bones: f!(method(skinned, "get_bones", 0)),
        mesh: f!(method(skinned, "get_sharedMesh", 0)),
        bindposes: f!(method(mesh, "get_bindposes", 0)),
        vertex_count: f!(method(mesh, "get_vertexCount", 0)),
        sub_meshes: f!(method(mesh, "get_subMeshCount", 0)),
        readable: f!(method(mesh, "get_isReadable", 0)),
        has_attribute: f!(method(mesh, "HasVertexAttribute", 1)),
        materials: f!(method(renderer, "get_sharedMaterials", 0)),
        shader: f!(method(material, "get_shader", 0)),
        width: f!(method(texture, "get_width", 0)),
        height: f!(method(texture, "get_height", 0)),
        texture_names,
    })
}

pub(super) struct Reader<'a> {
    pub(super) f: &'a Fns,
    held: Vec<u32>,
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        for h in self.held.drain(..) {
            unsafe { (self.f.gc_free)(h) };
        }
    }
}

const NONE: *const c_void = std::ptr::null();

impl<'a> Reader<'a> {
    pub(super) fn new(f: &'a Fns) -> Self {
        Self { f, held: Vec::new() }
    }

    pub(super) unsafe fn hold(&mut self, obj: Obj) -> Obj {
        if !obj.is_null() {
            self.held.push((self.f.gc_new)(obj, false));
        }
        obj
    }

    pub(super) unsafe fn alive(&self, obj: Obj) -> bool {
        !obj.is_null() && (self.f.alive)(obj, NONE)
    }

    pub(super) unsafe fn name(&self, obj: Obj) -> String {
        if self.alive(obj) { string((self.f.name)(obj, NONE)) } else { String::new() }
    }

    unsafe fn field_at(&self, obj: Obj, name: &CStr) -> Option<*const u8> {
        if obj.is_null() {
            return None;
        }
        let mut class = (self.f.get_class)(obj);
        while !class.is_null() {
            let field = (self.f.field)(class, name.as_ptr());
            if !field.is_null() {
                return Some((obj as *const u8).add((self.f.offset)(field)));
            }
            class = (self.f.parent_class)(class);
        }
        None
    }

    pub(super) unsafe fn field_obj(&self, obj: Obj, name: &CStr) -> Obj {
        self.field_at(obj, name).map_or(std::ptr::null_mut(), |p| *(p as *const Obj))
    }

    pub(super) unsafe fn field_i32(&self, obj: Obj, name: &CStr) -> i32 {
        self.field_at(obj, name).map_or(0, |p| *(p as *const i32))
    }

    pub(super) unsafe fn is_skinned(&self, obj: Obj) -> bool {
        let mut class = (self.f.get_class)(obj);
        while !class.is_null() {
            if CStr::from_ptr((self.f.class_name)(class)).to_bytes() == b"SkinnedMeshRenderer" {
                return true;
            }
            class = (self.f.parent_class)(class);
        }
        false
    }

    pub(super) unsafe fn matrix(&self, get: OutFn, tr: Obj) -> Mat4 {
        let mut m = [0f32; 16];
        get(tr, m.as_mut_ptr() as Obj, NONE);
        m.map(f64::from)
    }

    unsafe fn local(&self, tr: Obj) -> Mat4 {
        let (mut p, mut q, mut s) = ([0f32; 3], [0f32; 4], [0f32; 3]);
        (self.f.local_position)(tr, p.as_mut_ptr() as Obj, NONE);
        (self.f.local_rotation)(tr, q.as_mut_ptr() as Obj, NONE);
        (self.f.local_scale)(tr, s.as_mut_ptr() as Obj, NONE);
        glb::from_trs(p, q, s)
    }
}

unsafe fn string(s: Obj) -> String {
    if s.is_null() {
        return String::new();
    }
    let len = *((s as *const u8).add(0x10) as *const i32);
    if !(1..=512).contains(&len) {
        return String::new();
    }
    String::from_utf16_lossy(std::slice::from_raw_parts((s as *const u8).add(0x14) as *const u16, len as usize))
}

pub(super) unsafe fn array<T>(arr: Obj) -> (usize, *const T) {
    if arr.is_null() {
        return (0, std::ptr::null());
    }
    let len = *((arr as *const u8).add(0x18) as *const usize);
    (len.min(MAX_NUMBERS), (arr as *const u8).add(0x20) as *const T)
}

pub(super) unsafe fn objects(arr: Obj) -> Vec<Obj> {
    let (len, items) = array::<Obj>(arr);
    (0..len.min(MAX_ITEMS)).map(|i| *items.add(i)).collect()
}

pub(super) unsafe fn native(obj: Obj) -> usize {
    *((obj as *const u8).add(0x10) as *const usize)
}

struct Tree {
    nodes: Vec<Node>,
    index: HashMap<usize, usize>,
}

impl Tree {
    unsafe fn add(&mut self, r: &mut Reader, tr: Obj) -> Option<usize> {
        let mut missing = Vec::new();
        let mut at = tr;
        let mut parent = loop {
            if !r.alive(at) || missing.len() > MAX_DEPTH {
                return None;
            }
            if let Some(i) = self.index.get(&native(at)) {
                break *i;
            }
            missing.push(at);
            at = (r.f.parent)(at, NONE);
            r.hold(at);
        };
        for tr in missing.into_iter().rev() {
            self.nodes.push(Node { name: r.name(tr), parent: Some(parent), local: r.local(tr) });
            parent = self.nodes.len() - 1;
            self.index.insert(native(tr), parent);
        }
        Some(parent)
    }
}

struct Character {
    name: String,
    nodes: Vec<Node>,
    skins: Vec<Skin>,
    meshes: Vec<Value>,
}

unsafe fn textures(r: &mut Reader, material: Obj) -> Vec<Value> {
    let Some((names, ids, get)) = r.f.texture_names else { return Vec::new() };
    let names = r.hold(names(material));
    let ids = r.hold(ids(material));
    let names = objects(names);
    let (count, ids) = array::<i32>(ids);
    let mut out = Vec::new();
    for (i, name) in names.iter().enumerate().take(count) {
        let texture = get(material, *ids.add(i));
        r.hold(texture);
        if r.alive(texture) {
            out.push(json!({
                "slot": string(*name),
                "texture": r.name(texture),
                "size": [(r.f.width)(texture, NONE), (r.f.height)(texture, NONE)],
            }));
        }
    }
    out
}

unsafe fn materials(r: &mut Reader, renderer: Obj) -> Vec<Value> {
    let arr = (r.f.materials)(renderer, NONE);
    r.hold(arr);
    let mut out = Vec::new();
    for material in objects(arr) {
        if !r.alive(material) {
            out.push(Value::Null);
            continue;
        }
        let shader = (r.f.shader)(material, NONE);
        r.hold(shader);
        out.push(json!({ "material": r.name(material), "shader": r.name(shader), "textures": textures(r, material) }));
    }
    out
}

fn file_name(chara: i32, mob: i32, head: i32, dress: i32, mini: bool) -> String {
    let who = if mob > 0 { format!("mob{mob}") } else { format!("chr{chara:04}_{head:02}") };
    format!("{who}_dress{dress}{}", if mini { "_mini" } else { "" })
}

pub(super) unsafe fn character_name(r: &Reader, model: Obj) -> String {
    let info = r.field_obj(model, c"_buildInfo");
    if info.is_null() {
        return "unknown".to_owned();
    }
    let get = |name| r.field_i32(info, name);
    file_name(
        get(c"_charaId"),
        get(c"_mobId"),
        get(c"_headModelSubId"),
        get(c"_dressId"),
        get(c"_controllerType") == CONTROLLER_MINI,
    )
}

unsafe fn read_character(r: &mut Reader, model: Obj, name: String) -> Result<Character, String> {
    let root = (r.f.transform)(model, NONE);
    r.hold(root);
    if !r.alive(root) {
        return Err(format!("{name}: no transform"));
    }
    let mut tree = Tree {
        nodes: vec![Node { name: name.clone(), parent: None, local: glb::IDENTITY }],
        index: HashMap::from([(native(root), 0)]),
    };
    let to_root = r.matrix(r.f.world_to_local, root);
    let mut skins = Vec::new();
    let mut meshes = Vec::new();
    for renderer in renderers(r, model) {
        if !r.alive(renderer) || !r.is_skinned(renderer) {
            continue;
        }
        let mesh = (r.f.mesh)(renderer, NONE);
        r.hold(mesh);
        if !r.alive(mesh) {
            continue;
        }
        let bones = (r.f.bones)(renderer, NONE);
        r.hold(bones);
        let bones: Vec<Option<usize>> = objects(bones).into_iter().map(|b| tree.add(r, b)).collect();
        let (count, items) = array::<[f32; 16]>(r.hold((r.f.bindposes)(mesh, NONE)));
        let bind: Vec<Mat4> = (0..count).map(|i| items.add(i).read_unaligned().map(f64::from)).collect();
        let place = (r.f.transform)(renderer, NONE);
        r.hold(place);
        let to_model = r.alive(place).then(|| glb::mul(&to_root, &r.matrix(r.f.local_to_world, place)));
        let part = r.name(renderer);
        let attributes: Vec<&str> = VERTEX_ATTRIBUTES
            .iter()
            .enumerate()
            .filter(|(i, _)| (r.f.has_attribute)(mesh, *i as i32, NONE))
            .map(|(_, n)| *n)
            .collect();
        meshes.push(json!({
            "part": part,
            "mesh": r.name(mesh),
            "vertices": (r.f.vertex_count)(mesh, NONE),
            "sub_meshes": (r.f.sub_meshes)(mesh, NONE),
            "readable": (r.f.readable)(mesh, NONE),
            "vertex_data": attributes,
            "bind_poses": bind.len(),
            "bones": bones.iter().map(|b| b.map(|b| tree.nodes[b].name.clone())).collect::<Vec<_>>(),
            "materials": materials(r, renderer),
        }));
        skins.push(Skin { mesh: part, bones, bind, to_model });
    }
    if skins.is_empty() {
        return Err(format!("{name}: no skinned mesh"));
    }
    Ok(Character { name, nodes: tree.nodes, skins, meshes })
}

pub(super) unsafe fn characters(r: &Reader) -> Vec<Obj> {
    let updater = (r.f.singleton)(r.f.updater_class);
    objects(r.field_obj(updater, c"_executeArray")).into_iter().filter(|m| r.alive(*m)).collect()
}

pub(super) unsafe fn waiting(r: &Reader) -> Vec<Obj> {
    let updater = (r.f.singleton)(r.f.updater_class);
    [c"_registerQueue", c"_fastRegisterQueue"]
        .into_iter()
        .flat_map(|q| objects(r.field_obj(r.field_obj(updater, q), c"_array")))
        .filter(|m| r.alive(*m))
        .collect()
}

pub(super) unsafe fn renderers(r: &Reader, model: Obj) -> Vec<Obj> {
    let holder = r.field_obj(model, c"_rendererHolder");
    objects(r.field_obj(holder, c"_rendererArray"))
}

pub(super) unsafe fn followed(r: &Reader) -> Result<(String, Obj), &'static str> {
    let controller = match crate::screen::view_controller() {
        Some((DRESS_CHANGE, c)) if !c.is_null() => c,
        _ => return Err("Open Change outfit in the game and choose a character."),
    };
    if r.field_i32(controller, c"_currentPageState") != PAGE_CHARACTER {
        return Err("Choose a character in Change outfit.");
    }
    let viewer = r.field_obj(controller, c"_modelViewer");
    if r.field_i32(viewer, c"_charaType") != 0 {
        return Err("Show the normal character, not the mini one.");
    }
    let shown = r.field_obj(viewer, c"_simpleModelController");
    let model = characters(r).into_iter().find(|m| native(*m) == native(shown)).ok_or("The character is still loading.")?;
    Ok((character_name(r, model), model))
}

unsafe fn read_followed() -> Result<Character, String> {
    let api = crate::telemetry::API;
    let f = resolve(api.as_ref().ok_or("plugin not ready")?)?;
    let mut r = Reader::new(&f);
    let (name, model) = super::custom_model::subject_on_main(&r)?;
    read_character(&mut r, model, name)
}

fn duplicates(nodes: &[Node]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut twice: Vec<String> = nodes.iter().filter(|n| !seen.insert(&n.name)).map(|n| n.name.clone()).collect();
    twice.sort();
    twice.dedup();
    twice
}

fn files(c: &Character) -> (Vec<u8>, Vec<u8>) {
    let rest = glb::rest_pose(&c.nodes, &c.skins);
    let guessed: Vec<&str> =
        c.nodes.iter().zip(&rest.exact).skip(1).filter(|(_, e)| !**e).map(|(n, _)| n.name.as_str()).collect();
    let info = json!({
        "character": c.name,
        "bones": c.nodes.len(),
        "bones_with_the_same_name": duplicates(&c.nodes),
        "bones_without_a_rest_pose": guessed,
        "largest_mismatch_between_meshes": rest.mismatch,
        "meshes": c.meshes,
    });
    let summary = json!({ "character": c.name });
    (glb::write(&c.name, &c.nodes, &rest, &summary), serde_json::to_vec_pretty(&info).unwrap_or_default())
}

pub(crate) fn folder() -> PathBuf {
    output_path(FOLDER)
}

fn export() -> Result<String, String> {
    let c = crate::runtime::run_on_main(|| unsafe { read_followed() }, 5000)??;
    let dir = folder();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let (glb, info) = files(&c);
    for (ext, body) in [("glb", glb), ("json", info)] {
        let path = dir.join(format!("{}.{ext}", c.name));
        std::fs::write(&path, body).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    }
    debug_log(&format!("[skeleton] {}: {} bones, {} meshes", c.name, c.nodes.len(), c.meshes.len()));
    Ok(format!("Saved {}", c.name))
}

pub(crate) fn busy() -> bool {
    BUSY.load(Ordering::Relaxed)
}

pub(crate) fn result() -> Option<Result<String, String>> {
    RESULT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(crate) fn start() {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new().name("agnes-skeleton".into()).spawn(|| {
        let done = std::panic::catch_unwind(export).unwrap_or_else(|_| Err("The export failed.".to_owned()));
        if let Err(e) = &done {
            debug_log(&format!("[skeleton] {e}"));
        }
        *RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(done);
        BUSY.store(false, Ordering::Release);
    });
    if spawned.is_err() {
        BUSY.store(false, Ordering::Release);
    }
}
