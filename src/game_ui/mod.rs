mod account_switch;
#[cfg(feature = "debug-api")]
mod click_log;
mod controller;
mod dialog_tree;
mod dialogs;
#[cfg(feature = "debug-api")]
mod mouse;
#[cfg(feature = "debug-api")]
mod mouse_code;
#[cfg(feature = "debug-api")]
mod photo;
mod race_clock;
mod tp_recovery;
#[cfg(feature = "debug-api")]
mod ui_map;
#[cfg(windows)]
mod window_tap;

#[cfg(feature = "debug-api")]
pub(crate) use click_log::{click_log_clear, click_log_set_recording, click_log_state};
pub(crate) use controller::{
    controller_action, controller_click_dialog, controller_click_field, controller_find_field, parse_field_select, controller_home_swipe, controller_snapshot,
    controller_state, steam_id,
};
#[cfg(any(target_os = "android", test))]
pub(crate) use account_switch::check_ready as account_switch_ready;
pub(crate) use account_switch::switch_account;
pub(crate) use dialog_tree::ActionKind;
#[cfg(feature = "debug-api")]
pub(crate) use dialog_tree::{
    dialog_trace_action, dialog_trace_clear, dialog_trace_delete, dialog_trace_get,
    dialog_trace_list, dialog_trace_stats,
};
pub(crate) use dialogs::install_dialog_hooks;
#[cfg(feature = "debug-api")]
pub(crate) use dialogs::{dialogs_active, dialogs_clear, dialogs_snapshot, read_dialog_string};
#[cfg(feature = "debug-api")]
pub(crate) use mouse::{
    mouse_atlas, mouse_classes, mouse_graph, mouse_scan_to_file, mouse_slots, mouse_trace,
};
#[cfg(feature = "debug-api")]
pub(crate) use mouse::mouse_scan;
#[cfg(feature = "debug-api")]
pub(crate) use photo::photo_inject;
pub(crate) use race_clock::race_time;
pub(crate) use tp_recovery::{recover_tp_confirm, tp_dialog_json, TpSource};
#[cfg(feature = "debug-api")]
pub(crate) use ui_map::{ui_map_capture, ui_map_clear, ui_map_index, ui_map_screen};
#[cfg(windows)]
pub(crate) use window_tap::window_tap;

pub(crate) const CONTROLLER_ACTION_HINT: &str =
    "expected {canvas, kind: \"click\"|\"toggle\"|\"set_text\"|\"set_value\"|\"scroll\", value?, ip: [number], names: [string]}";

pub(crate) struct ControllerAction {
    pub canvas: String,
    pub ip: Vec<usize>,
    pub names: Vec<String>,
    pub kind: ActionKind,
}

pub(crate) fn parse_controller_action(payload: &serde_json::Value) -> Option<ControllerAction> {
    let canvas = payload.get("canvas")?.as_str()?.to_owned();
    let kind = ActionKind::parse(payload.get("kind")?.as_str()?, payload.get("value"))?;
    let ip = payload
        .get("ip")?
        .as_array()?
        .iter()
        .filter_map(|i| i.as_u64().map(|n| n as usize))
        .collect();
    let names = payload
        .get("names")?
        .as_array()?
        .iter()
        .filter_map(|i| i.as_str().map(str::to_owned))
        .collect();
    Some(ControllerAction {
        canvas,
        ip,
        names,
        kind,
    })
}

pub(crate) fn run_controller_action(action: ControllerAction) -> Result<String, String> {
    controller_action(action.canvas, action.ip, action.names, action.kind)
}
