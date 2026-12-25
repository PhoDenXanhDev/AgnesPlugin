use std::ffi::{c_char, c_uint, c_void};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use glow::HasContext;

use super::interceptor::INTERCEPTOR;
use crate::telemetry::debug_log;
use crate::touch_overlay;

type EglBoolean = c_uint;
type EglDisplay = *mut c_void;
type EglSurface = *mut c_void;
type EglContext = *mut c_void;
type EglInt = i32;

const EGL_WIDTH: EglInt = 0x3057;
const EGL_HEIGHT: EglInt = 0x3056;

type SwapBuffersFn = unsafe extern "C" fn(EglDisplay, EglSurface) -> EglBoolean;
type QuerySurfaceFn = unsafe extern "C" fn(EglDisplay, EglSurface, EglInt, *mut EglInt) -> EglBoolean;
type GetProcAddressFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GetCurrentContextFn = unsafe extern "C" fn() -> EglContext;

static SWAP_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static QUERY_SURFACE: AtomicUsize = AtomicUsize::new(0);
static GET_PROC_ADDRESS: AtomicUsize = AtomicUsize::new(0);
static GET_CURRENT_CONTEXT: AtomicUsize = AtomicUsize::new(0);
static BROKEN: AtomicBool = AtomicBool::new(false);
static PAINTER: Mutex<Option<Painter>> = Mutex::new(None);

struct Painter {
    context: usize,
    painter: egui_glow::Painter,
    last: Option<(f32, Vec<egui::ClippedPrimitive>)>,
}

unsafe impl Send for Painter {}

unsafe extern "C" fn swap_buffers_hook(display: EglDisplay, surface: EglSurface) -> EglBoolean {
    let mut original = SWAP_ORIGINAL.load(Ordering::Acquire);
    if original == 0 {
        original = INTERCEPTOR.original(swap_buffers_hook as usize);
    }
    let original: SwapBuffersFn = std::mem::transmute(original);
    if !BROKEN.load(Ordering::Relaxed) {
        let drawn = std::panic::catch_unwind(|| draw(display, surface));
        let error = match drawn {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e),
            Err(_) => Some("panic while drawing".to_owned()),
        };
        if let Some(e) = error {
            BROKEN.store(true, Ordering::Relaxed);
            debug_log(&format!("[overlay] {e}: the overlay is off until the game restarts"));
        }
    }
    if let Some(visible) = touch_overlay::take_keyboard_request() {
        super::keyboard::set_visible(visible);
    }
    original(display, surface)
}

unsafe fn draw(display: EglDisplay, surface: EglSurface) -> Result<(), String> {
    let query: QuerySurfaceFn = std::mem::transmute(QUERY_SURFACE.load(Ordering::Relaxed));
    let (mut width, mut height) = (0, 0);
    query(display, surface, EGL_WIDTH, &mut width);
    query(display, surface, EGL_HEIGHT, &mut height);
    if width <= 0 || height <= 0 {
        return Ok(());
    }
    let current: GetCurrentContextFn = std::mem::transmute(GET_CURRENT_CONTEXT.load(Ordering::Relaxed));
    let context = current() as usize;
    if context == 0 {
        return Ok(());
    }

    let mut guard = PAINTER.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().map(|p| p.context) != Some(context) {
        if let Some(old) = guard.take() {
            std::mem::forget(old.painter);
        }
        touch_overlay::reset_context();
        let get_proc: GetProcAddressFn = std::mem::transmute(GET_PROC_ADDRESS.load(Ordering::Relaxed));
        let gl = glow::Context::from_loader_function_cstr(|name| get_proc(name.as_ptr()));
        let painter = egui_glow::Painter::new(Arc::new(gl), "", None, false)
            .map_err(|e| format!("egui painter: {e}"))?;
        debug_log(&format!("[overlay] painter ready ({width} x {height})"));
        *guard = Some(Painter { context, painter, last: None });
    }
    let Painter { painter, last, .. } = guard.as_mut().expect("painter was just set");

    touch_overlay::poll_hold(Instant::now());
    let size = [width as u32, height as u32];
    let gl = painter.gl().clone();
    if let Some((ppp, primitives)) = last.as_ref().filter(|_| touch_overlay::unchanged(size[0], size[1])) {
        if primitives.is_empty() {
            return Ok(());
        }
        let saved = GlState::save(&gl);
        painter.paint_primitives(size, *ppp, primitives);
        saved.restore(&gl);
        return Ok(());
    }

    let (ctx, output) = touch_overlay::frame(size[0], size[1], Instant::now());
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
    let saved = GlState::save(&gl);
    painter.paint_and_update_textures(size, output.pixels_per_point, &primitives, &output.textures_delta);
    saved.restore(&gl);
    *last = output.textures_delta.free.is_empty().then_some((output.pixels_per_point, primitives));
    Ok(())
}

fn binding<T>(gl: &glow::Context, parameter: u32, wrap: fn(NonZeroU32) -> T) -> Option<T> {
    NonZeroU32::new(unsafe { gl.get_parameter_i32(parameter) } as u32).map(wrap)
}

struct GlState {
    vbo: Option<glow::NativeBuffer>,
    vao: Option<glow::NativeVertexArray>,
    program: Option<glow::NativeProgram>,
    texture: Option<glow::NativeTexture>,
    active_texture: u32,
    scissor_test: bool,
    cull_face: bool,
    depth_test: bool,
    blend: bool,
    blend_equation: (u32, u32),
    blend_func: (u32, u32, u32, u32),
    viewport: [i32; 4],
    unpack_alignment: i32,
    color_mask: [bool; 4],
}

impl GlState {
    fn save(gl: &glow::Context) -> Self {
        unsafe {
            let int = |p| gl.get_parameter_i32(p) as u32;
            let mut viewport = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            Self {
                vbo: binding(gl, glow::ARRAY_BUFFER_BINDING, glow::NativeBuffer),
                vao: binding(gl, glow::VERTEX_ARRAY_BINDING, glow::NativeVertexArray),
                program: binding(gl, glow::CURRENT_PROGRAM, glow::NativeProgram),
                texture: binding(gl, glow::TEXTURE_BINDING_2D, glow::NativeTexture),
                active_texture: int(glow::ACTIVE_TEXTURE),
                scissor_test: gl.is_enabled(glow::SCISSOR_TEST),
                cull_face: gl.is_enabled(glow::CULL_FACE),
                depth_test: gl.is_enabled(glow::DEPTH_TEST),
                blend: gl.is_enabled(glow::BLEND),
                blend_equation: (int(glow::BLEND_EQUATION_RGB), int(glow::BLEND_EQUATION_ALPHA)),
                blend_func: (
                    int(glow::BLEND_SRC_RGB),
                    int(glow::BLEND_DST_RGB),
                    int(glow::BLEND_SRC_ALPHA),
                    int(glow::BLEND_DST_ALPHA),
                ),
                viewport,
                unpack_alignment: gl.get_parameter_i32(glow::UNPACK_ALIGNMENT),
                color_mask: gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK),
            }
        }
    }

    fn restore(&self, gl: &glow::Context) {
        let set = |cap, on: bool| unsafe {
            if on {
                gl.enable(cap)
            } else {
                gl.disable(cap)
            }
        };
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, self.vbo);
            gl.bind_vertex_array(self.vao);
            set(glow::SCISSOR_TEST, self.scissor_test);
            set(glow::CULL_FACE, self.cull_face);
            set(glow::DEPTH_TEST, self.depth_test);
            set(glow::BLEND, self.blend);
            gl.blend_equation_separate(self.blend_equation.0, self.blend_equation.1);
            gl.blend_func_separate(self.blend_func.0, self.blend_func.1, self.blend_func.2, self.blend_func.3);
            if self.program.is_none_or(|p| gl.is_program(p)) {
                gl.use_program(self.program);
            }
            gl.bind_texture(glow::TEXTURE_2D, self.texture);
            gl.active_texture(self.active_texture);
            let [x, y, w, h] = self.viewport;
            gl.viewport(x, y, w, h);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, self.unpack_alignment);
            let [r, g, b, a] = self.color_mask;
            gl.color_mask(r, g, b, a);
        }
    }
}

unsafe fn init_internal() -> Result<(), String> {
    let egl = super::dlopen(c"libEGL.so".as_ptr(), super::RTLD_LAZY);
    if egl.is_null() {
        return Err("libEGL.so not loaded".to_owned());
    }
    let symbol = |name: &std::ffi::CStr| {
        let addr = super::dlsym(egl, name.as_ptr()) as usize;
        if addr == 0 {
            Err(format!("libEGL.so has no {}", name.to_string_lossy()))
        } else {
            Ok(addr)
        }
    };
    QUERY_SURFACE.store(symbol(c"eglQuerySurface")?, Ordering::Relaxed);
    GET_PROC_ADDRESS.store(symbol(c"eglGetProcAddress")?, Ordering::Relaxed);
    GET_CURRENT_CONTEXT.store(symbol(c"eglGetCurrentContext")?, Ordering::Relaxed);
    let swap = symbol(c"eglSwapBuffers")?;
    let trampoline = INTERCEPTOR.hook(swap, swap_buffers_hook as usize)?;
    SWAP_ORIGINAL.store(trampoline, Ordering::Release);
    debug_log("[overlay] hooked eglSwapBuffers");
    Ok(())
}

pub(super) fn init() {
    if let Err(e) = unsafe { init_internal() } {
        debug_log(&format!("[overlay] cannot draw the overlay: {e}"));
    }
}
