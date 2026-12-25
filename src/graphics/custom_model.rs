mod ears;
mod eyes;
pub(crate) mod face_log;
mod fit;
mod gltf;
pub(crate) mod library;
pub(crate) mod skin;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::skeleton::{self, glb::Mat4, native, objects, Obj, Reader};
use crate::telemetry::{debug_log, il2cpp_lookup, master_rows, now_millis, resolve_class, Api, Col};
use fit::{BoneWeight, Target};
use gltf::Part;
use skin::Skin;

const BODY: &str = "M_Body";
const HAIR: &str = "M_Hair";
const FACE: &str = "M_Face";
const CORE: [&str; 2] = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"];
const IMAGE: [&str; 2] = ["UnityEngine.ImageConversionModule", "UnityEngine.ImageConversionModule.dll"];
const CORLIB: [&str; 2] = ["mscorlib", "mscorlib.dll"];
const HIDE_DONT_UNLOAD: i32 = 32;
const COLOR_SPACE_LINEAR: i32 = 1;
const EYE_NUMBERS: [&str; 1] = ["_MainParam"];
const WATCHED_FOR_MS: u64 = 2000;
const TEXT_CHARACTER: i64 = 6;
const TEXT_DRESS: i64 = 14;

#[derive(Clone, Copy)]
enum Plain {
    Main,
    Shade,
    Color([u8; 4]),
}

type Slot = (&'static str, &'static str, Plain);

struct Spec {
    mesh: &'static str,
    materials: &'static [(&'static str, &'static [Slot])],
}

const MAIN: Slot = ("_MainTex", "diff", Plain::Main);
const TOON: Slot = ("_ToonMap", "shad_c", Plain::Shade);
const BASE: Slot = ("_TripleMaskMap", "base", Plain::Color([192, 0, 255, 255]));
const CTRL: Slot = ("_OptionMaskMap", "ctrl", Plain::Color([0, 0, 99, 255]));
const CLEAR: Plain = Plain::Color([0; 4]);
const SKIN: &[Slot] = &[MAIN, TOON, BASE, CTRL];

const SPECS: [Spec; 5] = [
    Spec { mesh: BODY, materials: &[("", SKIN)] },
    Spec { mesh: HAIR, materials: &[("hair_", SKIN)] },
    Spec {
        mesh: FACE,
        materials: &[
            ("face_", SKIN),
            ("eye_", &[MAIN, ("_High0Tex", "high0", CLEAR), ("_High1Tex", "high1", CLEAR), ("_High2Tex", "high2", CLEAR)]),
        ],
    },
    Spec {
        mesh: "M_Tail",
        materials: &[("tail_", &[MAIN, TOON, BASE, CTRL, ("_MaskColorTex", "mask", Plain::Color([0, 0, 0, 255]))])],
    },
    Spec { mesh: "M_Cheek", materials: &[("cheek_", &[MAIN])] },
];
const SHADE: f64 = 0.72;

static ENABLED: AtomicBool = AtomicBool::new(false);
static WATCHED_MS: AtomicU64 = AtomicU64::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static VERSION: AtomicU64 = AtomicU64::new(0);
static LOOK: AtomicU64 = AtomicU64::new(0);
static SKINS: Mutex<Skins> = Mutex::new(Skins { version: 0, list: Vec::new() });
static SHOWN: AtomicU64 = AtomicU64::new(0);
static NAMES: Mutex<Option<Names>> = Mutex::new(None);
static SUBJECT: Mutex<Result<String, String>> = Mutex::new(Err(String::new()));
static STATE: Mutex<Option<State>> = Mutex::new(None);
static STATUS: Mutex<Vec<Status>> = Mutex::new(Vec::new());

struct Skins {
    version: u64,
    list: Vec<Arc<Skin>>,
}

type Names = HashMap<(i64, i64), Option<String>>;

pub(crate) struct PartFile {
    spec: usize,
    hidden: bool,
    mesh: Option<Part>,
    earless: Option<Part>,
    pictures: Vec<Vec<Option<Vec<u8>>>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Status {
    pub(crate) character: String,
    pub(crate) outfit: String,
    pub(crate) part: &'static str,
    pub(crate) line: Line,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Line {
    Waiting(String),
    Shown(String),
    Error(String),
}

type IndicesFn = unsafe extern "C" fn(Obj, i32, *const c_void) -> Obj;
type SetTrianglesFn = unsafe extern "C" fn(Obj, Obj, i32, bool, *const c_void);
type CtorFn = unsafe extern "C" fn(Obj, *const c_void);
type Ctor2Fn = unsafe extern "C" fn(Obj, i32, i32, *const c_void);
type SetFn = unsafe extern "C" fn(Obj, Obj, *const c_void);
type SetI32Fn = unsafe extern "C" fn(Obj, i32, *const c_void);
type GetFn = unsafe extern "C" fn(Obj, *const c_void) -> Obj;
type LoadImageFn = unsafe extern "C" fn(Obj, Obj, *const c_void) -> bool;
type GetTextureFn = unsafe extern "C" fn(Obj, i32, *const c_void) -> Obj;
type SetTextureFn = unsafe extern "C" fn(Obj, i32, Obj, *const c_void);
type StaticFn = unsafe extern "C" fn(Obj, *const c_void);
type StaticI32Fn = unsafe extern "C" fn(*const c_void) -> i32;
type IdFn = unsafe extern "C" fn(Obj, *const c_void) -> i32;
type VectorsFn = unsafe extern "C" fn(Obj, i32, *const c_void) -> Obj;
type CountFn = unsafe extern "C" fn(Obj, i32, *const c_void) -> i32;
type ArrayNewFn = unsafe extern "C" fn(Obj, usize) -> Obj;
type ObjectNewFn = unsafe extern "C" fn(Obj) -> Obj;
type Copy2Fn = unsafe extern "C" fn(Obj, Obj, *const c_void);
type GcTargetFn = unsafe extern "C" fn(u32) -> Obj;
type GcNewFn = unsafe extern "C" fn(Obj, bool) -> u32;

struct EyeFns {
    vertices: GetFn,
    weights: GetFn,
    vectors: Option<(VectorsFn, CountFn)>,
    ids: [i32; 1],
}

struct EarFns {
    vertices: GetFn,
    normals: GetFn,
    weights: GetFn,
    material_class: Obj,
    copy_new: Copy2Fn,
    copy: SetFn,
    set_shader: SetFn,
    set_materials: SetFn,
}

struct Unity {
    read: skeleton::Fns,
    object_new: ObjectNewFn,
    array_new: ArrayNewFn,
    gc_target: GcTargetFn,
    gc_weak: GcNewFn,
    mesh_class: Obj,
    texture_class: Obj,
    items: [Obj; 9],
    mesh_ctor: CtorFn,
    texture_ctor: Ctor2Fn,
    load_image: LoadImageFn,
    set_hide_flags: SetI32Fn,
    destroy: StaticFn,
    set_index_format: SetI32Fn,
    set_sub_meshes: SetI32Fn,
    set_mesh: SetFn,
    set_vertices: SetFn,
    set_normals: SetFn,
    set_tangents: SetFn,
    set_uv: SetFn,
    set_uv2: SetFn,
    set_uv3: SetFn,
    set_colors: SetFn,
    set_weights: SetFn,
    set_bind: SetFn,
    set_triangles: SetTrianglesFn,
    get_indices: Option<IndicesFn>,
    get_colors: GetFn,
    get_uv: GetFn,
    get_uv2: GetFn,
    get_uv3: GetFn,
    get_materials: GetFn,
    get_texture: GetTextureFn,
    set_texture: SetTextureFn,
    slots: HashMap<&'static str, i32>,
    linear: bool,
    eyes: Result<EyeFns, String>,
    ears: Result<EarFns, String>,
    frame: Option<StaticI32Fn>,
}

type Pictures = HashMap<usize, Result<u32, String>>;

const TRIES: u32 = 30;

struct Built {
    mesh: u32,
    own: u32,
    pictures: Vec<Vec<(i32, u32, u32)>>,
    bones: Vec<String>,
    ears: Option<usize>,
    notes: Vec<String>,
}

struct EarsOn {
    renderer: u32,
    source: u32,
    material: u32,
    pictures: Vec<(i32, u32)>,
}

struct State {
    unity: Result<Unity, String>,
    version: u64,
    look: u64,
    skins: Vec<Arc<Skin>>,
    pictures: Pictures,
    waiting: Vec<Arc<Skin>>,
    seen: HashMap<(usize, usize), u32>,
    frame: i32,
    built: HashMap<(String, usize, bool), Result<Built, String>>,
    ears: Vec<EarsOn>,
    meshes: Vec<(u32, u32)>,
    materials: Vec<(u32, Vec<(i32, u32)>)>,
}

unsafe impl Send for State {}

unsafe fn resolve(api: &Api) -> Result<Unity, String> {
    let class = |images: [&str; 2], ns: &str, name: &str| {
        images.iter().find_map(|i| resolve_class(api, i, ns, name)).ok_or_else(|| format!("{name} not found"))
    };
    let core = |name: &str| class(CORE, "UnityEngine", name);
    let method = |class: Obj, name: &str, args: i32| {
        let name_c = CString::new(name).map_err(|e| e.to_string())?;
        let p = (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args) as usize;
        if p == 0 { Err(format!("{name} not found")) } else { Ok(p) }
    };
    let sym = |name: &str| {
        let p = il2cpp_lookup(api, name) as usize;
        if p == 0 { Err(format!("{name} not found")) } else { Ok(p) }
    };
    macro_rules! f {
        ($e:expr) => {
            std::mem::transmute::<usize, _>($e?)
        };
    }
    let (object, mesh, texture2d) = (core("Object")?, core("Mesh")?, core("Texture2D")?);
    let (skinned, renderer, material) = (core("SkinnedMeshRenderer")?, core("Renderer")?, core("Material")?);
    let to_id: IdFn = f!(method(core("Shader")?, "PropertyToID", 1));
    let mut slots = HashMap::new();
    for (name, ..) in SPECS.iter().flat_map(|s| s.materials).flat_map(|m| m.1) {
        let name_c = CString::new(*name).map_err(|e| e.to_string())?;
        slots.insert(*name, to_id((api.il2cpp_string_new)(name_c.as_ptr()), std::ptr::null()));
    }
    let linear = core("QualitySettings")
        .and_then(|c| method(c, "get_activeColorSpace", 0))
        .is_ok_and(|p| std::mem::transmute::<usize, StaticI32Fn>(p)(std::ptr::null()) == COLOR_SPACE_LINEAR);
    let id = |name: &str| to_id((api.il2cpp_string_new)(CString::new(name).unwrap_or_default().as_ptr()), std::ptr::null());
    let icall = |name: &CStr| -> Result<usize, String> {
        let resolve: unsafe extern "C" fn(*const c_char) -> Obj = std::mem::transmute(sym("il2cpp_resolve_icall")?);
        Ok(resolve(name.as_ptr()) as usize)
    };
    let eyes = (|| -> Result<EyeFns, String> {
        Ok(EyeFns {
            vertices: f!(method(mesh, "get_vertices", 0)),
            weights: f!(method(mesh, "get_boneWeights", 0)),
            vectors: match (
                icall(c"UnityEngine.Material::GetVectorArrayImpl")?,
                icall(c"UnityEngine.Material::GetVectorArrayCountImpl")?,
            ) {
                (0, _) | (_, 0) => {
                    debug_log("[custom] Unity does not give the numbers behind the eyes");
                    None
                }
                (get, count) => Some((
                    std::mem::transmute::<usize, VectorsFn>(get),
                    std::mem::transmute::<usize, CountFn>(count),
                )),
            },
            ids: EYE_NUMBERS.map(id),
        })
    })();
    if let Err(e) = &eyes {
        debug_log(&format!("[custom] the eyes cannot be measured: {e}"));
    }
    let ears = (|| -> Result<EarFns, String> {
        Ok(EarFns {
            vertices: f!(method(mesh, "get_vertices", 0)),
            normals: f!(method(mesh, "get_normals", 0)),
            weights: f!(method(mesh, "get_boneWeights", 0)),
            material_class: material,
            copy_new: f!(method(material, "CreateWithMaterial", 2)),
            copy: f!(method(material, "CopyPropertiesFromMaterial", 1)),
            set_shader: f!(method(material, "set_shader", 1)),
            set_materials: f!(method(renderer, "set_sharedMaterials", 1)),
        })
    })();
    if let Err(e) = &ears {
        debug_log(&format!("[custom] the game's ears cannot be kept: {e}"));
    }
    Ok(Unity {
        read: skeleton::resolve(api)?,
        object_new: f!(sym("il2cpp_object_new")),
        array_new: f!(sym("il2cpp_array_new")),
        gc_target: f!(sym("il2cpp_gchandle_get_target")),
        gc_weak: f!(sym("il2cpp_gchandle_new_weakref")),
        mesh_class: mesh,
        texture_class: texture2d,
        items: [
            core("Vector2")?,
            core("Vector3")?,
            core("Vector4")?,
            core("Color32")?,
            core("BoneWeight")?,
            core("Matrix4x4")?,
            class(CORLIB, "System", "Int32")?,
            class(CORLIB, "System", "Byte")?,
            material,
        ],
        mesh_ctor: f!(method(mesh, ".ctor", 0)),
        texture_ctor: f!(method(texture2d, ".ctor", 2)),
        load_image: f!(method(class(IMAGE, "UnityEngine", "ImageConversion")?, "LoadImage", 2)),
        set_hide_flags: f!(method(object, "set_hideFlags", 1)),
        destroy: f!(method(object, "Destroy", 1)),
        set_index_format: f!(method(mesh, "set_indexFormat", 1)),
        set_sub_meshes: f!(method(mesh, "set_subMeshCount", 1)),
        set_mesh: f!(method(skinned, "set_sharedMesh", 1)),
        set_vertices: f!(method(mesh, "set_vertices", 1)),
        set_normals: f!(method(mesh, "set_normals", 1)),
        set_tangents: f!(method(mesh, "set_tangents", 1)),
        set_uv: f!(method(mesh, "set_uv", 1)),
        set_uv2: f!(method(mesh, "set_uv2", 1)),
        set_uv3: f!(method(mesh, "set_uv3", 1)),
        set_colors: f!(method(mesh, "set_colors32", 1)),
        set_weights: f!(method(mesh, "set_boneWeights", 1)),
        set_bind: f!(method(mesh, "set_bindposes", 1)),
        set_triangles: f!(method(mesh, "SetTriangles", 3)),
        get_indices: method(mesh, "GetIndices", 1).ok().map(|p| std::mem::transmute::<usize, IndicesFn>(p)),
        get_colors: f!(method(mesh, "get_colors32", 0)),
        get_uv: f!(method(mesh, "get_uv", 0)),
        get_uv2: f!(method(mesh, "get_uv2", 0)),
        get_uv3: f!(method(mesh, "get_uv3", 0)),
        get_materials: f!(method(renderer, "get_sharedMaterials", 0)),
        get_texture: f!(method(material, "GetTextureImpl", 1)),
        set_texture: f!(method(material, "SetTextureImpl", 2)),
        slots,
        linear,
        eyes,
        ears,
        frame: core("Time")
            .and_then(|c| method(c, "get_frameCount", 0))
            .ok()
            .map(|p| std::mem::transmute::<usize, StaticI32Fn>(p)),
    })
}

const NONE: *const c_void = std::ptr::null();

impl Unity {
    unsafe fn array<T: Copy>(&self, r: &mut Reader, class: usize, items: &[T]) -> Obj {
        let arr = r.hold((self.array_new)(self.items[class], items.len()));
        if !arr.is_null() {
            std::ptr::copy_nonoverlapping(items.as_ptr(), (arr as *mut u8).add(0x20) as *mut T, items.len());
        }
        arr
    }

    unsafe fn get(&self, r: &Reader, handle: u32) -> Option<Obj> {
        if handle == 0 {
            return None;
        }
        let obj = (self.gc_target)(handle);
        r.alive(obj).then_some(obj)
    }

    unsafe fn keep(&self, obj: Obj) -> u32 {
        if obj.is_null() { 0 } else { (self.read.gc_new)(obj, false) }
    }

    unsafe fn free(&self, handle: u32) {
        if handle != 0 {
            (self.read.gc_free)(handle);
        }
    }

    unsafe fn picture(&self, r: &mut Reader, bytes: &[u8]) -> Result<Obj, String> {
        let texture = r.hold((self.object_new)(self.texture_class));
        if texture.is_null() {
            return Err("no memory for a picture".to_owned());
        }
        (self.texture_ctor)(texture, 2, 2, NONE);
        (self.set_hide_flags)(texture, HIDE_DONT_UNLOAD, NONE);
        let data = self.array(r, 7, bytes);
        if data.is_null() || !(self.load_image)(texture, data, NONE) {
            (self.destroy)(texture, NONE);
            return Err("a picture cannot be read: use PNG".to_owned());
        }
        Ok(texture)
    }

    unsafe fn shared(&self, r: &mut Reader, pictures: &mut Pictures, bytes: &[u8]) -> Result<u32, String> {
        let place = bytes.as_ptr() as usize;
        match pictures.get(&place) {
            Some(Ok(h)) if self.get(r, *h).is_none() => {}
            Some(known) => return known.clone(),
            None => {}
        }
        let made = self.picture(r, bytes).map(|t| self.keep(t));
        pictures.insert(place, made.clone());
        made
    }

    unsafe fn list<T: Copy>(&self, r: &mut Reader, arr: Obj) -> Vec<T> {
        let (n, items) = skeleton::array::<T>(r.hold(arr));
        (0..n).map(|i| *items.add(i)).collect()
    }

    unsafe fn materials(&self, r: &mut Reader, renderer: Obj, spec: &Spec) -> Vec<(usize, Obj)> {
        let all = objects(r.hold((self.get_materials)(renderer, NONE)));
        let names: Vec<String> = all.iter().map(|m| if r.alive(*m) { r.name(*m) } else { String::new() }).collect();
        material_order(&names, spec.materials.len()).into_iter().filter_map(|i| Some((i, *all.get(i)?))).collect()
    }

    unsafe fn eye_numbers(&self, r: &mut Reader, material: Obj) -> Vec<f32> {
        let Ok(EyeFns { vectors: Some((get, count)), ids, .. }) = &self.eyes else { return Vec::new() };
        let mut out = Vec::new();
        for id in ids {
            if count(material, *id, NONE) > 0 {
                let list: Vec<[f32; 4]> = self.list(r, get(material, *id, NONE));
                out.extend(list.into_iter().flatten());
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn build(
        &self,
        r: &mut Reader,
        pictures: &mut Pictures,
        name: &str,
        other_outfit: bool,
        own_ears: bool,
        file: &PartFile,
        renderer: Obj,
        own: Obj,
        model: Obj,
    ) -> Result<Built, String> {
        let spec = &SPECS[file.spec];
        let materials = self.materials(r, renderer, spec);
        let mut built = Built { mesh: 0, own: self.keep(own), pictures: Vec::new(), bones: Vec::new(), ears: None, notes: Vec::new() };
        let made = self.fill(r, pictures, name, other_outfit, own_ears, file, spec, &materials, renderer, own, model, &mut built);
        if let Err(e) = made {
            self.discard(r, built);
            return Err(e);
        }
        Ok(built)
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn fill(
        &self,
        r: &mut Reader,
        pictures: &mut Pictures,
        name: &str,
        other_outfit: bool,
        own_ears: bool,
        file: &PartFile,
        spec: &Spec,
        materials: &[(usize, Obj)],
        renderer: Obj,
        own: Obj,
        model: Obj,
        built: &mut Built,
    ) -> Result<(), String> {
        if file.hidden || file.mesh.is_some() {
            let target = target(r, renderer, own, model, spec.mesh)?;
            let mut fitted = match file.earless.as_ref().filter(|_| own_ears).or(file.mesh.as_ref()) {
                Some(part) => fit::fit(part, &target, other_outfit)?,
                None => fit::Fitted::nothing(),
            };
            let order: Vec<usize> = materials.iter().map(|m| m.0).collect();
            let mut ears = None;
            if own_ears && spec.mesh == HAIR && !file.hidden {
                match self.game_ears(r, renderer, own, &target) {
                    Ok(found) => {
                        debug_log(&format!("[custom] {name}: own ears have {} faces", found.0.triangles.len() / 3));
                        built.ears = Some(found.1);
                        ears = Some(found);
                    }
                    Err(e) => fitted.notes.push(format!("the character's own ears cannot be shown: {e}")),
                }
            }
            built.mesh = self.keep(self.mesh(r, name, &fitted, &target, own, &order, ears.as_ref()));
            built.notes = fitted.notes;
            built.bones = target.bones;
        }
        for ((_, slots), (files, (_, material))) in spec.materials.iter().zip(file.pictures.iter().zip(materials)) {
            let mut list = Vec::new();
            for ((slot, ending, _), bytes) in slots.iter().zip(files) {
                let (Some(bytes), Some(id)) = (bytes, self.slots.get(slot)) else { continue };
                match self.shared(r, pictures, bytes) {
                    Ok(ours) => {
                        let theirs = if r.alive(*material) { r.hold((self.get_texture)(*material, *id, NONE)) } else { std::ptr::null_mut() };
                        list.push((*id, ours, self.keep(theirs)));
                    }
                    Err(e) => {
                        built.pictures.push(list);
                        return Err(format!("{ending}: {e}"));
                    }
                }
            }
            built.pictures.push(list);
        }
        Ok(())
    }

    unsafe fn game_ears(&self, r: &mut Reader, renderer: Obj, own: Obj, target: &Target) -> Result<(ears::Ears, usize), String> {
        let f = self.ears.as_ref().map_err(Clone::clone)?;
        let get = self.get_indices.ok_or("GetIndices not found")?;
        let corners: Vec<i32> = self.list(r, get(own, 0, NONE));
        let positions: Vec<[f32; 3]> = self.list(r, (f.vertices)(own, NONE));
        let weights: Vec<BoneWeight> = self.list(r, (f.weights)(own, NONE));
        let hair = ears::Hair { positions: &positions, weights: &weights, bones: &target.bones };
        let found = ears::find(&hair, &corners).ok_or("they are not in its hair")?;
        let place = (self.read.sub_meshes)(own, NONE).max(1) as usize;
        let materials = objects(r.hold((self.get_materials)(renderer, NONE))).len();
        if materials != place {
            return Err(format!("the hair has {materials} materials for {place} parts"));
        }
        Ok((found, place))
    }

    unsafe fn copy_material(&self, r: &mut Reader, f: &EarFns, source: Obj) -> Obj {
        let copy = r.hold((self.object_new)(f.material_class));
        if !copy.is_null() {
            (f.copy_new)(copy, source, NONE);
            (self.set_hide_flags)(copy, HIDE_DONT_UNLOAD, NONE);
        }
        copy
    }

    unsafe fn destroy(&self, r: &Reader, handle: u32) {
        if let Some(obj) = self.get(r, handle) {
            (self.destroy)(obj, NONE);
        }
        self.free(handle);
    }

    unsafe fn discard(&self, r: &Reader, b: Built) {
        self.destroy(r, b.mesh);
        b.pictures.iter().flatten().for_each(|p| self.free(p.2));
        self.free(b.own);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn mesh(
        &self,
        r: &mut Reader,
        name: &str,
        fitted: &fit::Fitted,
        target: &Target,
        own: Obj,
        order: &[usize],
        ears: Option<&(ears::Ears, usize)>,
    ) -> Obj {
        let count = fitted.positions.len();
        let own_colors: Vec<[u8; 4]> = self.list(r, (self.get_colors)(own, NONE));
        let own_uvs: Vec<[f32; 2]> = self.list(r, (self.get_uv)(own, NONE));
        let own_uv2: Vec<[f32; 2]> = self.list(r, (self.get_uv2)(own, NONE));
        let own_uv3: Vec<[f32; 2]> = self.list(r, (self.get_uv3)(own, NONE));
        let (color, uv2, uv3) = (fit::median(&own_colors), fit::median(&own_uv2), fit::median(&own_uv3));
        let parts = (self.read.sub_meshes)(own, NONE);
        debug_log(&format!(
            "[custom] {name}: original has {} colors (middle {color:?}, {}), uv2 middle {uv2:?}, uv3 middle {uv3:?}",
            own_colors.len(),
            spread(&own_colors),
        ));
        let talk = cfg!(feature = "debug-api");
        for i in 0..if talk { parts } else { 0 } {
            let Some(get) = self.get_indices else { break };
            let corners: Vec<i32> = self.list(r, get(own, i, NONE));
            debug_log(&format!(
                "[custom] {name}: original part {i}: {} faces, uv {}, uv2 {}",
                corners.len() / 3,
                bounds(&own_uvs, &corners),
                bounds(&own_uv2, &corners),
            ));
        }

        if let (Ok(f), Some(get), [_, eye]) = (&self.eyes, self.get_indices.filter(|_| talk), order) {
            let corners: Vec<i32> = self.list(r, get(own, *eye as i32, NONE));
            let positions: Vec<[f32; 3]> = self.list(r, (f.vertices)(own, NONE));
            let weights: Vec<BoneWeight> = self.list(r, (f.weights)(own, NONE));
            let face = eyes::Own {
                positions: &positions,
                uvs: &own_uvs,
                uv2: &own_uv2,
                weights: &weights,
                bones: &target.bones,
                to_model: &target.to_model,
            };
            for line in eyes::describe(&face, &corners) {
                debug_log(&format!("[custom] {name}: own eye {line}"));
            }
        }

        let mesh = r.hold((self.object_new)(self.mesh_class));
        (self.mesh_ctor)(mesh, NONE);
        (self.set_hide_flags)(mesh, HIDE_DONT_UNLOAD, NONE);
        let (mut positions, mut normals) = (fitted.positions.clone(), fitted.normals.clone());
        let (mut tangents, mut uvs, mut weights) = (fitted.tangents.clone(), fitted.uvs.clone(), fitted.weights.clone());
        let (mut colors, mut uv2s, mut uv3s) = (vec![color; count], vec![uv2; count], vec![uv3; count]);
        let mut ear_faces = None;
        if let (Some((ears, place)), Ok(f)) = (ears, &self.ears) {
            let own_normals: Vec<[f32; 3]> = self.list(r, (f.normals)(own, NONE));
            let own_positions: Vec<[f32; 3]> = self.list(r, (f.vertices)(own, NONE));
            let own_weights: Vec<BoneWeight> = self.list(r, (f.weights)(own, NONE));
            let faces: Vec<i32> = ears.triangles.iter().map(|i| i + count as i32).collect();
            positions.extend(ears.of(&own_positions));
            weights.extend(ears.of(&own_weights));
            normals.extend(ears.of(&own_normals));
            uvs.extend(ears.of(&own_uvs));
            colors.extend(ears.of(&own_colors));
            uv2s.extend(ears.of(&own_uv2));
            uv3s.extend(ears.of(&own_uv3));
            let all = positions.len();
            normals.resize(all, [0.0, 1.0, 0.0]);
            uvs.resize(all, [0.0; 2]);
            colors.resize(all, color);
            uv2s.resize(all, uv2);
            uv3s.resize(all, uv3);
            tangents.extend(normals[count..].iter().map(|n| fit::tangent(*n)));
            ear_faces = Some((faces, *place));
        }
        if positions.len() > usize::from(u16::MAX) {
            (self.set_index_format)(mesh, 1, NONE);
        }
        (self.set_vertices)(mesh, self.array(r, 1, &positions), NONE);
        (self.set_normals)(mesh, self.array(r, 1, &normals), NONE);
        (self.set_tangents)(mesh, self.array(r, 2, &tangents), NONE);
        (self.set_uv)(mesh, self.array(r, 0, &uvs), NONE);
        if !own_uv2.is_empty() {
            (self.set_uv2)(mesh, self.array(r, 0, &uv2s), NONE);
        }
        if !own_uv3.is_empty() {
            (self.set_uv3)(mesh, self.array(r, 0, &uv3s), NONE);
        }
        if !own_colors.is_empty() {
            (self.set_colors)(mesh, self.array(r, 3, &colors), NONE);
        }
        (self.set_weights)(mesh, self.array::<BoneWeight>(r, 4, &weights), NONE);
        let bind: Vec<[f32; 16]> = target.bind.iter().map(|m| m.map(|v| v as f32)).collect();
        (self.set_bind)(mesh, self.array(r, 5, &bind), NONE);
        let sub_meshes = parts.max(fitted.triangles.len() as i32).max(ear_faces.as_ref().map_or(0, |(_, place)| *place as i32 + 1));
        (self.set_sub_meshes)(mesh, sub_meshes, NONE);
        if let Some((faces, place)) = &ear_faces {
            (self.set_triangles)(mesh, self.array(r, 6, faces), *place as i32, true, NONE);
        }
        for (i, list) in fitted.triangles.iter().enumerate() {
            let place = order.get(i).copied().unwrap_or(i) as i32;
            (self.set_triangles)(mesh, self.array(r, 6, list), place, true, NONE);
        }
        debug_log(&format!(
            "[custom] {name}: {count} points, {:?} faces, linear colors: {}, notes: {:?}",
            fitted.triangles.iter().map(|t| t.len() / 3).collect::<Vec<_>>(),
            self.linear,
            fitted.notes
        ));
        mesh
    }
}

fn material_order(names: &[String], groups: usize) -> Vec<usize> {
    if groups < 2 {
        return vec![0];
    }
    let eye = names.iter().position(|n| n.contains("eye")).unwrap_or(1);
    vec![usize::from(eye == 0), eye]
}

fn bounds(uvs: &[[f32; 2]], corners: &[i32]) -> String {
    let mut used = corners.iter().filter_map(|i| uvs.get(*i as usize)).peekable();
    if used.peek().is_none() {
        return "none".to_owned();
    }
    let (lo, hi) = used.fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), v| {
        ([lo[0].min(v[0]), lo[1].min(v[1])], [hi[0].max(v[0]), hi[1].max(v[1])])
    });
    format!("{:.3},{:.3} to {:.3},{:.3}", lo[0], lo[1], hi[0], hi[1])
}

fn spread(colors: &[[u8; 4]]) -> String {
    (0..4)
        .map(|c| {
            let (lo, hi) = colors.iter().fold((255, 0), |(lo, hi), v| (v[c].min(lo), v[c].max(hi)));
            format!("{}{lo}-{hi}", ["r", " g", " b", " a"][c])
        })
        .collect()
}

unsafe fn bone_names(r: &mut Reader, renderer: Obj) -> Vec<String> {
    let bones = r.hold((r.f.bones)(renderer, NONE));
    objects(bones).into_iter().map(|b| r.name(b)).collect()
}

unsafe fn part_renderer(r: &Reader, model: Obj, part: &str) -> Option<Obj> {
    skeleton::renderers(r, model).into_iter().find(|x| r.alive(*x) && r.is_skinned(*x) && r.name(*x) == part)
}

unsafe fn bind_poses(r: &mut Reader, mesh: Obj) -> Vec<Mat4> {
    let (count, items) = skeleton::array::<[f32; 16]>(r.hold((r.f.bindposes)(mesh, NONE)));
    (0..count).map(|i| items.add(i).read_unaligned().map(f64::from)).collect()
}

unsafe fn target(r: &mut Reader, renderer: Obj, own: Obj, model: Obj, part: &str) -> Result<Target, String> {
    let bones = bone_names(r, renderer);
    let bind = bind_poses(r, own);
    if bones.is_empty() || bind.len() != bones.len() {
        return Err("the character's own mesh cannot be read".to_owned());
    }
    if part != BODY {
        let body = part_renderer(r, model, BODY).ok_or("the character has no body")?;
        let mesh = r.hold((r.f.mesh)(body, NONE));
        if !r.alive(mesh) {
            return Err("the character is still loading".to_owned());
        }
        let body = target_of_body(r, body, mesh, model)?;
        let to_model = fit::line_up(&body, &bones, &bind).ok_or("this part has no bone of the body")?;
        return Ok(Target { bones, bind, to_model });
    }
    target_of_body(r, renderer, own, model)
}

unsafe fn target_of_body(r: &mut Reader, renderer: Obj, own: Obj, model: Obj) -> Result<Target, String> {
    let bones = bone_names(r, renderer);
    let bind = bind_poses(r, own);
    let root = r.hold((r.f.transform)(model, NONE));
    let place = r.hold((r.f.transform)(renderer, NONE));
    if !r.alive(root) || !r.alive(place) {
        return Err("the character is gone".to_owned());
    }
    let to_model = skeleton::glb::mul(&r.matrix(r.f.world_to_local, root), &r.matrix(r.f.local_to_world, place));
    Ok(Target { bones, bind, to_model })
}

impl State {
    unsafe fn restore(&mut self, u: &Unity, r: &mut Reader) {
        for e in std::mem::take(&mut self.ears) {
            Self::take_ears(u, r, e);
        }
        for (renderer, own) in self.meshes.drain(..) {
            if let (Some(renderer), Some(mesh)) = (u.get(r, renderer), u.get(r, own)) {
                (u.set_mesh)(renderer, mesh, NONE);
            }
            u.free(renderer);
            u.free(own);
        }
        for (material, own) in self.materials.drain(..) {
            if let Some(m) = u.get(r, material) {
                for (slot, texture) in &own {
                    (u.set_texture)(m, *slot, u.get(r, *texture).unwrap_or(std::ptr::null_mut()), NONE);
                }
            }
            u.free(material);
            own.into_iter().for_each(|(_, h)| u.free(h));
        }
    }

    unsafe fn take_ears(u: &Unity, r: &mut Reader, e: EarsOn) {
        if let (Some(renderer), Some(ours), Ok(f)) = (u.get(r, e.renderer), u.get(r, e.material), &u.ears) {
            let mut all = objects(r.hold((u.get_materials)(renderer, NONE)));
            let before = all.len();
            all.retain(|m| m.is_null() || native(*m) != native(ours));
            if all.len() < before {
                (f.set_materials)(renderer, u.array(r, 8, &all), NONE);
            }
        }
        u.destroy(r, e.material);
        u.free(e.renderer);
        u.free(e.source);
        e.pictures.into_iter().for_each(|(_, h)| u.free(h));
    }

    unsafe fn give_ears(&mut self, u: &Unity, r: &mut Reader, renderer: Obj, place: usize) -> Result<(), String> {
        let f = u.ears.as_ref().map_err(Clone::clone)?;
        let mut all = objects(r.hold((u.get_materials)(renderer, NONE)));
        let source = all.first().copied().filter(|m| r.alive(*m)).ok_or("the hair has no material")?;
        let same = |h: u32, obj: Obj| u.get(r, h).is_some_and(|x| native(x) == native(obj));
        if let Some(i) = self.ears.iter().position(|e| same(e.renderer, renderer)) {
            let e = &self.ears[i];
            let there = all.get(place).is_some_and(|m| r.alive(*m) && same(e.material, *m));
            if there && same(e.source, source) {
                return Ok(());
            }
            let old = self.ears.swap_remove(i);
            Self::take_ears(u, r, old);
            all = objects(r.hold((u.get_materials)(renderer, NONE)));
        }
        let own = self.materials.iter().find(|(h, _)| u.get(r, *h).is_some_and(|x| native(x) == native(source)));
        let pictures: Vec<(i32, Obj)> =
            own.map(|(_, own)| own.iter().filter_map(|(slot, h)| Some((*slot, u.get(r, *h)?))).collect()).unwrap_or_default();
        let copy = u.copy_material(r, f, source);
        if !r.alive(copy) {
            return Err("no memory for a material".to_owned());
        }
        all.truncate(place);
        all.push(copy);
        (f.set_materials)(renderer, u.array(r, 8, &all), NONE);
        self.ears.push(EarsOn {
            renderer: (u.gc_weak)(renderer, false),
            source: u.keep(source),
            material: u.keep(copy),
            pictures: pictures.into_iter().map(|(slot, t)| (slot, u.keep(t))).collect(),
        });
        self.follow_hair(u, r);
        Ok(())
    }

    unsafe fn follow_hair(&self, u: &Unity, r: &mut Reader) {
        let Ok(f) = &u.ears else { return };
        for e in &self.ears {
            let (Some(source), Some(material)) = (u.get(r, e.source), u.get(r, e.material)) else { continue };
            let shader = r.hold((u.read.shader)(source, NONE));
            let now = r.hold((u.read.shader)(material, NONE));
            if r.alive(shader) && !(r.alive(now) && native(now) == native(shader)) {
                (f.set_shader)(material, shader, NONE);
            }
            (f.copy)(material, source, NONE);
            for (slot, own) in &e.pictures {
                if let Some(t) = u.get(r, *own) {
                    (u.set_texture)(material, *slot, t, NONE);
                }
            }
        }
    }

    unsafe fn drop_built(&mut self, u: &Unity, r: &Reader, skin: &Skin) {
        let (gone, stay) = std::mem::take(&mut self.built).into_iter().partition(|((outfit, ..), _)| skin.info.covers(outfit));
        self.built = stay;
        let gone: HashMap<_, _> = gone;
        gone.into_values().flatten().for_each(|b| u.discard(r, b));
        for bytes in skin.pictures() {
            if let Some(Ok(h)) = self.pictures.remove(&(bytes.as_ptr() as usize)) {
                u.destroy(r, h);
            }
        }
    }

    unsafe fn make_pictures(&mut self, u: &Unity, r: &mut Reader) {
        let Some(skin) = self.waiting.pop() else { return };
        let begin = std::time::Instant::now();
        for bytes in skin.pictures() {
            let _ = u.shared(r, &mut self.pictures, bytes);
        }
        let ms = begin.elapsed().as_secs_f64() * 1000.0;
        debug_log(&format!("[custom] {}: pictures made in {ms:.1} ms", skin.info.name));
    }

    unsafe fn change_skins(&mut self, u: &Unity, r: &mut Reader, skins: Vec<Arc<Skin>>) {
        self.restore(u, r);
        let is_in = |list: &[Arc<Skin>], skin: &Arc<Skin>| list.iter().any(|s| Arc::ptr_eq(s, skin));
        let before = std::mem::replace(&mut self.skins, skins);
        for skin in &before {
            if !is_in(&self.skins, skin) {
                self.drop_built(u, r, skin);
            }
        }
        self.waiting.retain(|s| is_in(&self.skins, s));
        self.waiting.extend(self.skins.iter().filter(|s| !is_in(&before, s)).cloned());
        self.seen.clear();
    }

    unsafe fn dress_new(&mut self, u: &Unity, r: &mut Reader) {
        let mut models = skeleton::characters(r);
        models.extend(skeleton::waiting(r));
        for model in models {
            let place = (model as usize, native(model));
            let tries = self.seen.entry(place).or_insert(0);
            if *tries >= TRIES {
                continue;
            }
            *tries += 1;
            let tries = *tries;
            let outfit = skeleton::character_name(r, model);
            let Some(skin) = self.skins.iter().find(|s| s.info.covers(&outfit)).cloned() else {
                if outfit != "unknown" {
                    self.seen.insert(place, TRIES);
                }
                continue;
            };
            let (begin, made) = (std::time::Instant::now(), self.built.len());
            if self.wear(u, r, &skin, &outfit, model).iter().any(|(_, line)| matches!(line, Line::Error(_))) {
                self.built.retain(|(who, ..), b| *who != outfit || b.is_ok());
                continue;
            }
            self.seen.insert(place, TRIES);
            if self.built.len() > made {
                let ms = begin.elapsed().as_secs_f64() * 1000.0;
                debug_log(&format!("[custom] {outfit}: made before drawing in {ms:.1} ms, look {tries}"));
            }
        }
    }

    unsafe fn forget_gone(&mut self, u: &Unity, r: &mut Reader) {
        let (here, gone) = std::mem::take(&mut self.ears).into_iter().partition(|e| u.get(r, e.renderer).is_some());
        self.ears = here;
        let gone: Vec<EarsOn> = gone;
        for e in gone {
            Self::take_ears(u, r, e);
        }
        self.meshes.retain(|(renderer, own)| {
            let here = u.get(r, *renderer).is_some();
            if !here {
                u.free(*renderer);
                u.free(*own);
            }
            here
        });
        self.materials.retain(|(material, own)| {
            let here = u.get(r, *material).is_some();
            if !here {
                u.free(*material);
                own.iter().for_each(|(_, h)| u.free(*h));
            }
            here
        });
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn prepare(
        &mut self,
        u: &Unity,
        r: &mut Reader,
        character: &str,
        other_outfit: bool,
        own_ears: bool,
        file: &PartFile,
        model: Obj,
    ) -> Result<(), String> {
        let spec = &SPECS[file.spec];
        let renderer = part_renderer(r, model, spec.mesh).ok_or("this character does not have this part")?;
        let now = r.hold((r.f.mesh)(renderer, NONE));
        let key = (character.to_owned(), file.spec, own_ears);
        let ready = match self.built.get(&key) {
            Some(Err(e)) => return Err(e.clone()),
            Some(Ok(b)) => b.mesh == 0 || u.get(r, b.mesh).is_some(),
            None => false,
        };
        if !ready {
            if !r.alive(now) {
                return Err("the character is still loading".to_owned());
            }
            let built = u.build(r, &mut self.pictures, &format!("{character} {}", spec.mesh), other_outfit, own_ears, file, renderer, now, model);
            let failed = built.as_ref().err().cloned();
            if let Some(Ok(old)) = self.built.insert(key.clone(), built) {
                u.discard(r, old);
            }
            if let Some(e) = failed {
                return Err(e);
            }
        }
        if let Some(Ok(b)) = self.built.get(&key).filter(|_| r.alive(now)) {
            let shown = u.get(r, b.mesh).is_some_and(|m| native(now) == native(m));
            if b.mesh != 0 && !shown && bone_names(r, renderer) != b.bones {
                return Err("this character's bones are in another order here".to_owned());
            }
        }
        Ok(())
    }

    unsafe fn show(
        &mut self,
        u: &Unity,
        r: &mut Reader,
        character: &str,
        own_ears: bool,
        file: &PartFile,
        model: Obj,
    ) -> Result<Vec<String>, String> {
        let spec = &SPECS[file.spec];
        let renderer = part_renderer(r, model, spec.mesh).ok_or("this character does not have this part")?;
        let now = r.hold((r.f.mesh)(renderer, NONE));
        let built = match self.built.get(&(character.to_owned(), file.spec, own_ears)) {
            Some(Ok(b)) => b,
            Some(Err(e)) => return Err(e.clone()),
            None => return Err("the mesh was lost".to_owned()),
        };

        if built.mesh != 0 {
            let mesh = u.get(r, built.mesh).ok_or("the mesh was lost")?;
            let shown = r.alive(now) && native(now) == native(mesh);
            let known = self.meshes.iter().any(|(h, _)| u.get(r, *h).is_some_and(|x| native(x) == native(renderer)));
            if !known {
                let own = if shown || !r.alive(now) { u.get(r, built.own).unwrap_or(std::ptr::null_mut()) } else { now };
                self.meshes.push(((u.gc_weak)(renderer, false), u.keep(own)));
            }
            if !shown {
                (u.set_mesh)(renderer, mesh, NONE);
            }
        }

        let materials = u.materials(r, renderer, spec);
        for ((_, material), pictures) in materials.into_iter().zip(&built.pictures) {
            if !r.alive(material) || pictures.is_empty() {
                continue;
            }
            let known = self.materials.iter().any(|(h, _)| u.get(r, *h).is_some_and(|x| native(x) == native(material)));
            let mut own = Vec::new();
            for (slot, ours, theirs) in pictures {
                let Some(wanted) = u.get(r, *ours) else { continue };
                let current = r.hold((u.get_texture)(material, *slot, NONE));
                let shown = r.alive(current) && native(current) == native(wanted);
                if !known {
                    let before = if shown { u.get(r, *theirs).unwrap_or(std::ptr::null_mut()) } else { current };
                    own.push((*slot, u.keep(before)));
                }
                if !shown {
                    (u.set_texture)(material, *slot, wanted, NONE);
                }
            }
            if !known {
                self.materials.push((u.keep(material), own));
            }
        }
        let (mut notes, ears) = (built.notes.clone(), built.ears);
        if let Some(place) = ears {
            if let Err(e) = self.give_ears(u, r, renderer, place) {
                notes.push(format!("the character's own ears cannot be shown: {e}"));
            }
        }
        Ok(notes)
    }
}

impl State {
    unsafe fn wear(&mut self, u: &Unity, r: &mut Reader, skin: &Skin, outfit: &str, model: Obj) -> Vec<(&'static str, Line)> {
        let part = |f: &PartFile| SPECS[f.spec].mesh;
        let other = outfit != skin.info.character;
        let worn = skin.worn();
        let own_ears = |f: &PartFile| skin.own_ears() && matches!(part(f), FACE | HAIR);
        if worn.is_empty() {
            return vec![("", Line::Waiting("every part is off".to_owned()))];
        }
        let parts: Vec<&PartFile> =
            worn.into_iter().filter(|f| !(other && f.hidden && part_renderer(r, model, part(f)).is_none())).collect();
        let mut wrong = Vec::new();
        for file in &parts {
            if let Err(e) = self.prepare(u, r, outfit, other, own_ears(file), file, model) {
                wrong.push((part(file), Line::Error(e)));
            }
        }
        if !wrong.is_empty() {
            return wrong;
        }
        let mut lines = Vec::new();
        for file in &parts {
            lines.push((part(file), match self.show(u, r, outfit, own_ears(file), file, model) {
                Ok(_) if file.hidden => Line::Shown("hidden".to_owned()),
                Ok(notes) if notes.is_empty() => Line::Shown("shown".to_owned()),
                Ok(notes) => Line::Shown(format!("shown. Note: {}", notes.join(". "))),
                Err(e) => Line::Error(e),
            }));
        }
        lines
    }

}

unsafe fn learn_names(api: &Api, keys: &[String]) {
    let mut guard = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let names = guard.get_or_insert_default();
    let mut missing: Vec<(i64, i64)> =
        keys.iter().filter_map(|k| numbers(k)).flatten().filter(|n| !names.contains_key(n)).collect();
    missing.sort_unstable();
    missing.dedup();
    if missing.is_empty() {
        return;
    }
    let wanted: Vec<String> = missing.iter().map(|(kind, n)| format!("(id = {kind} AND \"index\" = {n})")).collect();
    let sql = format!("SELECT id, \"index\", text FROM text_data WHERE {}", wanted.join(" OR "));
    let Ok(rows) = master_rows(api, &sql, &[Col::Int, Col::Int, Col::Text]) else { return };
    names.extend(missing.into_iter().map(|n| (n, None)));
    for row in rows {
        if let (Some(kind), Some(n), Some(text)) = (row[0].as_i64(), row[1].as_i64(), row[2].as_str()) {
            names.insert((kind, n), Some(text.replace(['\n', '\r'], " ")).filter(|t| !t.trim().is_empty()));
        }
    }
}

pub(crate) fn label(key: &str) -> (Option<String>, Option<String>) {
    let guard = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let name = |n: &(i64, i64)| guard.as_ref()?.get(n)?.clone();
    numbers(key).map_or((None, None), |[who, dress]| (name(&who), name(&dress)))
}

pub(super) unsafe fn subject_on_main(r: &Reader) -> Result<(String, Obj), String> {
    let (key, model) = skeleton::followed(r)?;
    if skins().iter().any(|s| s.info.covers(&key)) {
        return Err("Unload the skin of this character first: the tools need its own look.".to_owned());
    }
    if SHOWN.load(Ordering::Relaxed) != VERSION.load(Ordering::Relaxed) {
        return Err("The character is getting its own look back.".to_owned());
    }
    Ok((key, model))
}

fn numbers(key: &str) -> Option<[(i64, i64); 2]> {
    let (who, dress) = key.strip_prefix("chr")?.split_once("_dress")?;
    let dress = dress.trim_end_matches("_mini");
    Some([(TEXT_CHARACTER, who.split('_').next()?.parse().ok()?), (TEXT_DRESS, dress.parse().ok()?)])
}

/// The 500 ms round: applies changed skins and switches, forgets characters that left, dresses the
/// ones on screen and publishes their status. The old look is given back and the new one put on in
/// the same frame, so the original model never shows in between.
pub(super) unsafe fn tick_on_main() {
    let on = ENABLED.load(Ordering::Relaxed);
    let watched = now_millis().saturating_sub(WATCHED_MS.load(Ordering::Relaxed)) <= WATCHED_FOR_MS;
    if !on && !watched && !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let api = crate::telemetry::API;
    let Some(api) = api.as_ref() else { return };
    let (version, skins) = {
        let s = SKINS.lock().unwrap_or_else(|e| e.into_inner());
        (s.version, s.list.clone())
    };
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() && crate::screen::scene_view_ids().is_none() {
        return;
    }
    if on {
        super::free_camera::need_hook();
    }
    let mut st = guard.take().unwrap_or_else(|| State {
        unity: Err(String::new()),
        version: 0,
        look: 0,
        skins: Vec::new(),
        pictures: HashMap::new(),
        waiting: Vec::new(),
        seen: HashMap::new(),
        frame: -1,
        built: HashMap::new(),
        ears: Vec::new(),
        meshes: Vec::new(),
        materials: Vec::new(),
    });
    if st.unity.is_err() {
        st.unity = resolve(api);
    }
    let unity = std::mem::replace(&mut st.unity, Err(String::new()));
    let mut lines: Vec<Status> = Vec::new();
    match &unity {
        Err(e) => {
            let line = Line::Error(format!("Not available in this game version: {e}"));
            lines.push(Status { character: String::new(), outfit: String::new(), part: "", line });
        }
        Ok(u) => {
            let mut r = Reader::new(&u.read);
            if st.version != version {
                st.change_skins(u, &mut r, skins.clone());
                st.version = version;
                SHOWN.store(version, Ordering::Relaxed);
            }
            st.make_pictures(u, &mut r);
            let look = LOOK.load(Ordering::Acquire);
            if st.look != look {
                st.restore(u, &mut r);
                st.look = look;
            }
            st.forget_gone(u, &mut r);
            st.seen.retain(|(model, own), tries| {
                *tries >= TRIES && skeleton::characters(&r).iter().any(|m| (*m as usize, native(*m)) == (*model, *own))
            });
            let models: Vec<(String, Obj)> =
                skeleton::characters(&r).into_iter().map(|m| (skeleton::character_name(&r, m), m)).collect();
            if watched {
                let subject = subject_on_main(&r).map(|(key, _)| key);
                let mut keys = library::characters();
                keys.extend(subject.iter().cloned());
                learn_names(api, &keys);
                *SUBJECT.lock().unwrap_or_else(|e| e.into_inner()) = subject;
            }
            for skin in &skins {
                let mut found = std::collections::BTreeMap::new();
                for (outfit, model) in models.iter().filter(|(name, _)| skin.info.covers(name)) {
                    found.insert(outfit.clone(), st.wear(u, &mut r, skin, outfit, *model));
                }
                if found.is_empty() {
                    found.insert(String::new(), vec![("", Line::Waiting("not on this screen".to_owned()))]);
                }
                for (outfit, parts) in found {
                    let status = |(part, line)| Status { character: skin.info.character.clone(), outfit: outfit.clone(), part, line };
                    lines.extend(parts.into_iter().map(status));
                }
            }
        }
    }
    st.unity = unity;
    ACTIVE.store(on || !st.meshes.is_empty() || !st.materials.is_empty() || !st.built.is_empty(), Ordering::Relaxed);
    *guard = Some(st);
    drop(guard);
    let mut status = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    if *status != lines {
        for s in &lines {
            debug_log(&format!("[custom] {} on {} {}: {:?}", s.character, s.outfit, s.part, s.line));
        }
        *status = lines;
    }
}

pub(super) unsafe fn before_draw() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let Ok(mut guard) = STATE.try_lock() else { return };
    let ready = |st: &mut State| {
        let Some(frame) = st.unity.as_ref().ok().and_then(|u| u.frame) else { return false };
        let now = frame(NONE);
        let same = st.version == VERSION.load(Ordering::Relaxed) && st.look == LOOK.load(Ordering::Relaxed);
        same && std::mem::replace(&mut st.frame, now) != now
    };
    if !guard.as_mut().is_some_and(ready) {
        return;
    }
    let Some(mut st) = guard.take() else { return };
    let unity = std::mem::replace(&mut st.unity, Err(String::new()));
    if let Ok(u) = &unity {
        let mut r = Reader::new(&u.read);
        st.dress_new(u, &mut r);
        st.follow_hair(u, &mut r);
    }
    st.unity = unity;
    *guard = Some(st);
}

pub(crate) fn active() -> bool {
    ENABLED.load(Ordering::Relaxed) || ACTIVE.load(Ordering::Relaxed)
}

pub(crate) fn watch() {
    WATCHED_MS.store(now_millis(), Ordering::Relaxed);
    super::watch();
}

pub(crate) fn subject() -> Result<String, String> {
    SUBJECT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(crate) fn status() -> Vec<Status> {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn skins() -> Vec<Arc<Skin>> {
    SKINS.lock().unwrap_or_else(|e| e.into_inner()).list.clone()
}

fn look_changed() {
    LOOK.fetch_add(1, Ordering::Release);
    super::wake();
}

fn set_skins(list: Vec<Arc<Skin>>) {
    let mut s = SKINS.lock().unwrap_or_else(|e| e.into_inner());
    if s.list.len() == list.len() && s.list.iter().zip(&list).all(|(a, b)| Arc::ptr_eq(a, b)) {
        return;
    }
    s.list = list;
    s.version += 1;
    VERSION.store(s.version, Ordering::Relaxed);
    ENABLED.store(!s.list.is_empty(), Ordering::Relaxed);
    drop(s);
    super::wake();
}
