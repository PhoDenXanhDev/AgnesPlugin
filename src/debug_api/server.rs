//! Debug HTTP server bound to 127.0.0.1, no authentication.

use std::sync::atomic::{AtomicU16, Ordering};
use std::thread;

use tiny_http::Server;

const PORT_ATTEMPTS: u16 = 84;

static PORT: AtomicU16 = AtomicU16::new(0);

pub fn bound_port() -> u16 {
    PORT.load(Ordering::Relaxed)
}

pub fn start_server() {
    let loaded = crate::config::get();
    if !loaded.config.backend {
        crate::telemetry::debug_log("[api] backend=false in config.json, HTTP server not started");
        return;
    }
    let (ip, first_port) = loaded.bind_addr();

    let mut server = None;
    for offset in 0..PORT_ATTEMPTS {
        let Some(port) = first_port.checked_add(offset) else {
            break;
        };
        match Server::http((ip, port)) {
            Ok(found) => {
                server = Some(found);
                break;
            }

            Err(_) if first_port == 0 => break,
            Err(_) => {}
        }
    }
    let Some(server) = server else {
        crate::telemetry::debug_log(&format!(
            "[api] could not bind {ip} (port {first_port} and the next {} ports)",
            PORT_ATTEMPTS - 1
        ));
        return;
    };

    let port = server
        .server_addr()
        .to_ip()
        .map(|addr| addr.port())
        .unwrap_or(first_port);
    PORT.store(port, Ordering::Relaxed);
    crate::telemetry::debug_log(&format!("[api] HTTP debug server listening on {ip}:{port} (no auth, localhost only)"));

    crate::graphics::cameras::start_recorder();

    thread::spawn(move || {
        for request in server.incoming_requests() {
            if let Err(e) = crate::debug_api::router::handle_request(request) {
                crate::telemetry::debug_log(&format!("[api] request error: {}", e));
            }
        }
    });
}
