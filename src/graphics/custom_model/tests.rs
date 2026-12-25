use serde_json::{json, Value};

use super::super::skeleton::glb::{from_trs, inverse, mirror_x, mul, Mat4, IDENTITY};
use super::fit::*;
use super::gltf::*;
use super::*;
use super::library::{put, read_all, read_skin, Entry, Settings};
use super::skin::Info;
use std::path::Path;

struct File {
    json: Value,
    bin: Vec<u8>,
}

impl File {
    fn floats(&mut self, kind: &str, items: &[f32]) -> usize {
        let bytes: Vec<u8> = items.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.add(kind, 5126, items.len(), &bytes)
    }

    fn add(&mut self, kind: &str, component: u32, numbers: usize, bytes: &[u8]) -> usize {
        let width = match kind { "SCALAR" => 1, "VEC2" => 2, "VEC3" => 3, "VEC4" => 4, _ => 16 };
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let view = self.json["bufferViews"].as_array().unwrap().len();
        let at = json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() });
        self.json["bufferViews"].as_array_mut().unwrap().push(at);
        self.bin.extend_from_slice(bytes);
        let list = self.json["accessors"].as_array_mut().unwrap();
        list.push(json!({ "bufferView": view, "componentType": component, "count": numbers / width, "type": kind }));
        list.len() - 1
    }

    fn bytes(&self) -> Vec<u8> {
        let mut text = serde_json::to_vec(&self.json).unwrap();
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut out = b"glTF\x02\0\0\0".to_vec();
        out.extend(((28 + text.len() + self.bin.len()) as u32).to_le_bytes());
        out.extend((text.len() as u32).to_le_bytes());
        out.extend(b"JSON");
        out.extend(&text);
        out.extend((self.bin.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(&self.bin);
        out
    }

    fn attributes(&mut self) -> &mut Value {
        &mut self.json["meshes"][0]["primitives"][0]["attributes"]
    }
}

fn sample() -> File {
    let mut f = File {
        json: json!({
            "asset": { "version": "2.0" }, "bufferViews": [], "accessors": [],
            "nodes": [
                { "name": "Armature", "children": [1, 4] },
                { "name": "Hip", "translation": [0, 1, 0], "children": [2, 3] },
                { "name": "Head", "translation": [0, 0.5, 0] },
                { "name": "Sp_Hi_Tail0_B_00", "translation": [0, 0, -0.1] },
                { "name": "M_Body.001", "mesh": 0, "skin": 0 },
            ],
            "meshes": [{ "name": "Mesh", "primitives": [{ "attributes": {}, "material": 0 }] }],
            "materials": [{ "pbrMetallicRoughness": { "baseColorFactor": [1.0, 0.0, 0.5, 1.0] } }],
        }),
        bin: Vec::new(),
    };
    let rest = |y: f32, z: f32| inverse(&from_trs([0.0, y, z], [0.0, 0.0, 0.0, 1.0], [1.0; 3])).unwrap();
    let binds: Vec<f32> = [rest(1.0, 0.0), rest(1.5, 0.0), rest(1.0, -0.1)].concat().iter().map(|v| *v as f32).collect();
    let bind = f.floats("MAT4", &binds);
    f.json["skins"] = json!([{ "joints": [1, 2, 3], "inverseBindMatrices": bind }]);
    let position = f.floats("VEC3", &[0.5, 1.5, 0.0, 0.0, 2.0, 0.0, -0.5, 1.5, 0.0]);
    let normal = f.floats("VEC3", &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let uv = f.floats("VEC2", &[0.0, 0.0, 0.5, 1.0, 1.0, 0.25]);
    let joints = f.add("VEC4", 5121, 12, &[1, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 0]);
    let weights = f.floats("VEC4", &[1.0, 0.0, 0.0, 0.0, 0.5, 1.5, 0.0, 0.0, 0.75, 0.25, 0.0, 0.0]);
    let indices = f.add("SCALAR", 5123, 3, &[0, 0, 1, 0, 2, 0]);
    f.json["meshes"][0]["primitives"][0]["indices"] = json!(indices);
    *f.attributes() =
        json!({ "POSITION": position, "NORMAL": normal, "TEXCOORD_0": uv, "JOINTS_0": joints, "WEIGHTS_0": weights });
    f
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    from_trs([x, y, z], [0.0, 0.0, 0.0, 1.0], [1.0; 3])
}

fn body() -> Target {
    Target {
        bones: vec!["Head".into(), "Hip".into()],
        bind: vec![inverse(&at(0.0, 1.5, 0.0)).unwrap(), inverse(&at(0.0, 1.0, 0.0)).unwrap()],
        to_model: IDENTITY,
    }
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

fn body_of(file: &[u8]) -> Result<Part, String> {
    parse(file, "M_Body", 1).map(|p| p.expect("the file has a body"))
}

fn error(f: &File) -> String {
    body_of(&f.bytes()).err().expect("the file must be refused")
}

#[test]
fn a_mesh_from_blender_lands_on_the_games_bones() {
    let part = body_of(&sample().bytes()).unwrap();
    assert_eq!(part.weights[1], [(1, 0.75), (0, 0.25)], "weights add up to 1, strongest first");
    let fitted = fit(&part, &body(), false).unwrap();
    assert!(near(fitted.positions[0], [-0.5, 1.5, 0.0]) && near(fitted.positions[1], [0.0, 2.0, 0.0]));
    assert_eq!(fitted.uvs, [[0.0, 1.0], [0.5, 0.0], [1.0, 0.75]]);
    assert_eq!(fitted.triangles, [[0, 2, 1]]);
    let corner = |i: usize| fitted.positions[fitted.triangles[0][i] as usize].map(f64::from);
    let (a, b, c) = (corner(0), corner(1), corner(2));
    let (u, v): ([f64; 3], [f64; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
    assert!((u[0] * v[1] - u[1] * v[0]) * f64::from(fitted.normals[0][2]) > 0.0, "the face looks along its normal");
    assert!(fitted.tangents.iter().zip(&fitted.normals).all(|(t, n)| (0..3).map(|i| t[i] * n[i]).sum::<f32>().abs() < 1e-6));
    assert_eq!(fitted.weights[0], BoneWeight { weights: [1.0, 0.0, 0.0, 0.0], bones: [0, 0, 0, 0] });
    assert_eq!(fitted.weights[1], BoneWeight { weights: [0.75, 0.25, 0.0, 0.0], bones: [0, 1, 0, 0] });
    assert_eq!(fitted.weights[2], BoneWeight { weights: [1.0, 0.0, 0.0, 0.0], bones: [1, 0, 0, 0] });
    assert_eq!(fitted.notes, ["not a bone of this part, its parent is used: Sp_Hi_Tail0_B_00"]);
}

#[test]
fn a_moved_armature_and_a_turned_renderer_change_nothing() {
    let straight = fit(&body_of(&sample().bytes()).unwrap(), &body(), false).unwrap();
    let mut moved = sample();
    moved.json["nodes"][0]["translation"] = json!([3.0, 0.0, 0.0]);
    let binds: Vec<f32> = [(1.0, 0.0), (1.5, 0.0), (1.0, -0.1)]
        .iter()
        .flat_map(|(y, z)| inverse(&mul(&at(3.0, 0.0, 0.0), &at(3.0, *y, *z))).unwrap().map(|v| v as f32))
        .collect();
    let bind = moved.floats("MAT4", &binds);
    moved.json["skins"][0]["inverseBindMatrices"] = json!(bind);
    let part = body_of(&moved.bytes()).unwrap();
    assert!((part.positions[0][0] + 2.5).abs() < 1e-6);
    assert!(fit(&part, &body(), false).unwrap().notes.iter().any(|n| n.starts_with("moved in Blender")));

    let h = std::f32::consts::FRAC_1_SQRT_2;
    let turned = from_trs([0.0, 0.2, 0.0], [h, 0.0, 0.0, h], [2.0; 3]);
    let mut target = body();
    target.bind = target.bind.iter().map(|b| mul(b, &turned)).collect();
    target.to_model = turned;
    let fitted = fit(&body_of(&sample().bytes()).unwrap(), &target, false).unwrap();
    for (p, q) in fitted.positions.iter().zip(&straight.positions) {
        let p = p.map(f64::from);
        let back: [f32; 3] =
            std::array::from_fn(|r| (turned[r] * p[0] + turned[4 + r] * p[1] + turned[8 + r] * p[2] + turned[12 + r]) as f32);
        assert!(near(back, *q));
    }
    assert_eq!(fitted.notes.len(), 1, "{:?}", fitted.notes);
}

#[test]
fn mistakes_are_named() {
    assert!(body_of(b"FBX").err().unwrap().contains(".glb"));
    let whole = sample().bytes();
    for cut in 0..whole.len() {
        let _ = body_of(&whole[..cut]);
    }
    let mut f = sample();
    f.json["nodes"][4]["name"] = json!("M_Hair");
    assert!(parse(&f.bytes(), "M_Body", 1).unwrap().is_none(), "the game keeps its body");
    assert!(parse(&f.bytes(), "M_Hair", 1).unwrap().is_some());
    f.json["nodes"][4]["name"] = json!("Anything");
    assert!(body_of(&f.bytes()).is_ok(), "a single mesh needs no special name");
    assert!(parse(&f.bytes(), "M_Hair", 1).unwrap().is_none(), "it is the body, nothing else");
    f.json["nodes"].as_array_mut().unwrap().push(json!({ "name": "Other", "mesh": 0, "skin": 0 }));
    assert_eq!(error(&f), "no mesh is called M_Body (found: Anything, Other)");
    for (key, text) in [("TEXCOORD_0", "UV"), ("JOINTS_0", "weights"), ("NORMAL", "normals")] {
        let mut f = sample();
        f.attributes().as_object_mut().unwrap().remove(key);
        assert!(error(&f).contains(text), "{key}");
    }
    let mut f = sample();
    let none = f.floats("VEC4", &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    f.attributes()["WEIGHTS_0"] = json!(none);
    assert_eq!(error(&f), "1 point(s) have no bone weight: paint them");
    let mut f = sample();
    f.json["nodes"][4].as_object_mut().unwrap().remove("skin");
    assert!(error(&f).contains("armature"));
    let mut f = sample();
    let second = f.json["meshes"][0]["primitives"][0].clone();
    f.json["meshes"][0]["primitives"].as_array_mut().unwrap().push(second);
    assert_eq!(body_of(&f.bytes()).unwrap().groups[0].triangles, [[0, 1, 2], [3, 4, 5]]);
    f.json["meshes"][0]["primitives"][1]["material"] = json!(1);
    assert!(error(&f).contains("2 materials"));

    let mut f = sample();
    f.json["nodes"][1]["name"] = json!("Pelvis");
    let part = body_of(&f.bytes()).unwrap();
    assert_eq!(fit(&part, &body(), false).err().unwrap(), "this outfit has no bone called Pelvis, Sp_Hi_Tail0_B_00");
    let mut part = body_of(&sample().bytes()).unwrap();
    part.positions.iter_mut().for_each(|p| *p = p.map(|v| v * 100.0));
    assert!(fit(&part, &body(), false).err().unwrap().contains("apply the scale"));
}

#[test]
fn five_bones_become_four() {
    let mut f = sample();
    let joints = f.add("VEC4", 5121, 12, &[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let weights = f.floats("VEC4", &[0.1, 0.05, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let first = f.floats("VEC4", &[0.3, 0.2, 0.2, 0.15, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    f.attributes()["JOINTS_1"] = json!(joints);
    f.attributes()["WEIGHTS_1"] = json!(weights);
    f.attributes()["WEIGHTS_0"] = json!(first);
    let part = body_of(&f.bytes()).unwrap();
    assert_eq!(part.weights[0].len(), 4);
    assert!((part.weights[0].iter().map(|w| w.1).sum::<f64>() - 1.0).abs() < 1e-9);
    assert_eq!(part.notes, ["1 point(s) had more than 4 bones: the 4 strongest are used"]);
}

#[test]
fn pictures_and_middle_values() {
    let png = plain_png([10, 20, 30, 255]);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(png[png.len() - 4..], [0xAE, 0x42, 0x60, 0x82]);
    assert_eq!(median(&[[1u8, 9], [3, 7], [2, 8]]), [2, 8]);
    assert_eq!(median::<2, f32>(&[]), [0.0, 0.0]);
}

fn read(files: &[(&str, &[u8])]) -> Result<Skin, String> {
    let files: Vec<(String, Vec<u8>)> = files.iter().map(|(n, b)| ((*n).to_owned(), b.to_vec())).collect();
    let info = files.iter().find(|f| f.0 == "skin.json").map(|f| f.1.clone()).unwrap();
    Skin::new(Info::read(&info)?, &files)
}

fn skins_folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("agnes-skins-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn put_skin(dir: &Path, folder: &str, character: &str, more: &str) {
    let dir = dir.join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("skin.json"), format!(r#"{{"format":1,"name":"{folder}","character":"{character}"{more}}}"#)).unwrap();
    std::fs::write(dir.join("model.glb"), sample().bytes()).unwrap();
}

const INFO: &[u8] = br#"{"format":1,"name":"Me","author":"A","character":"chr1062_00_dress106201"}"#;

fn wrong(files: &[(&str, &[u8])]) -> String {
    read(files).err().unwrap()
}

#[test]
fn a_skin_is_read_from_a_folder() {
    let dir = skins_folder("read");
    let (model, shade) = (sample().bytes(), plain_png([1, 2, 3, 255]));
    let marked = [b"\xEF\xBB\xBF", INFO].concat();
    for (name, bytes) in
        [("skin.json", &marked[..]), ("model.glb", &model), ("Shad_c.png", &shade), ("typo.png", b"not read"), ("me.blend", b"hi")]
    {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let skin = read_skin(&dir).unwrap();
    assert_eq!((skin.info.name.as_str(), skin.info.author.as_str(), skin.info.character.as_str()), ("Me", "A", "chr1062_00_dress106201"));
    assert_eq!(skin.unused, ["typo.png"]);
    let [body] = &skin.parts[..] else { panic!("{} parts", skin.parts.len()) };
    let picture = |i: usize| body.pictures[0][i].clone().unwrap();
    assert_eq!(picture(0), plain_png([255, 0, 188, 255]), "the material's color, as a picture");
    assert_eq!(picture(1), shade);
    assert_eq!(picture(2), plain_png([192, 0, 255, 255]));
    std::fs::remove_file(dir.join("skin.json")).unwrap();
    assert_eq!(read_skin(&dir).err().unwrap(), "no skin.json in this folder");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn many_skins_load_but_one_per_character() {
    let dir = skins_folder("many");
    put_skin(&dir, "me", "chr1062_00_dress106201", r#","outfits":"all""#);
    put_skin(&dir, "me_face", "chr1062_00_dress106201", r#","outfits":"all""#);
    put_skin(&dir, "Other", "chr1001_00_dress100101", "");
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    std::fs::write(dir.join("me.zip"), b"old").unwrap();
    let on = |list: &[Entry]| list.iter().filter(|e| e.skin.is_some()).map(|e| e.folder.clone()).collect::<Vec<_>>();

    let mut settings = Settings::default();
    let mut list = read_all(&dir, &settings).unwrap();
    assert_eq!(list.iter().map(|e| e.folder.as_str()).collect::<Vec<_>>(), ["empty", "me", "me_face", "Other"], "no .zip");
    assert_eq!(list[0].error.as_deref(), Some("no skin.json in this folder"));
    assert!(on(&list).is_empty() && list[1].error.is_none());

    settings.parts_off.insert("me_face".to_owned(), vec!["Body".to_owned()]);
    for folder in ["me", "Other", "me_face"] {
        put(&mut list, &mut settings, folder, read_skin(&dir.join(folder)));
    }
    assert_eq!(on(&list), ["me_face", "Other"], "me made room");
    assert_eq!(settings.loaded, ["me_face", "Other"]);
    assert_eq!(list[2].skin.as_ref().unwrap().groups(), [(1, "Body", false)], "as the user left it");

    put(&mut list, &mut settings, "me", Err("broken".to_owned()));
    assert_eq!((on(&list).len(), list[1].wanted, list[1].error.as_deref()), (2, false, Some("broken")));

    let saved = serde_json::to_value(&settings).unwrap();
    assert_eq!(saved, json!({"loaded": ["me_face", "Other"], "parts_off": {"me_face": ["Body"]}}));
    let mut settings: Settings = serde_json::from_value(saved).unwrap();
    std::fs::write(dir.join("Other/model.glb"), b"nothing").unwrap();
    settings.loaded.extend(["gone".to_owned(), "me".to_owned()]);
    let list = read_all(&dir, &settings).unwrap();
    assert_eq!(on(&list), ["me_face"]);
    assert_eq!(list[2].skin.as_ref().unwrap().off(), ["Body"]);
    assert!(list[3].wanted && list[3].error.as_ref().unwrap().starts_with("model.glb, "), "wanted again when it is repaired");
    assert_eq!((list[4].folder.as_str(), list[4].wanted, list[4].error.as_deref()), ("gone", true, Some("this folder is gone")));
    assert_eq!((list[1].wanted, list[1].error.as_deref()), (false, Some("me_face is loaded for the same character")));
    assert_eq!(serde_json::from_value::<Settings>(json!({})).unwrap(), Settings::default());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_skin_fits_only_its_character_and_outfit() {
    let model = sample().bytes();
    let skin = read(&[("skin.json", INFO), ("model.glb", &model)]).unwrap();
    assert!(skin.info.covers("chr1062_00_dress106201"));
    for other in ["chr1062_00_dress106202", "chr1001_00_dress100101", "chr1062_00_dress106201_mini", ""] {
        assert!(!skin.info.covers(other), "{other}");
    }
    assert_eq!(numbers("chr1062_00_dress106201_mini"), Some([(6, 1062), (14, 106201)]));
    assert_eq!(numbers("mob12_dress3"), None);
}

#[test]
fn a_skin_for_every_outfit_stays_with_its_character() {
    let model = sample().bytes();
    let read = |info: &str| super::tests::read(&[("skin.json", info.as_bytes()), ("model.glb", &model)]);
    let every = read(r#"{"format":1,"character":"chr1062_00_dress106201","outfits":"all"}"#).unwrap();
    for own in ["chr1062_00_dress106201", "chr1062_00_dress1", "chr1062_30_dress106230"] {
        assert!(every.info.covers(own), "{own}");
    }
    for other in ["chr1001_00_dress1", "chr10620_00_dress1", "chr1062_00_dress106201_mini", "chr1062_00_dress1_mini", ""] {
        assert!(!every.info.covers(other), "{other}");
    }
    let one = |character: &str| read(&format!(r#"{{"format":1,"character":"{character}"}}"#)).unwrap();
    assert!(every.info.meets(&one("chr1062_00_dress1").info) && one("chr1062_00_dress1").info.meets(&every.info));
    assert!(!every.info.meets(&one("chr1001_00_dress1").info) && !one("chr1062_00_dress1").info.meets(&one("chr1062_00_dress2").info));
    assert!(read(r#"{"format":1,"character":"chr1062_00_dress1","outfits":"some"}"#).is_err());
    assert!(read(r#"{"format":1,"character":"chr1062_00_dress1_mini","outfits":"all"}"#).is_err());
}

#[test]
fn parts_are_turned_on_and_off() {
    let (model, picture) = (sample().bytes(), plain_png([1, 2, 3, 255]));
    let info = br#"{"format":1,"name":"Me","character":"chr1062_00_dress106201","hide":["tail"]}"#;
    let again = || {
        let files: [(&str, &[u8]); 4] =
            [("skin.json", info), ("model.glb", &model), ("hair_diff.png", &picture), ("face_diff.png", &picture)];
        read(&files).unwrap()
    };
    let worn = |s: &Skin| s.worn().iter().map(|p| SPECS[p.spec].mesh).collect::<Vec<_>>();
    let skin = again();
    assert_eq!(skin.groups(), [(0, "Head", true), (1, "Body", true), (2, "Tail", true)]);
    assert_eq!(worn(&skin), ["M_Body", "M_Hair", "M_Face", "M_Tail"]);
    skin.turn(1, false);
    skin.turn(2, false);
    assert_eq!(worn(&skin), ["M_Hair", "M_Face"], "only the head");
    let again = again();
    again.turn_off(&skin.off());
    assert_eq!(again.groups(), [(0, "Head", true), (1, "Body", false), (2, "Tail", false)]);
    again.turn(0, false);
    assert!(worn(&again).is_empty());
    let body = read(&[("skin.json", INFO), ("model.glb", &model)]).unwrap();
    assert_eq!(body.groups(), [(1, "Body", true)], "no switch for what the skin leaves alone");
}

#[test]
fn ears_of_the_skin_can_make_room_for_the_characters_own() {
    let named = |name: &str| {
        let mut f = sample();
        f.json["nodes"].as_array_mut().unwrap().iter_mut().filter(|n| n["name"] == "M_Body").for_each(|n| n["name"] = name.into());
        f.json["meshes"][0]["name"] = name.into();
        f.bytes()
    };
    let face = parse(&named("M_Face"), "M_Face", 2).unwrap().unwrap();
    let ears = parse(&named("M_Ears"), "M_Ears", 1).unwrap().unwrap();
    let both = face.with(&ears);
    let count = face.positions.len();
    assert_eq!((both.positions.len(), both.bones.len()), (count * 2, face.bones.len()), "the same bones once");
    assert_eq!(both.groups[0].triangles.len(), face.groups[0].triangles.len() + ears.groups[0].triangles.len());
    assert_eq!(both.groups[0].triangles.last().unwrap()[0], ears.groups[0].triangles.last().unwrap()[0] + count as u32);
    assert_eq!(both.weights[count], ears.weights[0]);
    assert_eq!(both.groups[1].triangles, face.groups[1].triangles);

    let mut skin = read(&[("skin.json", INFO), ("model.glb", &sample().bytes())]).unwrap();
    assert!(!skin.own_ears());
    skin.parts.push(PartFile { spec: 2, hidden: false, mesh: Some(both), earless: Some(face), pictures: Vec::new() });
    assert_eq!(skin.groups(), [(0, "Head", true), (1, "Body", true), (3, "Ears", true)]);
    skin.turn(3, false);
    assert!(skin.own_ears() && skin.usable(3));
    assert_eq!(skin.worn().len(), 2, "the head stays");
    skin.turn(0, false);
    assert!(!skin.usable(3), "without the head there is nothing to choose");
}

#[test]
fn own_ears_are_found_in_the_hair() {
    let bones = ["Head".to_owned(), "Ear_01_L".to_owned()];
    let on = |bone: i32| BoneWeight { weights: [1.0, 0.0, 0.0, 0.0], bones: [bone, 0, 0, 0] };
    let ear = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
    let lock = [[5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [5.0, 1.0, 0.0]];
    let positions = [&lock[..], &ear[..]].concat();
    let weights: Vec<BoneWeight> = [0, 0, 0, 0, 1, 1, 1, 1, 0].map(on).to_vec();
    let corners = [0, 1, 2, 3, 4, 5, 6, 8, 7];
    let found = ears::find(&ears::Hair { positions: &positions, weights: &weights, bones: &bones }, &corners).unwrap();
    assert_eq!(found, ears::Ears { points: vec![3, 4, 5, 6, 8, 7], triangles: vec![0, 1, 2, 3, 4, 5] }, "the whole ear, no hair");
    assert_eq!(found.of(&positions)[0], positions[3]);

    let strip: Vec<[f32; 3]> = (0..12).map(|i| [i as f32, (i % 2) as f32, 0.0]).collect();
    let weights: Vec<BoneWeight> = (0..12).map(|i| on(i32::from(i > 8))).collect();
    let corners: Vec<i32> = (0..10).flat_map(|i| [i, i + 1, i + 2]).collect();
    let found = ears::find(&ears::Hair { positions: &strip, weights: &weights, bones: &bones }, &corners).unwrap();
    assert_eq!(found.points, [9, 10, 11]);
    let none = vec![on(0); 12];
    assert_eq!(ears::find(&ears::Hair { positions: &strip, weights: &none, bones: &bones }, &corners), None);
    assert_eq!(ears::find(&ears::Hair { positions: &strip, weights: &weights, bones: &bones }, &[0, 1, 99]), None);
}

#[test]
fn a_model_follows_the_bones_of_another_outfit() {
    let part = body_of(&sample().bytes()).unwrap();
    let same = fit(&part, &body(), false).unwrap();
    let again = fit(&part, &body(), true).unwrap();
    assert!(same.positions.iter().zip(&again.positions).all(|(a, b)| near(*a, *b)), "nothing moves on equal bones");
    let mut higher = body();
    higher.bind[1] = inverse(&at(0.0, 1.1, 0.0)).unwrap();
    let moved = fit(&part, &higher, true).unwrap();
    assert_eq!(moved.weights, same.weights);
    for ((a, b), w) in same.positions.iter().zip(&moved.positions).zip(&same.weights) {
        let hip: f32 = (0..4).filter(|k| w.bones[*k] == 1).map(|k| w.weights[k]).sum();
        assert!(near([a[0], a[1] + 0.1 * hip, a[2]], *b), "{a:?} {b:?} {hip}");
    }
    assert!(moved.notes.iter().any(|n| n.starts_with("this outfit has these bones in another place")));
}

#[test]
fn a_wrong_skin_says_why() {
    let model = sample().bytes();
    let info = |text: &str| wrong(&[("skin.json", text.as_bytes()), ("model.glb", &model)]);
    assert!(wrong(&[("skin.json", INFO)]).contains("nothing to show"));
    assert!(wrong(&[("skin.json", INFO), ("model.glb", b"nothing")]).starts_with("model.glb, M_Body: "));
    assert!(wrong(&[("skin.json", INFO), ("model.glb", &model), ("shad_c.png", b"jpg")]).contains("not a PNG"));
    assert!(info("{").contains("cannot be read"));
    assert!(info("{}").contains("\"format\": 1"));
    assert!(info(r#"{"format":2}"#).contains("only knows 1"));
    assert!(info(r#"{"format":1,"character":"Cafe"}"#).contains("needs \"character\""));
    assert!(info(r#"{"format":1,"character":"chr1_00_dress2","hide":["wings"]}"#).contains("use body, hair, face, tail, cheek"));
    assert!(info(r#"{"format":1,"character":"chr1_00_dress2","model":"other.glb"}"#).contains("other.glb"));
}

#[test]
fn a_part_can_be_hidden() {
    let model = sample().bytes();
    let info = br#"{"format":1,"character":"chr1_00_dress2","hide":["tail"]}"#;
    let skin = read(&[("skin.json", info), ("model.glb", &model)]).unwrap();
    let parts: Vec<_> = skin.parts.iter().map(|p| (SPECS[p.spec].mesh, p.hidden, p.mesh.is_some())).collect();
    assert_eq!(parts, [("M_Body", false, true), ("M_Tail", true, false)]);
    assert_eq!(skin.info.name, "chr1_00 dress 2", "without a name");
    let nothing = Fitted::nothing();
    assert_eq!((nothing.positions.len(), nothing.weights.len(), nothing.triangles.len()), (1, 1, 0));
}

#[test]
fn face_poses_are_kept_once_and_saved() {
    let pose = |x: f32, turn: f32, eye: f32| {
        let mut bone = [0.0; 12];
        (bone[0], bone[9]) = (turn, x);
        face_log::Pose { bones: vec![[0.0; 12], bone], eyes: vec![eye, 0.0] }
    };
    let rest = pose(0.0, 1.0, 0.0);
    assert!(!rest.differs(&pose(0.0002, 1.01, 0.01)));
    assert!(rest.differs(&pose(0.0006, 1.0, 0.0)) && rest.differs(&pose(0.0, 0.9, 0.0)) && rest.differs(&pose(0.0, 1.0, 0.1)));
    assert!(["Eye_L", "Mouth_up_01_C", "Eyebrow_01_L", "Chin"].iter().all(|b| face_log::is_face(b)));
    assert!(!["Neck", "Sp_He_Hair0_C_00", "Ear_01_L"].iter().any(|b| face_log::is_face(b)));
    let far = pose(0.01, 1.0, 0.0);
    for (bone, bits) in [("Eye_up_01_L", 1), ("Eye_R", 2), ("Eyebrow_01_L", 4), ("Mouth_middle_L", 8), ("Chin", 0)] {
        assert_eq!(face_log::moved(&["Head".to_owned(), bone.to_owned()], &rest, &far), bits, "{bone}");
    }
    let names = ["Eye_L".to_owned(), "Mouth \"x\"".to_owned()];
    let text = face_log::write("chr1", &names, 9, &[(0.0, rest), (1.5, pose(0.01, f32::NAN, 0.0))]);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((&v["samples"], &v["bones"][1]), (&json!(9), &json!("Mouth \"x\"")));
    assert_eq!(v["poses"][1]["m"][1][9], json!(0.01));
    assert_eq!(v["poses"][1]["m"][1][0], json!(0.0), "never a broken number");
}

#[test]
fn a_face_has_skin_and_eyes() {
    let mut f = sample();
    f.json["nodes"][4]["name"] = json!("M_Face");
    let mut eyes = f.json["meshes"][0]["primitives"][0].clone();
    eyes["material"] = json!(1);
    f.json["meshes"][0]["primitives"].as_array_mut().unwrap().insert(0, eyes);
    f.json["materials"][0]["name"] = json!("skin");
    f.json["materials"].as_array_mut().unwrap().push(json!({ "name": "My_Eyes" }));
    let part = parse(&f.bytes(), "M_Face", 2).unwrap().unwrap();
    assert_eq!(part.groups[0].triangles, [[3, 4, 5]], "the skin first, in any order in the file");
    assert_eq!(part.groups[1].triangles, [[0, 1, 2]]);
    assert_eq!(part.groups[0].color, [1.0, 0.0, 0.5]);
    assert_eq!(fit(&part, &body(), false).unwrap().triangles, [[3, 5, 4], [0, 2, 1]]);
    assert!(part.notes.is_empty());
    f.json["materials"][1]["name"] = json!("lips");
    assert!(parse(&f.bytes(), "M_Face", 2).err().unwrap().contains("two materials"));

    let names = |list: [&str; 2]| list.map(str::to_owned);
    assert_eq!(material_order(&names(["mtl_chr1_00_face", "mtl_chr1_00_eye"]), 2), [0, 1]);
    assert_eq!(material_order(&names(["mtl_chr1_00_eye", "mtl_chr1_00_face"]), 2), [1, 0]);
    assert_eq!(material_order(&names(["a", "b"]), 1), [0]);
}

#[test]
fn eye_light_spots_are_clear_and_pictures_work_alone() {
    let mut f = sample();
    f.json["nodes"][4]["name"] = json!("M_Face");
    let hair_picture = plain_png([9, 9, 9, 255]);
    let skin = read(&[("skin.json", INFO), ("model.glb", &f.bytes()), ("hair_diff.png", &hair_picture)]).unwrap();
    let [hair, face] = &skin.parts[..] else { panic!("{} parts", skin.parts.len()) };
    assert_eq!((SPECS[hair.spec].mesh, SPECS[face.spec].mesh), ("M_Hair", "M_Face"));
    assert!(hair.mesh.is_none());
    assert_eq!(hair.pictures, [[Some(hair_picture), None, None, None]], "the others stay the game's");
    for spot in &face.pictures[1][1..] {
        assert_eq!(spot.as_deref().unwrap(), plain_png([0; 4]));
    }
}

#[test]
fn head_and_tail_line_up_with_the_body() {
    let bones = ["Nothing".to_owned(), "Head".to_owned()];
    let place = line_up(&body(), &bones, &[IDENTITY, IDENTITY]).unwrap();
    assert!((place[13] - 1.5).abs() < 1e-9 && place[12].abs() < 1e-9);
    assert!(line_up(&body(), &bones[..1], &[IDENTITY]).is_none());
}

#[test]
fn a_real_file_fits_its_skeleton() {
    let (Ok(file), Ok(skeleton)) = (std::env::var("AGNES_CHECK_SKIN"), std::env::var("AGNES_CHECK_SKELETON")) else { return };
    let info: Value =
        serde_json::from_slice(&std::fs::read(std::path::Path::new(&skeleton).with_extension("json")).unwrap()).unwrap();
    let source = read_skin(Path::new(&file)).unwrap();
    assert!(source.info.covers(info["character"].as_str().unwrap()));
    println!("{} not used {:?}", source.info.name, source.unused);
    source.parts.iter().filter(|f| f.mesh.is_none()).for_each(|f| println!("{}: hidden {}", SPECS[f.spec].mesh, f.hidden));
    let meshes = source.parts.iter().flat_map(|f| f.mesh.iter().chain(&f.earless).map(|p| (SPECS[f.spec].mesh, p)));
    for (name, part) in meshes {
        let own = info["meshes"].as_array().unwrap().iter().find(|m| m["part"] == name).unwrap();
        let bones: Vec<String> = serde_json::from_value(own["bones"].clone()).unwrap();
        let rest = |name: &str| -> Mat4 {
            let b = part.bones.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("{name} is missing"));
            mirror_x(&at(b.position[0] as f32, b.position[1] as f32, b.position[2] as f32))
        };
        let bind = bones.iter().map(|b| inverse(&rest(b)).unwrap()).collect();
        let fitted = fit(part, &Target { bones, bind, to_model: IDENTITY }, false).unwrap();
        let faces: usize = fitted.triangles.iter().map(|t| t.len() / 3).sum();
        println!("{name}: {} points, {faces} faces in {}, notes {:?}", fitted.positions.len(), fitted.triangles.len(), fitted.notes);
        let mut wrong = 0;
        for t in fitted.triangles.iter().flat_map(|t| t.chunks_exact(3)) {
            let p = |i: usize| fitted.positions[t[i] as usize].map(f64::from);
            let (a, b, c) = (p(0), p(1), p(2));
            let (u, v): ([f64; 3], [f64; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let m = fitted.normals[t[0] as usize];
            wrong += usize::from((0..3).map(|i| n[i] * f64::from(m[i])).sum::<f64>() < 0.0);
        }
        assert!(wrong * 50 < faces, "{name}: {wrong} faces look inside");
    }
}

#[test]
fn own_eyes_are_described_one_by_one() {
    let square = |x: f32| [[x - 1.0, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x + 1.0, 2.0, 0.0], [x - 1.0, 2.0, 0.0]];
    let positions = [square(-3.0), square(3.0)].concat();
    let uvs: Vec<[f32; 2]> = positions.iter().map(|p| [0.5 + p[0] / 10.0, 1.0 - p[1] / 4.0]).collect();
    let weights: Vec<BoneWeight> = (0..8)
        .map(|i| BoneWeight { weights: [1.0, 0.0, 0.0, 0.0], bones: [i32::from(i >= 4), 0, 0, 0] })
        .collect();
    let bones = ["Eye_R".to_owned(), "Eye_L".to_owned()];
    let own = eyes::Own { positions: &positions, uvs: &uvs, uv2: &[], weights: &weights, bones: &bones, to_model: &IDENTITY };
    let lines = eyes::describe(&own, &[0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, -1, 99]);
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("x<0: 4 points, x -4.0000..-2.0000 y 0.0000..2.0000"), "{}", lines[0]);
    for (line, bone) in lines.iter().zip(["Eye_R", "Eye_L"]) {
        assert!(line.contains("u=0.500+0.100x"), "{line}");
        assert!(line.contains("v=1.000") && line.contains("-0.250y"), "{line}");
        assert!(line.contains("off by up to 0.000"), "{line}");
        assert!(line.contains("second picture none") && line.ends_with(&format!("bones {bone} 1.00")), "{line}");
    }
    assert_eq!(eyes::describe(&own, &[]), ["x<0: no points", "x>0: no points"]);
}
