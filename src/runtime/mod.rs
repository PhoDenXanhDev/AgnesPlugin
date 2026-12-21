//! Shared runtime infrastructure.

mod main_thread;
mod shutdown;

pub(crate) use main_thread::{post_to_main, run_on_main, schedule_fn};
pub(crate) use shutdown::{install_quit_hook, is_shutting_down};
