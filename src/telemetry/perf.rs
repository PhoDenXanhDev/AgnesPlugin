//! Measures the plugin's main-thread cost.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const WRITE_COALESCE_MS: u64 = 250;

pub(crate) static HOOK_GET_SPEED: HookStat = HookStat::new("WorkSingleModeCharaData.get_Speed");
pub(crate) static HOOK_SELECT_TRAINING: HookStat =
    HookStat::new("TrainingStatusParameter.OnSelectTraining");
pub(crate) static HOOK_REMAIN_TURN: HookStat =
    HookStat::new("WorkSingleModeData.GetDisplayRemainTurnNum");
pub(crate) static HOOK_SKILL_STORE: HookStat = HookStat::new("SkillLearningViewController.Setup");
pub(crate) static HOOK_TP_RP: HookStat = HookStat::new("TpDisplaySet/RpDisplaySet.UpdateValue");
pub(crate) static HOOK_CAMPAIGN_LIST: HookStat = HookStat::new("Campaign list (icon / dialog)");
pub(crate) static HOOK_CAMPAIGN_MASTER: HookStat =
    HookStat::new("MasterDataManager campaign get/set");

pub(crate) static MAIN_JOBS: HookStat =
    HookStat::new("Plugin work on the main thread (Controller, snapshots…)");
pub(crate) static DIALOG_TRACE: HookStat = HookStat::new("Dialog Trace (snapshot / actions)");

static ALL: [&HookStat; 9] = [
    &HOOK_GET_SPEED,
    &HOOK_SELECT_TRAINING,
    &HOOK_REMAIN_TURN,
    &HOOK_SKILL_STORE,
    &HOOK_TP_RP,
    &HOOK_CAMPAIGN_LIST,
    &HOOK_CAMPAIGN_MASTER,
    &MAIN_JOBS,
    &DIALOG_TRACE,
];

static PENDING: Mutex<Option<HashMap<PathBuf, (Value, &'static str)>>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();
static WRITER_STARTED: AtomicBool = AtomicBool::new(false);
static QUEUED: AtomicU64 = AtomicU64::new(0);
static WRITES: AtomicU64 = AtomicU64::new(0);
static WRITE_BYTES: AtomicU64 = AtomicU64::new(0);
static WRITE_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) struct HookStat {
    pub(crate) name: &'static str,
    calls: AtomicU64,

    work: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
}

impl HookStat {
    pub(crate) const fn new(name: &'static str) -> Self {
        Self {
            name,
            calls: AtomicU64::new(0),
            work: AtomicU64::new(0),
            total_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
        }
    }

    pub(crate) fn time(&'static self) -> HookTimer {
        self.calls.fetch_add(1, Ordering::Relaxed);
        HookTimer {
            stat: self,
            start: Instant::now(),
        }
    }

    pub(crate) fn mark_work(&self) {
        self.work.fetch_add(1, Ordering::Relaxed);
    }

    fn record(&self, ns: u64) {
        self.total_ns.fetch_add(ns, Ordering::Relaxed);
        self.max_ns.fetch_max(ns, Ordering::Relaxed);
    }

    fn json(&self) -> Value {
        json!({
            "name": self.name,
            "calls": self.calls.load(Ordering::Relaxed),
            "work": self.work.load(Ordering::Relaxed),
            "total_us": self.total_ns.load(Ordering::Relaxed) / 1000,
            "max_us": self.max_ns.load(Ordering::Relaxed) / 1000,
        })
    }
}

pub(crate) struct HookTimer {
    stat: &'static HookStat,
    start: Instant,
}

impl Drop for HookTimer {
    fn drop(&mut self) {
        self.stat.record(self.start.elapsed().as_nanos() as u64);
    }
}

pub(crate) struct Throttle(AtomicU64);

impl Throttle {
    pub(crate) const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    pub(crate) fn ready(&self, every_ms: u64) -> bool {
        let now = super::now_millis();
        let last = self.0.load(Ordering::Relaxed);
        if now.saturating_sub(last) < every_ms {
            return false;
        }
        self.0
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }
}

pub(crate) fn queue_json_write(path: PathBuf, value: Value, label: &'static str) {
    QUEUED.fetch_add(1, Ordering::Relaxed);
    {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        pending
            .get_or_insert_with(HashMap::new)
            .insert(path, (value, label));
    }
    WAKE.notify_one();
    if !WRITER_STARTED.swap(true, Ordering::AcqRel) {
        let spawned = std::thread::Builder::new()
            .name("AgnesPlugin writer".into())
            .spawn(writer_loop);
        if spawned.is_err() {
            WRITER_STARTED.store(false, Ordering::Release);
        }
    }
}

fn writer_loop() {
    loop {
        {
            let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            while pending.as_ref().map_or(true, HashMap::is_empty) {
                pending = WAKE.wait(pending).unwrap_or_else(|e| e.into_inner());
            }
        }

        std::thread::sleep(Duration::from_millis(WRITE_COALESCE_MS));
        let batch = PENDING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_default();
        for (path, (value, label)) in batch {
            let start = Instant::now();
            let bytes = super::write_json_file_sync(&path, &value, label);
            WRITE_NS.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
            if let Some(bytes) = bytes {
                WRITES.fetch_add(1, Ordering::Relaxed);
                WRITE_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
            }
        }
    }
}

pub(crate) fn perf_json() -> Value {
    json!({
        "hooks": ALL.iter().map(|h| h.json()).collect::<Vec<_>>(),
        "writes": {
            "queued": QUEUED.load(Ordering::Relaxed),
            "written": WRITES.load(Ordering::Relaxed),
            "bytes": WRITE_BYTES.load(Ordering::Relaxed),
            "total_us": WRITE_NS.load(Ordering::Relaxed) / 1000,
        },
    })
}

#[cfg(test)]
mod tests;
