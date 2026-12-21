//! Debug-only local HTTP server (`/api/v1/*` and the `/html` dashboard).

pub(crate) mod http;
pub(crate) mod page;
pub(crate) mod router;
mod routes;
pub(crate) mod server;
mod v1;

#[cfg(test)]
mod tests;
