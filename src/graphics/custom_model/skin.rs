use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::{fit, gltf, PartFile, Plain, FACE, MAIN, SHADE, SPECS};

pub(super) const INFO: &str = "skin.json";
const MODEL: &str = "model.glb";
const FORMAT: u64 = 1;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const MAX_SIDE: u32 = 8192;
const MAX_NAME: usize = 80;

const GROUPS: [(&str, &[&str]); 4] =
    [("Head", &["M_Hair", "M_Face", "M_Cheek"]), ("Body", &["M_Body"]), ("Tail", &["M_Tail"]), ("Ears", &[])];
const HEAD: usize = 0;
const EARS: usize = 3;

#[derive(Clone, Debug)]
pub(crate) struct Info {
    pub(crate) name: String,
    pub(crate) author: String,
    pub(crate) character: String,
    pub(crate) all_outfits: bool,
    hide: Vec<String>,
    model: Option<String>,
}

pub(crate) struct Skin {
    pub(crate) info: Info,
    pub(crate) unused: Vec<String>,
    pub(super) parts: Vec<PartFile>,
    off: [AtomicBool; GROUPS.len()],
}

pub(crate) fn code(character: &str) -> String {
    character.replace("_dress", " dress ").replace("_mini", " (mini)")
}

fn short(mesh: &str) -> String {
    mesh.trim_start_matches("M_").to_ascii_lowercase()
}

fn is_character(name: &str) -> bool {
    (name.starts_with("chr") || name.starts_with("mob")) && name.contains("_dress") && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(super) fn who(character: &str) -> &str {
    character.split('_').next().unwrap_or_default()
}

fn is_mini(character: &str) -> bool {
    character.ends_with("_mini")
}

fn picture_error(png: &[u8]) -> Option<&'static str> {
    let side = |at: usize| png.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    match (png.starts_with(PNG), side(16), side(20)) {
        (true, Some(w), Some(h)) if w.max(h) > MAX_SIDE => Some("is over 8192 pixels wide or high"),
        (true, Some(1..), Some(1..)) => None,
        _ => Some("is not a PNG picture"),
    }
}

fn is_known(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SPECS.iter().flat_map(|s| s.materials).any(|(key, slots)| slots.iter().any(|s| name == format!("{key}{}.png", s.1)))
}

impl Info {
    pub(super) fn read(info: &[u8]) -> Result<Self, String> {
        let info: Value = serde_json::from_slice(info.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(info))
            .map_err(|e| format!("skin.json cannot be read: {e}"))?;
        let text = |key: &str| info[key].as_str().unwrap_or_default().trim().chars().take(MAX_NAME).collect::<String>();
        match info["format"].as_u64() {
            Some(FORMAT) => {}
            Some(n) if n > FORMAT => return Err(format!("skin.json has format {n}: this plugin only knows {FORMAT}")),
            _ => return Err(format!("skin.json needs \"format\": {FORMAT}")),
        }
        let character = text("character");
        if !is_character(&character) {
            return Err("skin.json needs \"character\", for example \"chr1062_00_dress106201\"".to_owned());
        }
        let all_outfits = match &info["outfits"] {
            Value::Null => false,
            Value::String(s) if s == "all" => true,
            _ => return Err("\"outfits\" in skin.json can only be \"all\"".to_owned()),
        };
        if all_outfits && is_mini(&character) {
            return Err("\"outfits\": \"all\" does not work with a mini character".to_owned());
        }
        let hide: Vec<String> = match &info["hide"] {
            Value::Null => Vec::new(),
            Value::Array(list) => list.iter().map(|v| v.as_str().unwrap_or("?").to_owned()).collect(),
            _ => return Err("\"hide\" in skin.json must be a list, for example [\"tail\"]".to_owned()),
        };
        if let Some(wrong) = hide.iter().find(|h| !SPECS.iter().any(|s| short(s.mesh) == **h)) {
            let known: Vec<String> = SPECS.iter().map(|s| short(s.mesh)).collect();
            return Err(format!("\"hide\" in skin.json has \"{wrong}\": use {}", known.join(", ")));
        }
        let name = Some(text("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| code(&character));
        let model = Some(text("model")).filter(|n| !n.is_empty());
        Ok(Self { name, author: text("author"), character, all_outfits, hide, model })
    }

    pub(super) fn needs(&self, file: &str) -> bool {
        file.eq_ignore_ascii_case(self.model.as_deref().unwrap_or(MODEL)) || is_known(file)
    }

    pub(super) fn covers(&self, character: &str) -> bool {
        self.character == character || (self.all_outfits && !is_mini(character) && who(&self.character) == who(character))
    }

    pub(super) fn meets(&self, other: &Info) -> bool {
        self.covers(&other.character) || other.covers(&self.character)
    }
}

impl Skin {
    pub(super) fn new(info: Info, files: &[(String, Vec<u8>)]) -> Result<Self, String> {
        let find = |name: &str| files.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, b)| b.as_slice());
        let model_name = info.model.as_deref().unwrap_or(MODEL);
        let model = find(model_name);
        if model.is_none() && info.model.is_some() {
            return Err(format!("{model_name} from skin.json is not in the folder"));
        }
        for (name, bytes) in files.iter().filter(|(n, _)| is_known(n)) {
            if let Some(e) = picture_error(bytes) {
                return Err(format!("{name} {e}"));
            }
        }

        let mut parts = Vec::new();
        for (i, spec) in SPECS.iter().enumerate() {
            if info.hide.contains(&short(spec.mesh)) {
                parts.push(PartFile { spec: i, hidden: true, mesh: None, earless: None, pictures: Vec::new() });
                continue;
            }
            let mesh = match model {
                Some(b) => gltf::parse(b, spec.mesh, spec.materials.len()).map_err(|e| format!("{model_name}, {}: {e}", spec.mesh))?,
                None => None,
            };
            let ears = match (model, &mesh) {
                (Some(b), Some(_)) if spec.mesh == FACE => gltf::parse(b, gltf::EARS, 1).map_err(|e| format!("{model_name}, {}: {e}", gltf::EARS))?,
                _ => None,
            };
            let (mesh, earless) = match (mesh, ears) {
                (Some(face), Some(ears)) => (Some(face.with(&ears)), Some(face)),
                (mesh, _) => (mesh, None),
            };
            let pictures: Vec<Vec<Option<Vec<u8>>>> = spec
                .materials
                .iter()
                .enumerate()
                .map(|(m, (key, slots))| {
                    let beside = |ending: &str| find(&format!("{key}{ending}.png")).map(<[u8]>::to_vec);
                    let group = mesh.as_ref().and_then(|p| p.groups.get(m));
                    let tint = |shade: f64| {
                        let [r, g, b] = group.map_or([1.0; 3], |g| g.color).map(|c| (srgb(c) * shade * 255.0).round() as u8);
                        fit::plain_png([r, g, b, 255])
                    };
                    let main = beside(MAIN.1).or_else(|| group.and_then(|g| g.image.clone()));
                    let plain = |plain: Plain| match plain {
                        Plain::Main => main.clone().unwrap_or_else(|| tint(1.0)),
                        Plain::Shade => main.clone().unwrap_or_else(|| tint(SHADE)),
                        Plain::Color(c) => fit::plain_png(c),
                    };
                    slots.iter().map(|(_, ending, p)| beside(ending).or_else(|| mesh.as_ref().map(|_| plain(*p)))).collect()
                })
                .collect();
            if mesh.is_some() || pictures.iter().flatten().any(Option::is_some) {
                parts.push(PartFile { spec: i, hidden: false, mesh, earless, pictures });
            }
        }
        if parts.is_empty() {
            return Err(format!("the folder has no {MODEL} and no picture: there is nothing to show"));
        }

        Ok(Self { info, unused: Vec::new(), parts, off: Default::default() })
    }

    pub(super) fn pictures(&self) -> impl Iterator<Item = &Vec<u8>> {
        self.parts.iter().flat_map(|p| p.pictures.iter().flatten().flatten())
    }

    fn has(&self, group: usize) -> bool {
        self.parts.iter().any(|p| GROUPS[group].1.contains(&SPECS[p.spec].mesh) || (group == EARS && p.earless.is_some()))
    }

    pub(crate) fn groups(&self) -> Vec<(usize, &'static str, bool)> {
        (0..GROUPS.len()).filter(|g| self.has(*g)).map(|g| (g, GROUPS[g].0, !self.off[g].load(Ordering::Relaxed))).collect()
    }

    pub(crate) fn usable(&self, group: usize) -> bool {
        group != EARS || !self.off[HEAD].load(Ordering::Relaxed)
    }

    pub(super) fn own_ears(&self) -> bool {
        self.has(EARS) && self.off[EARS].load(Ordering::Relaxed)
    }

    pub(super) fn turn(&self, group: usize, on: bool) {
        self.off[group].store(!on, Ordering::Relaxed);
    }

    pub(super) fn worn(&self) -> Vec<&PartFile> {
        let off = |p: &PartFile| {
            GROUPS.iter().zip(&self.off).any(|(g, off)| g.1.contains(&SPECS[p.spec].mesh) && off.load(Ordering::Relaxed))
        };
        self.parts.iter().filter(|p| !off(p)).collect()
    }

    pub(super) fn off(&self) -> Vec<String> {
        GROUPS.iter().zip(&self.off).filter(|(_, off)| off.load(Ordering::Relaxed)).map(|(g, _)| g.0.to_owned()).collect()
    }

    pub(super) fn turn_off(&self, names: &[String]) {
        GROUPS.iter().zip(&self.off).for_each(|(g, off)| off.store(names.iter().any(|n| n == g.0), Ordering::Relaxed));
    }
}

fn srgb(c: f64) -> f64 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}
