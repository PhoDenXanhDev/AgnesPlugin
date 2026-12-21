//! Dashboard `/html/*` routes, one file per feature.

pub(super) mod controller;
pub(super) mod dialog;
pub(super) mod mouse;
pub(super) mod photo;
pub(super) mod replay;
pub(super) mod shaders;
pub(super) mod system;
pub(super) mod trace;

#[derive(Clone, Copy)]
pub(super) struct Ctx<'a> {
    pub url_str: &'a str,
    pub path: &'a str,
}
