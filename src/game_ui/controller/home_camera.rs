//! Home camera swipe through the game's HomeCameraSwitcher.

use super::*;

pub(super) const CAMERA_AREAS: [&str; 3] = ["left", "center", "right"];

pub(super) static HOME_CAMERA: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) unsafe fn home_camera(api: &Api) -> *mut c_void {
    match resolve_class(api, "umamusume", "Gallop", "HomeCameraSwitcher") {
        Some(cls) => find_first_object(api, cls as usize, &HOME_CAMERA),
        None => std::ptr::null_mut(),
    }
}

pub(super) unsafe fn home_camera_area_main(api: &Api) -> Option<&'static str> {
    let cam = home_camera(api);
    if !alive(cam) {
        return None;
    }
    with_rt(|rt| {
        let boxed = rt.call0(std::ptr::null_mut(), cam, "GetCurrentFreeCameraArea")?;
        if boxed.is_null() {
            return Err("null".into());
        }
        let v = std::ptr::read_unaligned((boxed as *const u8).add(0x10) as *const i32);
        CAMERA_AREAS
            .get(v as usize)
            .copied()
            .ok_or_else(|| "?".to_string())
    })
    .ok()
}

pub(super) fn home_drag_step(dx: Option<f32>) -> Result<(), String> {
    on_main(
        move || unsafe {
            let api = API.ok_or("API not ready")?;
            if !read_state_main()?.loading.active().is_empty() {
                return Err("loading".into());
            }
            let cam = home_camera(&api);
            if !alive(cam) {
                return Err("not on Home (no HomeCameraSwitcher)".into());
            }
            with_rt(|rt| match dx {
                Some(dx) => {
                    let mut flick = [dx, 0.0f32];
                    rt.invoke(
                        cam,
                        "DragFreeCamera",
                        &mut [flick.as_mut_ptr() as *mut c_void],
                    )
                }
                None => rt.invoke(cam, "FinishDragFreeCamera", &mut []),
            })
        },
        2000,
    )?
}

pub(crate) fn controller_home_swipe(dir: f32) -> Result<Value, String> {
    ensure_monitor();
    const STEPS: usize = 12;
    const STEP_PX: f32 = 40.0;
    let dx = dir.signum() * STEP_PX;
    debug_log(&format!("[controller] home swipe start dx={dx}"));
    let mut result = Ok(());
    for _ in 0..STEPS {
        result = home_drag_step(Some(dx));
        if result.is_err() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }

    let finish = home_drag_step(None);
    result
        .and(finish)
        .inspect_err(|e| debug_log(&format!("[controller] home swipe FAILED: {e}")))?;

    std::thread::sleep(std::time::Duration::from_millis(700));
    let area = on_main(
        || unsafe { API.map(|api| home_camera_area_main(&api)).flatten() },
        2000,
    )?;
    debug_log(&format!("[controller] home swipe end area={area:?}"));
    Ok(json!({ "ok": true, "area": area }))
}
