//! UI snapshot: walks the visible canvases into nodes with their screen areas.

use super::*;

pub(super) const MAX_SNAPSHOT_NODES: usize = 8000;

pub(super) const MAX_REGIONS: usize = 2000;

pub(super) const MIN_ALPHA: f32 = 0.02;

pub(super) const STEAM_CANVAS_GETTERS: [&str; 6] = [
    "get_GameCanvas",
    "get_LeftCanvas",
    "get_DialogCanvas",
    "get_RightDialogCanvas",
    "get_NoticeCanvas",
    "get_EvacuationCanvas",
];

pub(super) const VIRT_W: f64 = 1920.0;

pub(super) const AREA_LEFT: [f64; 4] = [0.0, 0.0, 148.0 / VIRT_W, 1.0];

pub(super) const AREA_GAME: [f64; 4] = [148.0 / VIRT_W, 0.0, 810.0 / VIRT_W, 1.0];

pub(super) const AREA_SIDE: [f64; 4] = [958.0 / VIRT_W, 0.0, 962.0 / VIRT_W, 1.0];

pub(super) const AREA_FULL: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

pub(super) static STEAM_UI: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) type FnFindObjects = unsafe extern "C" fn(*mut c_void, bool) -> *mut c_void;

pub(super) struct Snap {
    pub(super) nodes: usize,
    pub(super) truncated: bool,
    pub(super) visited: std::collections::HashSet<usize>,
    pub(super) regions: Vec<Value>,

    pub(super) clips: Vec<([f32; 4], Option<usize>, Option<usize>)>,

    pub(super) scrolls: Vec<Value>,
}

pub(super) struct Ctx<'a> {
    pub(super) canvas_name: &'a str,
    pub(super) canvas_rect: [f32; 4],
    pub(super) mask: Option<[f32; 4]>,

    pub(super) clip: Option<usize>,

    pub(super) ip: Vec<usize>,

    pub(super) selectable: Option<usize>,
    pub(super) locked: bool,

    pub(super) alpha: f32,

    pub(super) scroll: Option<usize>,
    pub(super) path: String,
}

pub(super) fn intersect(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let r = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

pub(super) fn area(r: [f32; 4]) -> f32 {
    (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0)
}

pub(super) fn normalize(r: [f32; 4], canvas: [f32; 4]) -> [f64; 4] {
    let w = (canvas[2] - canvas[0]).max(1e-6);
    let h = (canvas[3] - canvas[1]).max(1e-6);
    let round = |v: f32| ((v as f64) * 10_000.0).round() / 10_000.0;
    [
        round((r[0] - canvas[0]) / w),
        round((canvas[3] - r[3]) / h),
        round((r[2] - r[0]) / w),
        round((r[3] - r[1]) / h),
    ]
}

/// Recursive snapshot of one UI node. Skips branches the game does not draw: flash animation areas,
/// disabled canvases, CanvasGroup alpha 0 and footers hidden by tween.
pub(super) unsafe fn snap_walk(rt: &mut Rt, t: *mut c_void, ctx: &Ctx, st: &mut Snap) {
    if !alive(t) || !st.visited.insert(t as usize) {
        return;
    }
    if st.nodes >= MAX_SNAPSHOT_NODES || st.regions.len() >= MAX_REGIONS {
        st.truncated = true;
        return;
    }
    let go = (rt.component_game_object)(t);
    if !alive(go) || (rt.go_active_self)(go) == 0 {
        return;
    }
    st.nodes += 1;
    let name = rt.name_of(t);
    let path = if ctx.path.is_empty() {
        name.clone()
    } else {
        format!("{}/{}", ctx.path, name)
    };
    let rect = world_rect_raw(rt, t);

    let list = (rt.go_get_components)(
        go,
        rt.component_type_object as *mut c_void,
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
            let class = (rt.object_get_class)(c);
            comps.push((c, class, rt.class_full_name(class), rt.ancestry(class)));
        }
    }
    let has = |anc: &Vec<String>, n: &str| anc.iter().any(|a| a == n);

    if comps.iter().any(|(_, _, n, anc)| {
        n.contains("AnRoot") || n.contains("FlashPlayer") || has(anc, "AnimateToUnity.AnRoot")
    }) {
        return;
    }

    let mut alpha = ctx.alpha;
    for (c, class, n, anc) in &comps {
        if n == "UnityEngine.CanvasGroup" {
            let a = rt.find_method(*class, "get_alpha", 0);
            if a != 0 {
                alpha *= std::mem::transmute::<usize, FloatFn0>(a)(*c).clamp(0.0, 1.0);
            }
        } else if n == "Gallop.Footer" {
            let a = rt.find_method(*class, "get_IsShow", 0);
            if a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(*c) == 0 {
                return;
            }
        } else if has(anc, "UnityEngine.Canvas") {
            let a = rt.find_method(*class, "get_enabled", 0);
            if a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(*c) == 0 {
                return;
            }
        }
    }
    if alpha < MIN_ALPHA {
        return;
    }

    let mut locked = ctx.locked;
    let mut mask = ctx.mask;
    let mut clip = ctx.clip;
    let mut selectable = ctx.selectable;
    let mut scroll = ctx.scroll;
    for (c, class, n, anc) in &comps {
        if has(anc, "UnityEngine.UI.ScrollRect") {
            let getf = |rt: &mut Rt, name: &'static str| {
                let a = rt.find_method(*class, name, 0);
                (a != 0)
                    .then(|| std::mem::transmute::<usize, FloatFn0>(a)(*c))
                    .filter(|v| v.is_finite())
            };
            let getb = |rt: &mut Rt, name: &'static str| {
                let a = rt.find_method(*class, name, 0);
                a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(*c) != 0
            };
            let vertical = getb(rt, "get_vertical");
            let horizontal = getb(rt, "get_horizontal");
            let pos = if vertical {
                getf(rt, "get_verticalNormalizedPosition")
            } else {
                getf(rt, "get_horizontalNormalizedPosition")
            };
            scroll = Some(st.scrolls.len());
            st.scrolls.push(json!({
                "canvas": ctx.canvas_name, "path": path, "ip": ctx.ip,
                "vertical": vertical, "horizontal": horizontal, "pos": pos,
            }));
        }
        if n == "UnityEngine.CanvasGroup" {
            let ai = rt.find_method(*class, "get_interactable", 0);
            let br = rt.find_method(*class, "get_blocksRaycasts", 0);
            let off = |a: usize| a != 0 && std::mem::transmute::<usize, BoolFn0>(a)(*c) == 0;
            if off(ai) || off(br) {
                locked = true;
            }
        }
        if (n.ends_with(".Mask") || n.ends_with("RectMask2D")) && rect.is_some() {
            let r = rect.unwrap();

            let m = mask.and_then(|m| intersect(m, r)).unwrap_or(r);
            mask = Some(m);
            clip = Some(st.clips.len());
            st.clips.push((m, ctx.clip, scroll));
        }
        let _ = anc;
    }

    let offscreen = rect.is_some_and(|r| area(r) <= 0.0)
        || (clip.is_none() && rect.is_some_and(|r| intersect(r, ctx.canvas_rect).is_none()));
    let visible = if offscreen { None } else { rect };
    let canvas_area = area(ctx.canvas_rect).max(1e-6);

    for (c, class, n, anc) in &comps {
        let Some(vis) = visible else { break };

        let mut enabled = || {
            let a = rt.find_method(*class, "get_enabled", 0);
            a == 0 || std::mem::transmute::<usize, BoolFn0>(a)(*c) != 0
        };
        if has(anc, "UnityEngine.UI.Selectable") && selectable == ctx.selectable && enabled() {
            let kind = if has(anc, "UnityEngine.UI.Toggle") {
                "toggle"
            } else if has(anc, "UnityEngine.UI.Slider") {
                "slider"
            } else if has(anc, "UnityEngine.UI.InputField") {
                "input"
            } else if has(anc, "UnityEngine.UI.Button") {
                "button"
            } else {
                "selectable"
            };
            let ia = rt.find_method(*class, "get_interactable", 0);
            let interactable = ia == 0 || std::mem::transmute::<usize, BoolFn0>(ia)(*c) != 0;
            let [x, y, w, h] = normalize(vis, ctx.canvas_rect);
            selectable = Some(st.regions.len());
            st.regions.push(json!({
                "kind": kind,
                "x": x, "y": y, "w": w, "h": h,
                "label": "",
                "interactable": interactable && !locked,
                "locked_by_group": locked,
                "type": n,
                "canvas": ctx.canvas_name,
                "path": path,
                "ip": ctx.ip,
                "clip": clip,
            }));

            let idx = st.regions.len() - 1;
            let getf = |rt: &mut Rt, name: &'static str| {
                let a = rt.find_method(*class, name, 0);
                (a != 0).then(|| std::mem::transmute::<usize, FloatFn0>(a)(*c))
            };
            let getb = |rt: &mut Rt, name: &'static str| {
                let a = rt.find_method(*class, name, 0);
                (a != 0).then(|| std::mem::transmute::<usize, BoolFn0>(a)(*c) != 0)
            };
            match kind {
                "toggle" => {
                    st.regions[idx]["is_on"] = json!(getb(rt, "get_isOn"));
                    let g = rt.find_method(*class, "get_group", 0);
                    let grouped = g != 0 && !std::mem::transmute::<usize, ObjFn0>(g)(*c).is_null();
                    st.regions[idx]["radio"] = json!(grouped);
                }
                "slider" => {
                    let f = |v: Option<f32>| v.filter(|x| x.is_finite()).map(|x| x as f64);
                    st.regions[idx]["value"] = json!(f(getf(rt, "get_value")));
                    st.regions[idx]["min"] = json!(f(getf(rt, "get_minValue")));
                    st.regions[idx]["max"] = json!(f(getf(rt, "get_maxValue")));
                    st.regions[idx]["whole"] = json!(getb(rt, "get_wholeNumbers"));
                }
                "input" => {
                    let a = rt.find_method(*class, "get_text", 0);
                    if a != 0 {
                        let t = read_dialog_string(
                            std::mem::transmute::<usize, ObjFn0>(a)(*c) as *const u8
                        );
                        st.regions[idx]["text"] = json!(t);
                    }
                }
                _ => {}
            }
        }
    }
    for (c, class, _n, anc) in &comps {
        let Some(vis) = visible else { break };
        let is_text = has(anc, "UnityEngine.UI.Text") || has(anc, "TMPro.TMP_Text");
        if is_text {
            let a = rt.find_method(*class, "get_text", 0);
            if a == 0 {
                continue;
            }
            let text = read_dialog_string(std::mem::transmute::<usize, ObjFn0>(a)(*c) as *const u8);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            if let Some(idx) = selectable {
                let label = st.regions[idx]["label"].as_str().unwrap_or("").to_owned();
                let joined = if label.is_empty() {
                    text.to_owned()
                } else {
                    format!("{label} {text}")
                };
                st.regions[idx]["label"] = json!(joined);
            } else {
                let [x, y, w, h] = normalize(vis, ctx.canvas_rect);
                st.regions.push(json!({
                    "kind": "text", "x": x, "y": y, "w": w, "h": h,
                    "label": text, "canvas": ctx.canvas_name, "path": path, "clip": clip,
                }));
            }
        } else if has(anc, "UnityEngine.UI.Image") && selectable.is_none() {
            let ratio = area(vis) / canvas_area;
            if !(0.004..=0.95).contains(&ratio) {
                continue;
            }
            let a = rt.find_method(*class, "get_sprite", 0);
            let sprite = if a == 0 {
                std::ptr::null_mut()
            } else {
                std::mem::transmute::<usize, ObjFn0>(a)(*c)
            };
            if !alive(sprite) {
                continue;
            }
            let [x, y, w, h] = normalize(vis, ctx.canvas_rect);
            st.regions.push(json!({
                "kind": "frame", "x": x, "y": y, "w": w, "h": h,
                "label": rt.name_of(sprite), "canvas": ctx.canvas_name, "path": path, "clip": clip,
            }));
        }
    }

    let mut child_ctx = Ctx {
        canvas_name: ctx.canvas_name,
        canvas_rect: ctx.canvas_rect,
        mask,
        clip,
        selectable,
        locked,
        alpha,
        scroll,
        path,
        ip: ctx.ip.clone(),
    };
    let count = (rt.transform_child_count)(t).max(0);
    for i in 0..count {
        let child = (rt.transform_get_child)(t, i);
        child_ctx.ip.push(i as usize);
        snap_walk(rt, child, &child_ctx, st);
        child_ctx.ip.pop();
    }
}

pub(super) unsafe fn canvas_roots(
    rt: &mut Rt,
    api: &Api,
    ui_cls: usize,
    steam_cls: Option<usize>,
) -> Vec<(String, *mut c_void)> {
    let mut roots: Vec<(String, *mut c_void)> = Vec::new();
    for getter in CANVAS_GETTERS {
        // SAFETY: Static getters go through runtime_invoke so a managed exception cannot crash the
        // game.
        if let Ok(obj) = rt.call0(ui_cls as *mut c_void, std::ptr::null_mut(), getter) {
            roots.push((getter.trim_start_matches("get_").to_owned(), obj));
        }
    }
    if let Some(cls) = steam_cls {
        let steam = find_steam_ui(api, cls);
        if alive(steam) {
            for getter in STEAM_CANVAS_GETTERS {
                if let Ok(obj) = rt.call0(std::ptr::null_mut(), steam, getter) {
                    roots.push((format!("Steam{}", getter.trim_start_matches("get_")), obj));
                }
            }
        }
    }
    roots
}

/// Full UI snapshot on the main thread. Skipped while loading or changing screens; in landscape
/// screens the Steam canvases are ignored.
pub(super) unsafe fn snapshot_main() -> Result<Value, String> {
    let api = API.ok_or("API not ready")?;
    let started = std::time::Instant::now();

    let state = read_state_main()?;
    let busy = state.loading.active();
    if !busy.is_empty() {
        return Err(format!("loading ({}), snapshot later", busy.join(", ")));
    }
    let (_, ui_cls, _, _) = classes(&api)?;
    if singleton(&api, ui_cls).is_null() {
        return Err("UIManager not ready".into());
    }
    let game_locked = state.loading.game_locked();
    let lines = state.lines;
    let state_ms = started.elapsed().as_millis() as u64;
    let steam_cls =
        resolve_class(&api, "umamusume", "Gallop", "SteamUIManager").map(|c| c as usize);
    let screen_cls = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"]
        .iter()
        .find_map(|img| resolve_class(&api, img, "UnityEngine", "Screen"));

    let at_home = lines.iter().any(|l| l == "Nested view: Home (100)");
    let home_cam = if at_home {
        home_camera_area_main(&api)
    } else {
        HOME_CAMERA.store(0, Ordering::Relaxed);
        None
    };
    with_rt(|rt| {
        let mut st = Snap {
            nodes: 0,
            truncated: false,
            visited: Default::default(),
            regions: Vec::new(),
            clips: Vec::new(),
            scrolls: Vec::new(),
        };
        let mut clips_out: Vec<Value> = Vec::new();
        let mut canvases = Vec::new();

        let screen_int = |rt: &mut Rt, name: &str| -> Option<f32> {
            let cls = screen_cls?;
            let boxed = rt.call0(cls, std::ptr::null_mut(), name).ok()?;
            (!boxed.is_null()).then(|| {
                std::ptr::read_unaligned((boxed as *const u8).add(0x10) as *const i32) as f32
            })
        };
        let screen_w = screen_int(rt, "get_width").filter(|v| *v > 0.0);
        let screen_h = screen_int(rt, "get_height").filter(|v| *v > 0.0);

        let roots = canvas_roots(rt, &api, ui_cls, steam_cls);

        let landscape = roots
            .iter()
            .filter(|(n, _)| !n.starts_with("Steam"))
            .any(|(_, obj)| {
                alive(*obj)
                    && world_rect_raw(rt, (rt.component_transform)(*obj))
                        .map(|r| {
                            area_for_aspect(((r[2] - r[0]) / (r[3] - r[1]).max(1e-6)) as f64).0
                                == "full"
                        })
                        .unwrap_or(false)
            });
        for (name, obj) in roots {
            if !alive(obj) || (landscape && name.starts_with("Steam")) {
                continue;
            }
            let t = (rt.component_transform)(obj);
            let Some(canvas_rect) = world_rect_raw(rt, t) else {
                continue;
            };
            if area(canvas_rect) <= 0.0 {
                continue;
            }
            let aspect = ((canvas_rect[2] - canvas_rect[0])
                / (canvas_rect[3] - canvas_rect[1]).max(1e-6)) as f64;
            let (area_name, viewport) = area_for_aspect(aspect);
            let before_nodes = st.nodes;
            let before_regions = st.regions.len();
            let before_clips = st.clips.len();
            let ctx = Ctx {
                canvas_name: &name,
                canvas_rect,
                mask: None,
                clip: None,
                ip: Vec::new(),
                selectable: None,

                locked: game_locked && name == "GameCanvas",
                alpha: 1.0,
                scroll: None,
                path: String::new(),
            };
            snap_walk(rt, t, &ctx, &mut st);

            let [vx, vy, vw, vh] = viewport;
            for r in &mut st.regions[before_regions..] {
                let (x, y, w, h) = (num(r, "x"), num(r, "y"), num(r, "w"), num(r, "h"));
                r["x"] = json!(round4(vx + x * vw));
                r["y"] = json!(round4(vy + y * vh));
                r["w"] = json!(round4(w * vw));
                r["h"] = json!(round4(h * vh));
            }
            for r in &mut st.regions[before_regions..] {
                r["area"] = json!(area_name);
            }
            for (m, parent, scroll) in &st.clips[before_clips..] {
                let [x, y, w, h] = normalize(*m, canvas_rect);
                clips_out.push(json!({
                    "x": round4(vx + x * vw), "y": round4(vy + y * vh),
                    "w": round4(w * vw), "h": round4(h * vh),
                    "parent": parent, "canvas": name,
                    "scroll": scroll.and_then(|i| st.scrolls.get(i).cloned()),
                }));
            }
            canvases.push(json!({
                "name": name,
                "nodes": st.nodes - before_nodes,
                "regions": st.regions.len() - before_regions,
                "area": area_name,
                "viewport": viewport,
                "aspect": aspect,
            }));
        }

        Ok(json!({
            "captured_ms": now_millis(),
            "elapsed_ms": started.elapsed().as_millis() as u64,
            "state_ms": state_ms,
            "screen": lines,
            "window": { "width": screen_w, "height": screen_h },
            "home_camera": home_cam,
            "orientation": if landscape { "landscape" } else { "portrait" },
            "layout": if landscape {
                json!({ "full": AREA_FULL })
            } else {
                json!({ "left": AREA_LEFT, "game": AREA_GAME, "side": AREA_SIDE })
            },
            "canvases": canvases,
            "node_count": st.nodes,
            "truncated": st.truncated,
            "regions": st.regions,
            "clips": clips_out,
        }))
    })
}

pub(super) fn num(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.0)
}

pub(super) fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

pub(super) fn area_for_aspect(aspect: f64) -> (&'static str, [f64; 4]) {
    const CANDIDATES: [(&str, f64, [f64; 4]); 4] = [
        ("left", 148.0 / 1080.0, AREA_LEFT),
        ("game", 810.0 / 1080.0, AREA_GAME),
        ("side", 962.0 / 1080.0, AREA_SIDE),
        ("full", 1920.0 / 1080.0, AREA_FULL),
    ];
    let a = aspect.max(1e-6).ln();
    let mut best = CANDIDATES[1];
    for c in CANDIDATES {
        if (c.1.ln() - a).abs() < (best.1.ln() - a).abs() {
            best = c;
        }
    }
    (best.0, best.2)
}

pub(super) unsafe fn find_steam_ui(api: &Api, steam_cls: usize) -> *mut c_void {
    find_first_object(api, steam_cls, &STEAM_UI)
}

// SAFETY: A collected object can keep a stale `m_CachedPtr`, so `alive` alone is not enough: the
// class pointer is checked too (crash on 2026-12-10).
pub(super) unsafe fn find_first_object(
    api: &Api,
    steam_cls: usize,
    cache: &std::sync::atomic::AtomicUsize,
) -> *mut c_void {
    let cached = cache.load(Ordering::Relaxed) as *mut c_void;
    if alive(cached) && std::ptr::read_unaligned(cached as *const usize) == steam_cls {
        return cached;
    }
    let found = find_objects(api, steam_cls, 1)
        .into_iter()
        .next()
        .unwrap_or(std::ptr::null_mut());
    cache.store(found as usize, Ordering::Relaxed);
    found
}

pub(in crate::game_ui) unsafe fn find_objects(api: &Api, cls: usize, max: usize) -> Vec<*mut c_void> {
    use crate::telemetry::il2cpp_lookup as lookup;
    let class_get_type = lookup(api, "il2cpp_class_get_type");
    let type_get_object = lookup(api, "il2cpp_type_get_object");
    if class_get_type.is_null() || type_get_object.is_null() {
        return Vec::new();
    }
    let class_get_type: ObjFn0 = std::mem::transmute(class_get_type);
    let type_get_object: ObjFn0 = std::mem::transmute(type_get_object);
    let Some(object_cls) = ["UnityEngine.CoreModule", "UnityEngine.CoreModule.dll"]
        .iter()
        .find_map(|img| resolve_class(api, img, "UnityEngine", "Object"))
    else {
        return Vec::new();
    };
    let Ok(name) = std::ffi::CString::new("FindObjectsOfType") else {
        return Vec::new();
    };
    let find = (api.il2cpp_get_method_addr)(object_cls, name.as_ptr(), 2);
    if find.is_null() {
        return Vec::new();
    }
    let ty = type_get_object(class_get_type(cls as *mut c_void));
    if ty.is_null() {
        return Vec::new();
    }
    let list = std::mem::transmute::<*mut c_void, FnFindObjects>(find)(ty, false) as *const u8;
    (0..array_len(list).min(max))
        .map(|i| array_item(list, i))
        .filter(|o| alive(*o))
        .collect()
}

pub(crate) fn controller_snapshot() -> Result<Value, String> {
    ensure_monitor();

    const MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);
    static LAST: Mutex<Option<(std::time::Instant, Value)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, v)) = last.as_ref() {
        if at.elapsed() < MIN_INTERVAL {
            return Ok(v.clone());
        }
    }
    let r = on_main(
        || {
            let r = unsafe { snapshot_main() };
            match &r {
                Ok(v) => debug_log(&format!(
                    "[controller] snapshot {} ms, {} node",
                    v["elapsed_ms"].as_u64().unwrap_or(0),
                    v["node_count"].as_u64().unwrap_or(0)
                )),
                Err(e) => debug_log(&format!("[controller] snapshot FAILED: {e}")),
            }
            r
        },
        5000,
    )?;
    if let Ok(v) = &r {
        *last = Some((std::time::Instant::now(), v.clone()));
    }
    r
}
