#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

mod config;
#[cfg(feature = "debug-api")]
mod debug_api;
mod game_ui;
mod graphics;
mod link;
mod ops;
mod overlay;
mod runtime;
mod screen;
mod system;
mod telemetry;

#[cfg(feature = "debug-api")]
pub(crate) const BUILD_KIND: &str = "debug";
#[cfg(not(feature = "debug-api"))]
pub(crate) const BUILD_KIND: &str = "release";
