//! Race playback clock, so AgnesControl can play its replay in step with the game.

use super::controller::singleton;
use super::dialog_tree::{alive, with_rt};
use crate::runtime::run_on_main;
use crate::telemetry::*;

pub(crate) fn race_time() -> Option<f32> {
    run_on_main(|| unsafe { read_on_main() }, 500)
        .ok()
        .flatten()
}

unsafe fn read_on_main() -> Option<f32> {
    let api = API?;
    let class = resolve_class(&api, "umamusume", "Gallop", "RaceManager")?;
    let manager = singleton(&api, class as usize);
    if !alive(manager) {
        return None;
    }
    with_rt(|rt| {
        let horses = rt.object_field_ptr(manager, "_horseManager");
        let reader = rt.object_field_ptr(horses, "_reader");
        Ok(rt.object_field_f32(reader, "_curTime"))
    })
    .ok()
    .flatten()
    .filter(|t| t.is_finite() && *t >= 0.0)
}
