use super::glb::*;
use super::*;

fn close(a: &Mat4, b: &Mat4) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    from_trs([x, y, z], [0.0, 0.0, 0.0, 1.0], [1.0; 3])
}

fn turned(x: f32, y: f32, z: f32) -> Mat4 {
    let h = std::f32::consts::FRAC_1_SQRT_2;
    from_trs([x, y, z], [0.0, 0.0, h, h], [1.0; 3])
}

fn node(name: &str, parent: Option<usize>, local: Mat4) -> Node {
    Node { name: name.to_owned(), parent, local }
}

fn skin(mesh: &str, bones: &[(usize, Mat4)]) -> Skin {
    Skin {
        mesh: mesh.to_owned(),
        bones: bones.iter().map(|b| Some(b.0)).collect(),
        bind: bones.iter().map(|b| inverse(&b.1).unwrap()).collect(),
        to_model: None,
    }
}

fn sample() -> (Vec<Node>, Vec<Skin>) {
    let nodes = vec![
        node("root", None, IDENTITY),
        node("Position", Some(0), at(5.0, 0.0, 9.0)),
        node("Hip", Some(1), turned(0.0, 0.7, 0.0)),
        node("Head", Some(2), turned(0.1, 0.4, 0.0)),
        node("Eye_L", Some(3), at(0.03, 0.1, 0.1)),
        node("Tail_Ctrl", Some(2), at(0.0, 0.0, -0.1)),
        node("Tail_01", Some(5), turned(0.0, 0.0, -0.2)),
        node("Locator", Some(4), at(0.0, 0.0, 1.0)),
    ];
    let skins = vec![
        skin("M_Face", &[(3, at(0.0, 0.0, 0.0)), (4, at(0.03, 0.05, 0.08))]),
        skin("M_Body", &[(2, at(0.0, 0.9, 0.0)), (3, at(0.0, 1.4, 0.0))]),
        skin("M_Tail", &[(6, at(0.0, 0.0, 0.0))]),
    ];
    (nodes, skins)
}

#[test]
fn inverse_and_mirror() {
    let m = from_trs([1.0, -2.0, 3.0], [0.1, 0.7, -0.1, 0.7], [1.0, 2.0, 0.5]);
    assert!(close(&mul(&m, &inverse(&m).unwrap()), &IDENTITY));
    assert!(close(&mirror_x(&mirror_x(&m)), &m));
    assert_eq!(mirror_x(&at(1.0, 2.0, 3.0))[12..15], [-1.0, 2.0, 3.0]);
    let (a, b) = (turned(1.0, 0.0, 2.0), at(0.5, 1.0, 0.0));
    assert!(close(&mirror_x(&mul(&a, &b)), &mul(&mirror_x(&a), &mirror_x(&b))));
    assert_eq!(inverse(&[0.0; 16]), None);
}

#[test]
fn the_rest_pose_ignores_the_current_move_and_joins_the_parts() {
    let (nodes, skins) = sample();
    let rest = rest_pose(&nodes, &skins);
    assert_eq!(rest.exact, [false, false, true, true, true, false, true, false]);
    assert!(close(&rest.global[1], &IDENTITY), "the character's place is left out");
    assert!(close(&rest.global[2], &at(0.0, 0.9, 0.0)));
    assert!(close(&rest.global[3], &at(0.0, 1.4, 0.0)));
    assert!(close(&rest.global[4], &at(0.03, 1.45, 0.08)), "the face moves up onto the body's head");
    let tail = mul(&mul(&at(0.0, 0.9, 0.0), &nodes[5].local), &nodes[6].local);
    assert!(close(&rest.global[6], &tail));
    assert!(close(&rest.global[7], &at(0.03, 1.45, 1.08)));
    assert!(rest.mismatch < 1e-9);

    let mut other = skins.clone();
    other.push(skin("M_Hair", &[(3, at(0.0, 0.0, 0.0)), (4, at(0.03, 0.05, 0.28))]));
    assert!((rest_pose(&nodes, &other).mismatch - 0.2).abs() < 1e-6);
}

#[test]
fn broken_input_does_not_panic() {
    let nodes = vec![node("root", None, IDENTITY), node("A", Some(0), at(0.0, 1.0, 0.0))];
    let odd = Skin { mesh: "M_Body".into(), bones: vec![None, Some(1), Some(1)], bind: vec![[0.0; 16]; 2], to_model: None };
    let rest = rest_pose(&nodes, &[odd, Skin::default()]);
    assert!(close(&rest.global[1], &at(0.0, 1.0, 0.0)));
    assert_eq!(rest.exact, [false, false]);
}

fn parse(file: &[u8]) -> (Value, Vec<f32>) {
    let u32_at = |i: usize| u32::from_le_bytes(file[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!(&file[..4], b"glTF");
    assert_eq!((u32_at(4), u32_at(8)), (2, file.len()));
    let json_len = u32_at(12);
    assert_eq!(&file[16..20], b"JSON");
    assert_eq!(json_len % 4, 0);
    let bin = 20 + json_len;
    assert_eq!(&file[bin + 4..bin + 8], b"BIN\0");
    assert_eq!(bin + 8 + u32_at(bin), file.len());
    let floats = file[bin + 8..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    (serde_json::from_slice(&file[20..bin]).unwrap(), floats)
}

#[test]
fn the_file_holds_the_same_skeleton() {
    let (nodes, skins) = sample();
    let rest = rest_pose(&nodes, &skins);
    let file = write("chr1001_00", &nodes, &rest, &json!({}));
    let (gltf, bin) = parse(&file);
    let matrix = |v: &Value| -> Mat4 {
        let Some(a) = v.as_array() else { return IDENTITY };
        std::array::from_fn(|i| a[i].as_f64().unwrap())
    };
    assert_eq!(gltf["scenes"][0]["nodes"], json!([0]));
    assert_eq!(gltf["skins"][0]["joints"].as_array().unwrap().len(), nodes.len());
    let mut global = vec![IDENTITY; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        let at = &gltf["nodes"][i];
        assert_eq!(at["name"], n.name);
        let local = matrix(&at["matrix"]);
        global[i] = n.parent.map_or(local, |p| mul(&global[p], &local));
        if let Some(p) = n.parent {
            assert!(gltf["nodes"][p]["children"].as_array().unwrap().contains(&json!(i)));
        }
        assert!(close(&global[i], &mirror_x(&rest.global[i])), "{}", n.name);
        let bind: Mat4 = std::array::from_fn(|k| f64::from(bin[i * 16 + k]));
        assert!(close(&mul(&global[i], &bind), &IDENTITY), "{}", n.name);
    }
    if let Ok(path) = std::env::var("AGNES_SAMPLE_GLB") {
        std::fs::write(path, file).unwrap();
    }
}

#[test]
fn names_and_the_list_next_to_the_file() {
    assert_eq!(file_name(1001, 0, 0, 100101, false), "chr1001_00_dress100101");
    assert_eq!(file_name(1001, 0, 0, 100101, true), "chr1001_00_dress100101_mini");
    assert_eq!(file_name(1, 8012, 3, 2, false), "mob8012_dress2");
    let (mut nodes, skins) = sample();
    nodes[7].name = "Head".into();
    let c = Character { name: "chr1001_00_dress2".into(), nodes, skins, meshes: vec![json!({ "part": "M_Body" })] };
    let info: Value = serde_json::from_slice(&files(&c).1).unwrap();
    assert_eq!(info["bones_with_the_same_name"], json!(["Head"]));
    assert_eq!(info["bones_without_a_rest_pose"], json!(["Position", "Tail_Ctrl", "Head"]));
    assert_eq!(info["meshes"][0]["part"], "M_Body");
}
