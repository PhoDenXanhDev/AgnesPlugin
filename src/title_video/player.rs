use std::ffi::{c_char, c_void, CString};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::{set_status, Status};
use crate::runtime::run_on_main;
use crate::telemetry::{debug_log, il2cpp_lookup, read_il2cpp_string, resolve_class, Api, API};

const CORE: [&str; 2] = ["UnityEngine.CoreModule.dll", "UnityEngine.CoreModule"];
const UI: [&str; 2] = ["UnityEngine.UI.dll", "UnityEngine.UI"];
const VIDEO: [&str; 2] = ["UnityEngine.VideoModule.dll", "UnityEngine.VideoModule"];
const AUDIO: [&str; 2] = ["UnityEngine.AudioModule.dll", "UnityEngine.AudioModule"];
// CanvasRenderer lives in UIModule in current builds; CoreModule kept as fallback.
const CANVAS: [&str; 4] = ["UnityEngine.UIModule.dll", "UnityEngine.UIModule", "UnityEngine.CoreModule.dll", "UnityEngine.CoreModule"];
const NONE: *const c_void = std::ptr::null();

const SOURCE_URL: i32 = 1;
const RENDER_API_ONLY: i32 = 4;
const AUDIO_DIRECT: i32 = 2; // VideoAudioOutputMode.Direct: straight to the device, no AudioSource needed.

const SOON: Duration = Duration::from_millis(100);
const LATER: Duration = Duration::from_secs(1);
const MAX_TRIES: u32 = 100;

type Obj = *mut c_void;
type NewHandle = unsafe extern "C" fn(Obj, bool) -> u32;
type HandleTarget = unsafe extern "C" fn(u32) -> Obj;
type HandleFree = unsafe extern "C" fn(u32);
type FromPtr = unsafe extern "C" fn(Obj) -> Obj;
type FieldFromName = unsafe extern "C" fn(Obj, *const c_char) -> Obj;
type FieldOffset = unsafe extern "C" fn(Obj) -> usize;
type Get<T> = unsafe extern "C" fn(Obj, *const c_void) -> T;
type Set<T> = unsafe extern "C" fn(Obj, T, *const c_void);
type SetParent = unsafe extern "C" fn(Obj, Obj, bool, *const c_void);
type AddComponent = unsafe extern "C" fn(Obj, Obj, *const c_void) -> Obj;
type ErrorFn = unsafe extern "C" fn(Obj, Obj, *const c_void);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rect {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
}

struct Fns {
    api: Api,
    object_new: FromPtr,
    handle_new: NewHandle,
    handle_weak: NewHandle,
    handle_target: HandleTarget,
    handle_free: HandleFree,
    class_of: FromPtr,
    field: FieldFromName,
    offset: FieldOffset,
    game_object: usize,
    components: [usize; 5],
    new_game_object: Set<Obj>,
    add_component: AddComponent,
    alive: Get<bool>,
    destroy: Get<()>,
    active: Get<bool>,
    get_layer: Get<i32>,
    set_layer: Set<i32>,
    object_of: Get<Obj>,
    transform_of: Get<Obj>,
    set_parent: SetParent,
    rect: Set<*mut Rect>,
    set_anchor_min: Set<*const [f32; 2]>,
    set_anchor_max: Set<*const [f32; 2]>,
    set_position: Set<*const [f32; 2]>,
    set_size: Set<*const [f32; 2]>,
    set_enabled: Set<bool>,
    set_raycast: Set<bool>,
    set_texture: Set<Obj>,
    set_uv: Set<Rect>,
    video: VideoFns,
}

struct VideoFns {
    set_source: Set<i32>,
    set_url: Set<Obj>,
    set_looping: Set<bool>,
    set_render_mode: Set<i32>,
    set_audio_mode: Set<i32>,
    play: Get<()>,
    texture: Get<Obj>,
    frame: Get<i64>,
    width: Get<u32>,
    height: Get<u32>,
    length: Get<f64>,
}

struct Layer {
    generation: u32,
    object: u32,
    image: u32,
    video: u32,
    started: bool,
    visible: bool,
    tries: u32,
}

static FNS: OnceLock<Result<Fns, String>> = OnceLock::new();
static PLAYER: AtomicU32 = AtomicU32::new(0);
static GENERATION: AtomicU32 = AtomicU32::new(0);
static WAIT_POLLS: AtomicU32 = AtomicU32::new(0);
static LAYER: Mutex<Option<Layer>> = Mutex::new(None);
static VIDEO_ERROR: Mutex<Option<String>> = Mutex::new(None);
static ORIG_ERROR: AtomicUsize = AtomicUsize::new(0);

/// The part of the video that fills the box without stretching, as texture coordinates.
pub(super) fn cover(shown: Rect, width: u32, height: u32) -> Rect {
    let whole = Rect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 };
    if shown.width <= 0.0 || shown.height <= 0.0 || width == 0 || height == 0 {
        return whole;
    }
    let ratio = (shown.width / shown.height) / (width as f32 / height as f32);
    if ratio < 1.0 {
        Rect { x: (1.0 - ratio) / 2.0, width: ratio, ..whole }
    } else {
        Rect { y: (1.0 - 1.0 / ratio) / 2.0, height: 1.0 / ratio, ..whole }
    }
}

unsafe fn resolve(api: &Api) -> Result<Fns, String> {
    let class = |images: &[&str], ns: &str, name: &str| {
        images.iter().find_map(|i| resolve_class(api, i, ns, name)).ok_or_else(|| format!("{name} not found"))
    };
    let core = |name: &str| class(&CORE, "UnityEngine", name);
    let method = |class: Obj, name: &str, args: i32| {
        let name_c = CString::new(name).map_err(|e| e.to_string())?;
        let p = (api.il2cpp_get_method_addr)(class, name_c.as_ptr(), args) as usize;
        if p == 0 { Err(format!("{name} not found")) } else { Ok(p) }
    };
    let sym = |name: &str| {
        let p = il2cpp_lookup(api, name) as usize;
        if p == 0 { Err(format!("{name} not found")) } else { Ok(p) }
    };
    let engine: unsafe extern "C" fn(*const c_char) -> Obj = std::mem::transmute(sym("il2cpp_resolve_icall")?);
    let icall = |name: &str| {
        let full = CString::new(format!("UnityEngine.Video.VideoPlayer::{name}")).map_err(|e| e.to_string())?;
        let p = engine(full.as_ptr()) as usize;
        if p == 0 { Err(format!("VideoPlayer.{name} not found")) } else { Ok(p) }
    };
    macro_rules! f {
        ($e:expr) => {
            std::mem::transmute::<usize, _>($e?)
        };
    }
    let (object, component, game_object) = (core("Object")?, core("Component")?, core("GameObject")?);
    let (transform, rect) = (core("Transform")?, core("RectTransform")?);
    let raw_image = class(&UI, "UnityEngine.UI", "RawImage")?;
    let video = class(&VIDEO, "UnityEngine.Video", "VideoPlayer")?;
    if let Ok(addr) = method(video, "InvokeErrorReceivedCallback_Internal", 2) {
        let interceptor = (api.hachimi_get_interceptor)((api.hachimi_instance)());
        let orig = (api.interceptor_hook)(interceptor, addr as Obj, video_error as Obj);
        ORIG_ERROR.store(orig as usize, Ordering::Release);
    }
    Ok(Fns {
        api: *api,
        object_new: f!(sym("il2cpp_object_new")),
        handle_new: f!(sym("il2cpp_gchandle_new")),
        handle_weak: f!(sym("il2cpp_gchandle_new_weakref")),
        handle_target: f!(sym("il2cpp_gchandle_get_target")),
        handle_free: f!(sym("il2cpp_gchandle_free")),
        class_of: f!(sym("il2cpp_object_get_class")),
        field: f!(sym("il2cpp_class_get_field_from_name")),
        offset: f!(sym("il2cpp_field_get_offset")),
        game_object: game_object as usize,
        components: {
            let type_of: FromPtr = f!(sym("il2cpp_class_get_type"));
            let object_of: FromPtr = f!(sym("il2cpp_type_get_object"));
            let keep: NewHandle = f!(sym("il2cpp_gchandle_new"));
            let mut types = [0; 5];
            for (slot, class) in types.iter_mut().zip([rect, class(&CANVAS, "UnityEngine", "CanvasRenderer")?, raw_image, video, class(&AUDIO, "UnityEngine", "AudioSource")?]) {
                let kind = object_of(type_of(class));
                if kind.is_null() {
                    return Err("a component type is missing".to_owned());
                }
                keep(kind, true);
                *slot = kind as usize;
            }
            types
        },
        new_game_object: f!(method(game_object, ".ctor", 1)),
        add_component: f!(method(game_object, "Internal_AddComponentWithType", 1)),
        alive: f!(method(object, "op_Implicit", 1)),
        destroy: f!(method(object, "Destroy", 1)),
        active: f!(method(game_object, "get_activeInHierarchy", 0)),
        get_layer: f!(method(game_object, "get_layer", 0)),
        set_layer: f!(method(game_object, "set_layer", 1)),
        object_of: f!(method(component, "get_gameObject", 0)),
        transform_of: f!(method(component, "get_transform", 0)),
        set_parent: f!(method(transform, "SetParent", 2)),
        rect: f!(method(rect, "get_rect_Injected", 1)),
        set_anchor_min: f!(method(rect, "set_anchorMin_Injected", 1)),
        set_anchor_max: f!(method(rect, "set_anchorMax_Injected", 1)),
        set_position: f!(method(rect, "set_anchoredPosition_Injected", 1)),
        set_size: f!(method(rect, "set_sizeDelta_Injected", 1)),
        set_enabled: f!(method(core("Behaviour")?, "set_enabled", 1)),
        set_raycast: f!(method(class(&UI, "UnityEngine.UI", "Graphic")?, "set_raycastTarget", 1)),
        set_texture: f!(method(raw_image, "set_texture", 1)),
        set_uv: f!(method(raw_image, "set_uvRect", 1)),
        video: VideoFns {
            set_source: f!(icall("set_source")),
            set_url: f!(icall("set_url")),
            set_looping: f!(icall("set_isLooping")),
            set_render_mode: f!(icall("set_renderMode")),
            set_audio_mode: f!(icall("set_audioOutputMode")),
            play: f!(icall("Play")),
            texture: f!(icall("get_texture")),
            frame: f!(icall("get_frame")),
            width: f!(icall("get_width")),
            height: f!(icall("get_height")),
            length: f!(icall("get_length")),
        },
    })
}

unsafe extern "C" fn video_error(source: Obj, message: Obj, method: *const c_void) {
    let text = std::panic::catch_unwind(|| read_il2cpp_string(message)).unwrap_or_default();
    debug_log(&format!("[title] Unity: {text}"));
    *VIDEO_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    let orig = ORIG_ERROR.load(Ordering::Acquire);
    if orig != 0 {
        std::mem::transmute::<usize, ErrorFn>(orig)(source, message, method);
    }
}

impl Fns {
    unsafe fn target(&self, handle: u32) -> Option<Obj> {
        let object = if handle == 0 { return None } else { (self.handle_target)(handle) };
        (!object.is_null() && (self.alive)(object, NONE)).then_some(object)
    }

    unsafe fn text(&self, text: &str) -> Result<Obj, String> {
        let text = CString::new(text).map_err(|e| e.to_string())?;
        Ok((self.api.il2cpp_string_new)(text.as_ptr()))
    }

    unsafe fn picture_of(&self, player: Obj) -> Option<Obj> {
        [c"targeRawImage", c"defaultTargeTrawImage"].iter().find_map(|name| {
            let field = (self.field)((self.class_of)(player), name.as_ptr());
            if field.is_null() {
                return None;
            }
            let picture = *((player as *const u8).add((self.offset)(field)) as *const Obj);
            (!picture.is_null() && (self.alive)(picture, NONE)).then_some(picture)
        })
    }

    unsafe fn build(&self, picture: Obj, file: &str, generation: u32) -> Result<Layer, String> {
        let object = (self.object_new)(self.game_object as Obj);
        if object.is_null() {
            return Err("The video layer cannot be made.".to_owned());
        }
        let mut layer = Layer {
            generation,
            object: (self.handle_new)(object, false),
            image: 0,
            video: 0,
            started: false,
            visible: false,
            tries: 0,
        };
        let made = self.fill(object, picture, file, &mut layer);
        if let Err(e) = made {
            self.remove(layer);
            return Err(e);
        }
        Ok(layer)
    }

    unsafe fn fill(&self, object: Obj, picture: Obj, file: &str, layer: &mut Layer) -> Result<(), String> {
        (self.new_game_object)(object, self.text("AgnesTitleVideo")?, NONE);
        let mut parts = [std::ptr::null_mut(); 5];
        for (part, kind) in parts.iter_mut().zip(self.components) {
            *part = (self.add_component)(object, kind as Obj, NONE);
            if part.is_null() {
                return Err("The video layer cannot be made.".to_owned());
            }
        }
        let [place, _, image, video, _] = parts;
        layer.image = (self.handle_new)(image, false);
        layer.video = (self.handle_new)(video, false);
        (self.set_enabled)(image, false, NONE);
        (self.set_raycast)(image, false, NONE);
        (self.set_layer)(object, (self.get_layer)((self.object_of)(picture, NONE), NONE), NONE);
        (self.set_parent)(place, (self.transform_of)(picture, NONE), false, NONE);
        (self.set_anchor_min)(place, &[0.0, 0.0], NONE);
        (self.set_anchor_max)(place, &[1.0, 1.0], NONE);
        (self.set_position)(place, &[0.0, 0.0], NONE);
        (self.set_size)(place, &[0.0, 0.0], NONE);
        let v = &self.video;
        (v.set_source)(video, SOURCE_URL, NONE);
        (v.set_render_mode)(video, RENDER_API_ONLY, NONE);
        (v.set_audio_mode)(video, AUDIO_DIRECT, NONE);
        (v.set_looping)(video, true, NONE);
        (v.set_url)(video, self.text(file)?, NONE);
        Ok(())
    }

    unsafe fn remove(&self, layer: Layer) {
        if let Some(object) = self.target(layer.object) {
            (self.destroy)(object, NONE);
        }
        for handle in [layer.object, layer.image, layer.video] {
            if handle != 0 {
                (self.handle_free)(handle);
            }
        }
    }

    /// One turn of a layer on the main thread: starts the video once the title is on screen, shows
    /// the layer at the first frame, then keeps it fitted. None means that the title is gone.
    unsafe fn turn(&self, layer: &mut Layer) -> Result<Option<Duration>, String> {
        let (Some(object), Some(image), Some(video)) =
            (self.target(layer.object), self.target(layer.image), self.target(layer.video))
        else {
            return Ok(None);
        };
        if !(self.active)(object, NONE) {
            return Ok(Some(SOON));
        }
        let v = &self.video;
        if !layer.started {
            *VIDEO_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = None;
            (v.play)(video, NONE);
            layer.started = true;
        }
        if let Some(e) = VIDEO_ERROR.lock().unwrap_or_else(|e| e.into_inner()).take() {
            return Err(format!("This video cannot be played: {e}"));
        }
        let texture = (v.texture)(video, NONE);
        if texture.is_null() || (!layer.visible && (v.frame)(video, NONE) < 0) {
            layer.tries += 1;
            return if layer.tries < MAX_TRIES { Ok(Some(SOON)) } else { Err("This video does not start.".to_owned()) };
        }
        let (width, height) = ((v.width)(video, NONE), (v.height)(video, NONE));
        let mut shown = Rect::default();
        (self.rect)((self.transform_of)(image, NONE), &mut shown, NONE);
        (self.set_texture)(image, texture, NONE);
        (self.set_uv)(image, cover(shown, width, height), NONE);
        if !layer.visible {
            (self.set_enabled)(image, true, NONE);
            layer.visible = true;
            let text = format!("{width} x {height}, {:.0} s", (v.length)(video, NONE));
            debug_log(&format!("[title] playing {text} in a {:.0} x {:.0} box", shown.width, shown.height));
            set_status(Status::Playing(text));
        }
        Ok(Some(LATER))
    }
}

unsafe fn fns() -> Result<&'static Fns, String> {
    let api = API.ok_or("The plugin is not ready.")?;
    FNS.get_or_init(|| resolve(&api)).as_ref().map_err(|e| format!("Not available in this game build ({e})."))
}

/// True while the intro voice is still playing: the custom video waits for the title BGM.
fn wait_for_voice() -> bool {
    if super::TITLE_REACHED.load(Ordering::Acquire) {
        debug_log("[title] intro voice done, title BGM playing");
        return false;
    }
    if super::voice_lead_done() {
        debug_log("[title] intro voice running, video starts ~1s early");
        return false;
    }
    if WAIT_POLLS.fetch_add(1, Ordering::Relaxed) >= 100 {
        debug_log("[title] intro voice still playing, video starts anyway");
        return false;
    }
    true
}

unsafe fn step(generation: u32, file: Option<&str>) -> Result<Option<Duration>, String> {
    let f = fns()?;
    let mut slot = LAYER.lock().unwrap_or_else(|e| e.into_inner());
    let current = GENERATION.load(Ordering::Acquire);
    if let Some(old) = slot.take_if(|l| l.generation != current) {
        f.remove(old);
    }
    let Some(file) = file.filter(|_| generation == current) else { return Ok(None) };
    if slot.is_none() {
        let Some(player) = f.target(PLAYER.load(Ordering::Acquire)) else { return Ok(None) };
        if wait_for_voice() {
            return Ok(Some(SOON));
        }
        let Some(picture) = f.picture_of(player) else { return Ok(Some(SOON)) };
        *slot = Some(f.build(picture, file, generation)?);
    }
    let result = slot.as_mut().map_or(Ok(None), |layer| f.turn(layer));
    if !matches!(result, Ok(Some(_))) {
        if let Some(old) = slot.take() {
            f.remove(old);
        }
    }
    result
}

/// Remembers the player of the title screen. Called on the main thread.
pub(super) unsafe fn opened(player: Obj) -> Result<(), String> {
    let f = fns()?;
    let old = PLAYER.swap((f.handle_weak)(player, false), Ordering::AcqRel);
    if old != 0 {
        (f.handle_free)(old);
    }
    Ok(())
}

pub(super) fn restart(file: Option<String>) {
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    WAIT_POLLS.store(0, Ordering::Relaxed);
    super::TITLE_REACHED.store(false, Ordering::Relaxed);
    *super::VOICE_FIRED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    set_status(Status::Idle);
    if PLAYER.load(Ordering::Acquire) == 0 {
        return;
    }
    let spawned = std::thread::Builder::new().name("agnes-title-video".into()).spawn(move || {
        if let Some(file) = &file {
            debug_log(&format!("[title] title screen open, video {}", super::file_name(Path::new(file))));
        }
        let current = || GENERATION.load(Ordering::Acquire) == generation;
        while current() {
            let playing = file.clone();
            let wait = match run_on_main(move || unsafe { step(generation, playing.as_deref()) }, 10_000) {
                Ok(Ok(Some(wait))) => wait,
                Ok(Ok(None)) => {
                    if current() && file.is_some() {
                        set_status(Status::Idle);
                    }
                    return;
                }
                Ok(Err(e)) => {
                    debug_log(&format!("[title] {e}"));
                    if current() {
                        set_status(Status::Failed(e));
                    }
                    return;
                }
                Err(_) if crate::runtime::is_shutting_down() => return,
                Err(_) => LATER,
            };
            std::thread::sleep(wait);
        }
    });
    if spawned.is_err() {
        set_status(Status::Failed("The video cannot be started.".to_owned()));
    }
}
