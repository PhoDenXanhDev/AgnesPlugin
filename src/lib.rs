#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

#[cfg(all(feature = "debug-api", not(windows)))]
compile_error!("the debug-api feature is PC only");

#[cfg(any(target_os = "android", test))]
mod account_vault;
mod config;
#[cfg(feature = "debug-api")]
mod debug_api;
mod game_ui;
mod graphics;
mod host;
#[cfg(windows)]
mod link;
mod ops;
#[cfg(windows)]
mod overlay;
mod runtime;
mod screen;
#[cfg(windows)]
mod system;
mod telemetry;
#[cfg(windows)]
mod title_video;
#[cfg(any(target_os = "android", test))]
mod touch_overlay;

#[cfg(feature = "debug-api")]
pub(crate) const BUILD_KIND: &str = "debug";
#[cfg(not(feature = "debug-api"))]
pub(crate) const BUILD_KIND: &str = "release";
