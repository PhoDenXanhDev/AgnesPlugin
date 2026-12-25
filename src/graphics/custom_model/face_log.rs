use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::super::skeleton::{self, glb::mul, native, objects, Reader};
use super::{part_renderer, resolve, subject_on_main, Unity, EYE_NUMBERS, NONE, SPECS};
use crate::telemetry::debug_log;

const FACE: &str = "M_Face";
const HEAD: &str = "Head";
const SECONDS: u64 = 60;
const EVERY: Duration = Duration::from_millis(12);
const MAX_POSES: usize = 1500;
const MOVED: f32 = 0.0005;
const TURNED: f32 = 0.02;

static BUSY: AtomicBool = AtomicBool::new(false);
static LEFT: AtomicU32 = AtomicU32::new(0);
static SEEN: AtomicU32 = AtomicU32::new(0);
const GROUPS: [(&str, &str); 4] = [("eyelids", "Eye_up"), ("gaze", "Eye_"), ("brows", "Eyebrow"), ("mouth", "Mouth_")];
static RESULT: Mutex<Option<Result<String, String>>> = Mutex::new(None);

pub(super) fn is_face(bone: &str) -> bool {
    bone != "Neck" && !["Sp_", "Ear_"].iter().any(|s| bone.starts_with(s))
}

pub(super) fn moved(names: &[String], a: &Pose, b: &Pose) -> u32 {
    let far = |i: usize| a.bones[i][9..].iter().zip(&b.bones[i][9..]).any(|(a, b)| (a - b).abs() > 2.0 * MOVED);
    let group = |name: &str| match name {
        "Eye_L" | "Eye_R" => Some(1),
        _ => GROUPS.iter().enumerate().position(|(i, g)| i != 1 && name.starts_with(g.1)),
    };
    (0..names.len()).filter(|i| far(*i)).filter_map(|i| group(&names[i])).fold(0, |bits, g| bits | 1 << g)
}

struct Face {
    unity: Unity,
    character: String,
    model: usize,
    head: u32,
    bones: Vec<u32>,
    names: Vec<String>,
    eye: u32,
}

unsafe impl Send for Face {}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Pose {
    pub(super) bones: Vec<[f32; 12]>,
    pub(super) eyes: Vec<f32>,
}

impl Pose {
    pub(super) fn differs(&self, other: &Self) -> bool {
        let far = |a: &[f32], b: &[f32], limit: f32| a.iter().zip(b).any(|(a, b)| (a - b).abs() > limit);
        far(&self.eyes, &other.eyes, TURNED)
            || self.bones.iter().zip(&other.bones).any(|(a, b)| far(&a[9..], &b[9..], MOVED) || far(&a[..9], &b[..9], TURNED))
    }
}

impl Face {
    unsafe fn find() -> Result<Self, String> {
        let api = crate::telemetry::API;
        let unity = resolve(api.as_ref().ok_or("plugin not ready")?)?;
        let mut r = Reader::new(&unity.read);
        let (character, model) = subject_on_main(&r)?;
        let renderer = part_renderer(&r, model, FACE).ok_or("the character has no face")?;
        let list = objects(r.hold((unity.read.bones)(renderer, NONE)));
        let (mut head, mut bones, mut names) = (0, Vec::new(), Vec::new());
        for bone in list {
            let name = r.name(bone);
            if name == HEAD {
                head = unity.keep(bone);
            } else if is_face(&name) && r.alive(bone) {
                bones.push(unity.keep(bone));
                names.push(name);
            }
        }
        let spec = SPECS.iter().find(|s| s.mesh == FACE).ok_or("no face")?;
        let eye = unity.materials(&mut r, renderer, spec).get(1).map_or(0, |(_, m)| unity.keep(*m));
        drop(r);
        let face = Self { unity, character, model: native(model), head, bones, names, eye };
        if head == 0 {
            face.free();
            return Err("the face has no head bone".to_owned());
        }
        Ok(face)
    }

    unsafe fn pose(&self) -> Option<Pose> {
        let mut r = Reader::new(&self.unity.read);
        subject_on_main(&r).ok().filter(|(_, m)| native(*m) == self.model)?;
        let head = self.unity.get(&r, self.head)?;
        let to_head = r.matrix(r.f.world_to_local, head);
        let mut bones = Vec::with_capacity(self.bones.len());
        for bone in &self.bones {
            let m = mul(&to_head, &r.matrix(r.f.local_to_world, self.unity.get(&r, *bone)?));
            bones.push([0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14].map(|i| m[i] as f32));
        }
        let eyes = self.unity.get(&r, self.eye).map_or_else(Vec::new, |m| self.unity.eye_numbers(&mut r, m));
        Some(Pose { bones, eyes })
    }

    unsafe fn free(&self) {
        self.bones.iter().chain([&self.head, &self.eye]).for_each(|h| self.unity.free(*h));
    }
}

fn numbers(out: &mut String, list: &[f32]) {
    out.push('[');
    for (i, v) in list.iter().enumerate() {
        let _ = write!(out, "{}{:.5}", if i > 0 { "," } else { "" }, if v.is_finite() { *v } else { 0.0 });
    }
    out.push(']');
}

pub(super) fn write(character: &str, names: &[String], samples: usize, poses: &[(f32, Pose)]) -> String {
    let head = serde_json::json!({
        "character": character,
        "space": "Unity, seen from the Head bone: x, y and z column, then the place",
        "samples": samples,
        "eyes": EYE_NUMBERS[0],
        "bones": names,
    });
    let mut out = head.to_string();
    out.pop();
    out.push_str(",\"poses\":[");
    for (i, (time, pose)) in poses.iter().enumerate() {
        let _ = write!(out, "{}\n{{\"t\":{time:.2},\"eyes\":", if i > 0 { "," } else { "" });
        numbers(&mut out, &pose.eyes);
        out.push_str(",\"m\":[");
        for (k, bone) in pose.bones.iter().enumerate() {
            if k > 0 {
                out.push(',');
            }
            numbers(&mut out, bone);
        }
        out.push_str("]}");
    }
    out.push_str("\n]}\n");
    out
}

fn record() -> Result<String, String> {
    let face = crate::runtime::run_on_main(|| unsafe { Face::find() }, 5000)??;
    let (character, names, face) = (face.character.clone(), face.names.clone(), Arc::new(Mutex::new(face)));
    let mut early = "";
    let start = Instant::now();
    let (mut poses, mut samples): (Vec<(f32, Pose)>, usize) = (Vec::new(), 0);
    while start.elapsed().as_secs() < SECONDS {
        LEFT.store((SECONDS - start.elapsed().as_secs()) as u32, Ordering::Relaxed);
        let from = face.clone();
        let pose = crate::runtime::run_on_main(move || unsafe { from.lock().unwrap_or_else(|e| e.into_inner()).pose() }, 5000);
        match pose {
            Ok(Some(pose)) => {
                samples += 1;
                if let Some((_, first)) = poses.first() {
                    SEEN.fetch_or(moved(&names, first, &pose), Ordering::Relaxed);
                }
                if poses.len() < MAX_POSES && poses.iter().rev().all(|(_, p)| p.differs(&pose)) {
                    poses.push((start.elapsed().as_secs_f32(), pose));
                }
            }
            Ok(None) => {
                early = "Stopped early: the character changed or left. ";
                break;
            }
            Err(_) if !crate::runtime::is_shutting_down() => {}
            Err(e) => return Err(e),
        }
        std::thread::sleep(EVERY);
    }
    crate::runtime::post_to_main(move || unsafe { face.lock().unwrap_or_else(|e| e.into_inner()).free() });
    if poses.is_empty() {
        return Err("the character left before anything was measured".to_owned());
    }
    let path = skeleton::folder().join(format!("{character}_face.json"));
    std::fs::create_dir_all(skeleton::folder())
        .and_then(|()| std::fs::write(&path, write(&character, &names, samples, &poses)))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    let text = format!("{early}Saved {} face poses out of {samples}, {} bones: {}", poses.len(), names.len(), path.display());
    debug_log(&format!("[custom] {text}"));
    Ok(text)
}

pub(crate) fn seen() -> (Vec<&'static str>, Vec<&'static str>) {
    let bits = SEEN.load(Ordering::Relaxed);
    let (yes, no): (Vec<_>, Vec<_>) = GROUPS.iter().enumerate().partition(|(i, _)| bits & (1 << i) != 0);
    (yes.iter().map(|(_, g)| g.0).collect(), no.iter().map(|(_, g)| g.0).collect())
}

pub(crate) fn left() -> Option<u32> {
    BUSY.load(Ordering::Acquire).then(|| LEFT.load(Ordering::Relaxed))
}

pub(crate) fn result() -> Option<Result<String, String>> {
    RESULT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(crate) fn start() {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    LEFT.store(SECONDS as u32, Ordering::Relaxed);
    SEEN.store(0, Ordering::Relaxed);
    *RESULT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let spawned = std::thread::Builder::new().name("agnes-face-log".into()).spawn(move || {
        let done = std::panic::catch_unwind(record).unwrap_or_else(|_| Err("Measuring failed.".to_owned()));
        *RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(done);
        BUSY.store(false, Ordering::Release);
    });
    if spawned.is_err() {
        BUSY.store(false, Ordering::Release);
    }
}
