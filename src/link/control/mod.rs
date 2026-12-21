//! Outbound connection from the plugin to AgnesControl.

mod handshake;
mod session;
pub(crate) mod settings;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use handshake::{Credential, Outcome};
use settings::DeviceIdentity;

use crate::telemetry::debug_log;

const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
const IDLE_CHECK: Duration = Duration::from_secs(5);

static STATUS: std::sync::Mutex<Option<LinkStatus>> = std::sync::Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static KICK: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkState {
    Starting,

    Disabled,
    BadUrl(String),
    WaitingSteam,
    NotPaired,
    Connecting,
    Connected,

    Retrying { error: String, retry_secs: u64 },

    Rejected { code: String, message: String },
    Stopped,
}

#[derive(Clone, Debug)]
pub(crate) struct LinkStatus {
    pub(crate) state: LinkState,

    pub(crate) host: Option<String>,
    pub(crate) since: std::time::Instant,
}

fn set_state(state: LinkState, url: Option<&str>) {
    let mut guard = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    let host = url.and_then(url_host);
    if let Some(cur) = guard.as_ref() {
        if cur.state == state && cur.host == host {
            return;
        }
    }
    *guard = Some(LinkStatus {
        state,
        host,
        since: std::time::Instant::now(),
    });
}

pub(crate) fn status() -> LinkStatus {
    STATUS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or(LinkStatus {
            state: LinkState::Starting,
            host: None,
            since: std::time::Instant::now(),
        })
}

pub(crate) fn url_host(url: &str) -> Option<String> {
    let rest = url.trim().split_once("://").map_or(url.trim(), |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");

    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    (!host.is_empty()).then(|| host.to_owned())
}

fn jitter(d: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|t| t.subsec_nanos())
        .unwrap_or(0);
    let extra = d.as_millis() as u64 * (nanos as u64 % 300) / 1000;
    d + Duration::from_millis(extra)
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

fn kick() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    let (lock, cv) = &KICK;
    *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
    cv.notify_all();
}

fn pause(d: Duration) -> bool {
    let (lock, cv) = &KICK;
    let mut kicked = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !*kicked {
        kicked = cv
            .wait_timeout(kicked, d)
            .map_or_else(|e| e.into_inner().0, |r| r.0);
    }
    std::mem::take(&mut *kicked)
}

fn wait_settings_change(since: Option<SystemTime>) {
    loop {
        if pause(IDLE_CHECK) || settings::settings_mtime() != since {
            return;
        }
    }
}

pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
    settings::update_settings(Some(enabled), None, None)?;
    debug_log(&format!("[control] overlay: Control connection {}", if enabled { "on" } else { "off" }));
    kick();
    Ok(())
}

pub(crate) fn set_link(input: &str) -> Result<String, String> {
    let link = settings::parse_link(input)?;
    settings::update_settings(Some(true), Some(&link.url), link.pair_code.as_deref())?;
    let host = url_host(&link.url).unwrap_or_default();
    debug_log(&format!(
        "[control] overlay: new link to {host}{}",
        if link.pair_code.is_some() { " (with pair code)" } else { "" }
    ));
    kick();
    Ok(host)
}

pub(crate) fn start() {
    let spawned = std::thread::Builder::new()
        .name("agnes-control".into())
        .spawn(|| {
            let result = std::panic::catch_unwind(run_forever);
            if result.is_err() {
                debug_log("[control] panic in the Control connection thread (contained, connection stopped)");
            }
        });
    if let Err(e) = spawned {
        debug_log(&format!("[control] could not create the thread: {e}"));
    }
}

fn wait_steam_id() -> u64 {
    let mut logged = false;
    loop {
        match crate::game_ui::steam_id() {
            Ok(id) if id != 0 => return id,
            Ok(_) => {}
            Err(e) if !logged => {
                debug_log(&format!("[control] Steam ID not read yet: {e}"));
                logged = true;
            }
            Err(_) => {}
        }
        std::thread::sleep(IDLE_CHECK);
    }
}

/// Control connection loop: wait for settings and Steam ID, handshake with a pair code or token,
/// run the session, reconnect with backoff.
fn run_forever() {
    let game = Arc::new(session::RealGame);
    let mut backoff = BACKOFF_MIN;
    let mut steam_id = 0u64;
    loop {
        if crate::runtime::is_shutting_down() {
            debug_log("[control] game is quitting: stopping the Control connection");
            set_state(LinkState::Stopped, None);
            return;
        }
        let mtime = settings::settings_mtime();
        let cfg = settings::load_settings();
        if !cfg.enabled || cfg.url.trim().is_empty() {
            set_state(LinkState::Disabled, None);
            wait_settings_change(mtime);
            continue;
        }
        if let Err(e) = settings::check_url(&cfg.url) {
            debug_log(&format!("[control] control.json: {e}"));
            set_state(LinkState::BadUrl(e.to_string()), Some(&cfg.url));
            wait_settings_change(mtime);
            continue;
        }
        if steam_id == 0 {
            set_state(LinkState::WaitingSteam, Some(&cfg.url));
            steam_id = wait_steam_id();
            debug_log("[control] Steam ID available");
        }
        let device = settings::load_device()
            .filter(|d| d.url == cfg.url && d.steam_id == steam_id.to_string());

        let cred = match (&device, cfg.pair_code.trim()) {
            (_, code) if !code.is_empty() => Credential::PairCode(code),
            (Some(d), _) => Credential::Token(&d.device_token),
            _ => {
                debug_log(
                    "[control] not paired: put a pair_code (from AgnesControl) in control.json",
                );
                set_state(LinkState::NotPaired, Some(&cfg.url));
                wait_settings_change(mtime);
                continue;
            }
        };
        let pairing = matches!(cred, Credential::PairCode(_));
        set_state(LinkState::Connecting, Some(&cfg.url));
        let ws = match handshake::connect(&cfg.url) {
            Ok(ws) => ws,
            Err(e) => {
                debug_log(&format!(
                    "[control] {e}; retrying in {} s",
                    backoff.as_secs()
                ));
                set_state(
                    LinkState::Retrying { error: e.to_string(), retry_secs: backoff.as_secs() },
                    Some(&cfg.url),
                );
                if pause(jitter(backoff)) {
                    backoff = BACKOFF_MIN;
                } else {
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
                continue;
            }
        };
        match handshake::hello(ws, steam_id, cred, crate::link::relay::mihono_status()) {
            Outcome::Accepted {
                ws,
                device_id,
                new_token,
            } => {
                if let Some(token) = new_token {
                    let id = DeviceIdentity {
                        url: cfg.url.clone(),
                        device_id: device_id.clone(),
                        device_token: token,
                        steam_id: steam_id.to_string(),
                    };
                    if let Err(e) = settings::save_device(&id) {
                        debug_log(&format!("[control] could not save device.json: {e}"));
                    }
                    settings::clear_pair_code();
                    debug_log(&format!("[control] paired device {device_id}"));
                }
                debug_log(&format!(
                    "[control] connected to Control (device {device_id})"
                ));
                backoff = BACKOFF_MIN;
                set_state(LinkState::Connected, Some(&cfg.url));
                let started = generation();
                let reason = session::run(ws, game.clone());
                debug_log(&format!("[control] session ended: {reason}"));
                if generation() != started {
                    continue;
                }
                set_state(
                    LinkState::Retrying { error: reason.to_string(), retry_secs: BACKOFF_MIN.as_secs() },
                    Some(&cfg.url),
                );
                pause(jitter(BACKOFF_MIN));
            }
            Outcome::Rejected { code, message } => {
                debug_log(&format!("[control] Control refused ({code}): {message}"));
                set_state(
                    LinkState::Rejected { code: code.clone(), message: message.clone() },
                    Some(&cfg.url),
                );
                if pairing {
                    settings::clear_pair_code();
                } else if code == "unauthorized" {
                    settings::forget_device();
                }
                wait_settings_change(settings::settings_mtime());
            }
            Outcome::Failed(e) => {
                debug_log(&format!(
                    "[control] {e}; retrying in {} s",
                    backoff.as_secs()
                ));
                set_state(
                    LinkState::Retrying { error: e.to_string(), retry_secs: backoff.as_secs() },
                    Some(&cfg.url),
                );
                if pause(jitter(backoff)) {
                    backoff = BACKOFF_MIN;
                } else {
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
