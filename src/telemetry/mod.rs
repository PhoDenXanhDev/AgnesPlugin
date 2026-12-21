//! Game hooks and data capture.

mod agenda;
mod agnes_request;
mod career;
#[cfg(feature = "debug-api")]
mod codec;
mod daily_request;
mod export;
mod il2cpp_lookup;
mod install;
mod logging;
mod model;
mod native_replay;
mod output;
pub(crate) mod perf;
mod replay;
#[cfg(feature = "debug-api")]
mod shaders;
mod vfs;

#[path = "../../test/uma_api_test/mod.rs"]
pub(crate) mod uma_api_test;

#[cfg(feature = "debug-api")]
pub(crate) use crate::game_ui::controller_snapshot;
pub(crate) use crate::game_ui::install_dialog_hooks;

#[cfg(feature = "debug-api")]
pub(crate) use crate::game_ui::{
    controller_home_swipe, controller_state, dialog_trace_action, dialog_trace_clear,
    dialog_trace_delete, dialog_trace_get, dialog_trace_list, dialog_trace_stats, dialogs_active,
    dialogs_clear, dialogs_snapshot, ActionKind as DialogActionKind,
};
#[cfg(feature = "debug-api")]
pub(crate) use crate::system::system_snapshot;
pub(crate) use agenda::{agendas_json, install_agenda_hooks};
pub(crate) use agnes_request::{
    note_plaintext as agnes_request_note_plaintext, note_post as agnes_request_note_post,
    run as agnes_request_run, vars_json as agnes_request_vars, RequestError as AgnesRequestError,
};
pub(crate) use career::*;
pub(crate) use il2cpp_lookup::lookup as il2cpp_lookup;
#[cfg(feature = "debug-api")]
pub(crate) use codec::{compress_request, decompress_response, CompressRequest, DecompressRequest};
pub(crate) use daily_request::{
    mission_index as daily_mission_index, race_index as daily_race_index, race_skip as daily_race_skip,
    team_trial as daily_team_trial, legend_index as daily_legend_index, legend_race as daily_legend_race,
    LegendRace as DailyLegendRace, RaceSkip as DailyRaceSkip,
};
pub(crate) use export::*;
pub(crate) use install::*;
pub(crate) use logging::*;
pub(crate) use model::*;
#[cfg(feature = "debug-api")]
pub(crate) use native_replay::submit as native_replay_submit;
pub(crate) use output::*;
#[cfg(feature = "debug-api")]
pub(crate) use replay::{replay_fetch, ReplayRequest};
#[cfg(feature = "debug-api")]
pub(crate) use shaders::{
    install_shader_hooks, matches_query as shader_matches_query, shader_histogram,
    shaders_request_capture, shaders_snapshot, MaterialDump,
};
pub(crate) use vfs::*;
pub(crate) use vfs::{campaigns_json, resources_json};

pub(crate) use uma_api_test::{trace_init_mode, trace_suspend};
#[cfg(feature = "debug-api")]
pub(crate) use uma_api_test::trace_requests_between;
#[cfg(feature = "debug-api")]
pub(crate) use uma_api_test::{trace_clear, trace_delete, trace_set_mode, trace_snapshot, trace_stats};
