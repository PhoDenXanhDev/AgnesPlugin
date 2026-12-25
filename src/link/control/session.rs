use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::link::protocol::{self, ErrorCode, ProtoError, Request};
use crate::link::race_live;
use crate::link::relay::{self, RunState};

pub(crate) const READ_POLL: Duration = Duration::from_millis(20);
const OUTBOX: usize = 256;
const MAX_INFLIGHT: usize = 8;
const STATUS_POLL_IDLE: Duration = Duration::from_millis(1000);
const STATUS_POLL_WATCHING: Duration = Duration::from_millis(250);
const STATUS_MAX_SILENCE: Duration = Duration::from_secs(60);
const SNAPSHOT_MIN_GAP: Duration = Duration::from_millis(500);
const SNAPSHOT_EVERY_DEFAULT_MS: u64 = 1500;
const SNAPSHOT_EVERY_MAX_MS: u64 = 10_000;
const RACE_CLOCK_EVERY: Duration = Duration::from_millis(500);

const RACE_LEAVE_AFTER: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(3)
};
const PING_EVERY: Duration = Duration::from_secs(30);
const DEAD_AFTER: Duration = Duration::from_secs(90);

pub(crate) type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

pub(crate) trait Game: Send + Sync + 'static {
    fn state(&self, since: u64) -> Value;
    fn run(&self, req: &Request) -> Result<Value, ProtoError>;

    fn race_time(&self) -> Option<f32> {
        None
    }
}

pub(crate) struct RealGame;

impl Game for RealGame {
    fn state(&self, since: u64) -> Value {
        crate::game_ui::controller_state(since)
    }
    fn run(&self, req: &Request) -> Result<Value, ProtoError> {
        crate::link::dispatch::run(req)
    }
    fn race_time(&self) -> Option<f32> {
        crate::game_ui::race_time()
    }
}

struct Session<G: Game> {
    ws: Ws,
    game: Arc<G>,
    tx: SyncSender<String>,
    inflight: Arc<AtomicUsize>,
    watching: bool,
    snapshot_busy: Arc<AtomicBool>,
    last_seq: u64,
    last_status: Instant,
    last_snapshot: Instant,
    snapshot_seq: u64,
    snapshot_every: Option<Duration>,
    snapshot_now: bool,

    sent_race_id: u64,

    live_race_id: u64,
    last_race_clock: Instant,
    race_clock_busy: Arc<AtomicBool>,
    race_clock_running: Arc<AtomicBool>,

    was_in_race: bool,

    off_race_since: Option<Instant>,

    last_in_race: bool,
}

impl<G: Game> Session<G> {
    fn send(&mut self, text: String) -> Result<(), String> {
        self.ws
            .send(Message::Text(text))
            .map_err(|e| format!("send failed: {e}"))
    }

    /// Main session loop: reads requests, runs them and sends results and events until the link drops.
    fn serve(&mut self, rx: &Receiver<String>) -> String {
        let mut next_status = Instant::now();
        let mut last_rx = Instant::now();
        let mut next_ping = Instant::now() + PING_EVERY;
        let generation = super::generation();
        loop {
            if crate::runtime::is_shutting_down() {
                return "game is quitting".into();
            }
            if super::generation() != generation {
                return "settings changed on the overlay".into();
            }
            while let Ok(text) = rx.try_recv() {
                if let Err(e) = self.send(text) {
                    return e;
                }
            }
            let now = Instant::now();
            if now >= next_status {
                next_status = now
                    + if self.watching {
                        STATUS_POLL_WATCHING
                    } else {
                        STATUS_POLL_IDLE
                    };
                if let Err(e) = self.poll_status() {
                    return e;
                }
            }
            if now >= next_ping {
                next_ping = now + PING_EVERY;
                if self.ws.send(Message::Ping(Vec::new())).is_err() {
                    return "ping failed".into();
                }
            }
            if now.duration_since(last_rx) > DEAD_AFTER {
                return format!("Control silent for more than {} s", DEAD_AFTER.as_secs());
            }
            match self.ws.read() {
                Ok(msg) => {
                    last_rx = Instant::now();
                    match msg {
                        Message::Text(text) => {
                            if let Err(e) = self.handle(&text) {
                                return e;
                            }
                        }
                        Message::Close(_) => return "Control closed the connection".into(),
                        _ => {}
                    }
                }
                Err(e) if is_timeout(&e) => {}
                Err(e) => return format!("connection lost: {e}"),
            }
            match self.ws.flush() {
                Ok(()) => {}
                Err(e) if is_timeout(&e) => {}
                Err(e) => return format!("connection lost: {e}"),
            }
        }
    }

    /// Sends the status when it changes or after a long silence, and snapshots while someone is watching.
    fn poll_status(&mut self) -> Result<(), String> {
        let state = self.game.state(self.last_seq);
        let seq = state.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let changed = seq != self.last_seq;
        if changed || self.last_status.elapsed() >= STATUS_MAX_SILENCE {
            self.last_seq = seq;
            self.last_status = Instant::now();
            let data = json!({
                "seq": seq,
                "screen": state.get("screen").cloned().unwrap_or(Value::Null),
                "busy": state.get("busy").cloned().unwrap_or(Value::Bool(false)),
                "game_locked": state.get("game_locked").cloned().unwrap_or(Value::Bool(false)),
                "blocked": state.get("blocked").cloned().unwrap_or(Value::Bool(false)),
                "dialogs": state.get("dialogs").cloned().unwrap_or(json!([])),
                "events": state.get("events").cloned().unwrap_or(json!([])),
                "mihono": relay::mihono_status(),
            });
            self.send(protocol::event("status", data))?;
        }

        let screen = state.get("screen").unwrap_or(&Value::Null);
        let in_race = race_live::in_race_screen(screen);
        if in_race != self.last_in_race {
            self.last_in_race = in_race;
            crate::telemetry::debug_log(&format!(
                "[race_live] {} Race screen: {}",
                if in_race { "on" } else { "off" },
                race_live::screen_names(screen)
            ));
        }
        if in_race {
            self.was_in_race = true;
            self.off_race_since = None;
        } else if self.was_in_race {
            let busy = state.get("busy").and_then(Value::as_bool).unwrap_or(false);
            if busy || !race_live::screen_known(screen) {
                self.off_race_since = None;
            } else if self
                .off_race_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= RACE_LEAVE_AFTER
            {
                self.was_in_race = false;
                self.off_race_since = None;
                crate::telemetry::debug_log(&format!(
                    "[race_live] race #{} ended: {}",
                    self.live_race_id,
                    race_live::screen_names(screen)
                ));

                if let Some(event) = race_live::end(std::mem::take(&mut self.live_race_id)) {
                    self.send(event)?;
                }
            }
        }
        if in_race {
            if let Some((race_id, event)) = race_live::latest() {
                if race_id != self.sent_race_id {
                    self.sent_race_id = race_id;
                    self.live_race_id = race_id;
                    self.send(event)?;
                }
            }
        }
        let clock_running = self.race_clock_running.load(Ordering::Acquire);
        if self.watching
            && (self.was_in_race || clock_running)
            && self.last_race_clock.elapsed() >= RACE_CLOCK_EVERY
            && !self.race_clock_busy.swap(true, Ordering::AcqRel)
        {
            self.last_race_clock = Instant::now();
            let (game, tx) = (self.game.clone(), self.tx.clone());
            let (busy, running) = (
                self.race_clock_busy.clone(),
                self.race_clock_running.clone(),
            );
            let race_id = self.live_race_id;
            let _ = std::thread::Builder::new()
                .name("agnes-race-clock".into())
                .spawn(move || {
                    let time =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| game.race_time()))
                            .ok()
                            .flatten();

                    if time.is_some() || running.swap(false, Ordering::AcqRel) {
                        running.store(time.is_some(), Ordering::Release);
                        let _ = tx.try_send(race_live::clock_event(race_id, time));
                    }
                    busy.store(false, Ordering::Release);
                });
        }
        let due = self.snapshot_now
            || match self.snapshot_every {
                Some(every) => self.last_snapshot.elapsed() >= every,
                None => {
                    seq != self.snapshot_seq && self.last_snapshot.elapsed() >= SNAPSHOT_MIN_GAP
                }
            };
        if self.watching && due && !self.snapshot_busy.swap(true, Ordering::AcqRel) {
            self.snapshot_now = false;
            self.snapshot_seq = seq;
            self.last_snapshot = Instant::now();
            let (game, tx, busy) = (
                self.game.clone(),
                self.tx.clone(),
                self.snapshot_busy.clone(),
            );
            let req = Request {
                id: 0,
                kind: "snapshot".into(),
                payload: Value::Null,
            };
            let _ = std::thread::Builder::new()
                .name("agnes-control-snap".into())
                .spawn(move || {
                    if let Ok(Ok(data)) =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| game.run(&req)))
                    {
                        let _ = tx.try_send(protocol::event("snapshot", data));
                    }
                    busy.store(false, Ordering::Release);
                });
        }
        Ok(())
    }

    /// Runs one Control request. UI actions are refused while a Mihono macro runs, and game commands go to
    /// their own thread so the session keeps answering.
    fn handle(&mut self, text: &str) -> Result<(), String> {
        let req = match protocol::parse(text) {
            Ok(r) => r,
            Err(e) => return self.send(protocol::err(&e)),
        };
        let reply = |code, msg: &str| protocol::err(&ProtoError::new(req.id, code, msg));
        match req.kind.as_str() {
            "ping" => self.send(protocol::ok(req.id, json!({ "pong": true }))),
            "watch_start" | "watch_stop" => {
                self.watching = req.kind == "watch_start";
                if self.watching {
                    self.snapshot_every = snapshot_every(&req.payload);
                }
                self.snapshot_now = self.watching;
                let interval_ms = self.snapshot_every.map_or(0, |d| d.as_millis() as u64);
                self.send(protocol::ok(
                    req.id,
                    json!({ "watching": self.watching, "interval_ms": interval_ms }),
                ))
            }
            "mihono" => match relay::forward_to_mihono(req.id, req.payload.clone()) {
                Ok(()) => Ok(()),
                Err(e) => self.send(protocol::err(&e)),
            },
            "act" | "tap" | "home_swipe" if locked(relay::run_state(), &req.payload) => {
                self.send(reply(
                    ErrorCode::LockedByRun,
                    "Mihono is running a macro; stop or pause it first",
                ))
            }

            "state" | "snapshot" | "system" | "system_cleanup" | "act" | "tap" | "home_swipe"
            | "query" | "agnes_request" | "agnes_request_vars" => {
                if self.inflight.load(Ordering::Acquire) >= MAX_INFLIGHT {
                    return self.send(reply(ErrorCode::Busy, "too many commands running"));
                }
                self.inflight.fetch_add(1, Ordering::AcqRel);
                let (game, tx, inflight) =
                    (self.game.clone(), self.tx.clone(), self.inflight.clone());
                let id = req.id;
                let spawned = std::thread::Builder::new()
                    .name("agnes-control-cmd".into())
                    .spawn(move || {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            game.run(&req)
                        }))
                        .unwrap_or_else(|_| {
                            Err(ProtoError::new(
                                id,
                                ErrorCode::Failed,
                                "panic while running the command",
                            ))
                        });
                        let text = match result {
                            Ok(data) => protocol::ok(id, data),
                            Err(e) => protocol::err(&e),
                        };
                        let _ = tx.send(text);
                        inflight.fetch_sub(1, Ordering::AcqRel);
                    });
                if spawned.is_err() {
                    self.inflight.fetch_sub(1, Ordering::AcqRel);
                    return self.send(protocol::err(&ProtoError::new(
                        id,
                        ErrorCode::Failed,
                        "could not create the thread",
                    )));
                }
                Ok(())
            }
            other => self.send(reply(
                ErrorCode::UnknownType,
                &format!("unsupported command: {other}"),
            )),
        }
    }
}

pub(crate) fn snapshot_every(payload: &Value) -> Option<Duration> {
    let ms = payload
        .get("interval_ms")
        .and_then(Value::as_u64)
        .unwrap_or(SNAPSHOT_EVERY_DEFAULT_MS);
    if ms == 0 {
        return None;
    }
    Some(Duration::from_millis(ms.clamp(
        SNAPSHOT_MIN_GAP.as_millis() as u64,
        SNAPSHOT_EVERY_MAX_MS,
    )))
}

pub(crate) fn set_read_timeout(ws: &Ws, d: Duration) {
    let _ = match ws.get_ref() {
        MaybeTlsStream::Plain(s) => s.set_read_timeout(Some(d)),
        MaybeTlsStream::NativeTls(t) => t.get_ref().set_read_timeout(Some(d)),
        _ => Ok(()),
    };
}

pub(crate) fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

pub(crate) fn locked(state: RunState, payload: &Value) -> bool {
    match state {
        RunState::Idle => false,
        RunState::Paused => payload.get("dialog_response").and_then(Value::as_bool) != Some(true),
        RunState::Running => true,
    }
}

pub(crate) fn run<G: Game>(ws: Ws, game: Arc<G>) -> String {
    let (tx, rx): (SyncSender<String>, Receiver<String>) = sync_channel(OUTBOX);
    set_read_timeout(&ws, READ_POLL);
    relay::set_control(Some(tx.clone()));
    let mut s = Session {
        ws,
        game,
        tx,
        inflight: Arc::new(AtomicUsize::new(0)),
        watching: false,
        snapshot_busy: Arc::new(AtomicBool::new(false)),
        last_seq: 0,
        last_status: Instant::now() - STATUS_MAX_SILENCE,
        last_snapshot: Instant::now(),
        snapshot_seq: 0,
        snapshot_every: snapshot_every(&Value::Null),
        snapshot_now: false,
        sent_race_id: 0,
        live_race_id: 0,
        last_race_clock: Instant::now(),
        race_clock_busy: Arc::new(AtomicBool::new(false)),
        race_clock_running: Arc::new(AtomicBool::new(false)),
        was_in_race: false,
        off_race_since: None,
        last_in_race: false,
    };
    let reason = s.serve(&rx);
    relay::set_control(None);
    let _ = s.ws.close(None);
    let _ = s.ws.flush();
    reason
}

#[cfg(test)]
mod tests;
