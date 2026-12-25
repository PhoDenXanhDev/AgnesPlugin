use serde_json::Value;

use super::super::skeleton::glb::{inverse, mul, Mat4, IDENTITY};

const MAX_VERTICES: usize = 200_000;
pub(super) const EARS: &str = "M_Ears";
const PARTS: [&str; 7] = ["M_Body", "M_Face", "M_Hair", "M_Tail", "M_Cheek", "M_Mayu", EARS];

#[derive(Clone)]
pub(super) struct Bone {
    pub(super) name: String,
    pub(super) parents: Vec<String>,
    pub(super) position: [f64; 3],
}

#[derive(Clone)]
pub(super) struct Part {
    pub(super) positions: Vec<[f64; 3]>,
    pub(super) normals: Vec<[f64; 3]>,
    pub(super) uvs: Vec<[f32; 2]>,
    pub(super) groups: Vec<Group>,
    pub(super) bones: Vec<Bone>,
    pub(super) weights: Vec<Vec<(usize, f64)>>,
    pub(super) notes: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Group {
    pub(super) triangles: Vec<[u32; 3]>,
    pub(super) image: Option<Vec<u8>>,
    pub(super) color: [f64; 3],
}

impl Part {
    pub(super) fn with(&self, more: &Part) -> Part {
        let mut out = self.clone();
        let bones: Vec<usize> = more
            .bones
            .iter()
            .map(|b| {
                out.bones.iter().position(|o| o.name == b.name).unwrap_or_else(|| {
                    out.bones.push(b.clone());
                    out.bones.len() - 1
                })
            })
            .collect();
        let first = out.positions.len() as u32;
        out.positions.extend(&more.positions);
        out.normals.extend(&more.normals);
        out.uvs.extend(&more.uvs);
        out.weights.extend(more.weights.iter().map(|w| w.iter().map(|(b, w)| (bones[*b], *w)).collect()));
        out.groups[0].triangles.extend(more.groups.iter().flat_map(|g| &g.triangles).map(|t| t.map(|i| i + first)));
        out
    }
}

const EYE: &str = "eye";

/// Reads the mesh `part` from a .glb in its rest pose. `None`: the file leaves this part to the game.
/// With two `groups` the second takes the material that has "eye" in its name.
pub(super) fn parse(file: &[u8], part: &str, groups: usize) -> Result<Option<Part>, String> {
    let (json, bin) = split(file)?;
    let g = Gltf { json: &json, bin };
    let Some((node, mesh)) = g.pick(part)? else { return Ok(None) };
    let mut notes = Vec::new();

    let skin_index = index(&g.json["nodes"][node]["skin"]).ok_or("the mesh has no armature: parent it to the skeleton")?;
    let skin = g.at("skins", skin_index)?;
    let joints: Vec<usize> = skin["joints"].as_array().ok_or("the skin has no bones")?.iter().filter_map(index).collect();
    let globals = g.globals()?;
    let binds: Vec<Mat4> = match index(&skin["inverseBindMatrices"]) {
        Some(a) => g.floats(a, 16)?.chunks_exact(16).map(|m| std::array::from_fn(|i| m[i])).collect(),
        None => vec![IDENTITY; joints.len()],
    };
    if joints.is_empty() || binds.len() < joints.len() || joints.iter().any(|j| *j >= globals.len()) {
        return Err("the skin is damaged".to_owned());
    }
    let parents = g.parents();
    let name_of = |n: usize| g.json["nodes"][n]["name"].as_str().unwrap_or_default().to_owned();
    let bones: Vec<Bone> = joints
        .iter()
        .map(|j| {
            let mut up = Vec::new();
            let mut at = parents[*j];
            while let Some(p) = at {
                up.push(name_of(p));
                at = parents[p].filter(|_| up.len() < 256);
            }
            let m = &globals[*j];
            Bone { name: name_of(*j), parents: up, position: [m[12], m[13], m[14]] }
        })
        .collect();
    let pose: Vec<Mat4> = joints.iter().zip(&binds).map(|(j, b)| mul(&globals[*j], b)).collect();

    let primitives = mesh["primitives"].as_array().filter(|p| !p.is_empty()).ok_or("the mesh is empty")?;
    let group_of = |material: Option<usize>| -> usize {
        let name = material.and_then(|m| g.json["materials"].get(m)).and_then(|m| m["name"].as_str());
        usize::from(groups > 1 && name.is_some_and(|n| n.to_lowercase().contains(EYE)))
    };
    let mut materials: Vec<Vec<Option<usize>>> = vec![Vec::new(); groups];
    for m in primitives.iter().map(|p| index(&p["material"])) {
        let own = &mut materials[group_of(m)];
        if !own.contains(&m) {
            own.push(m);
        }
    }
    if let Some(many) = materials.iter().find(|m| m.len() > 1) {
        return Err(if groups > 1 {
            format!("{part} takes two materials, one of them with \"eye\" in its name: join the others into one")
        } else {
            format!("{part} has {} materials: join them into one, with one picture", many.len())
        });
    }
    if groups > 1 && materials[1].is_empty() {
        notes.push("no material has \"eye\" in its name: the eyes are part of the face picture".to_owned());
    }

    let mut out = Part {
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        groups: (0..groups).map(|_| Group { triangles: Vec::new(), image: None, color: [1.0; 3] }).collect(),
        bones,
        weights: Vec::new(),
        notes: Vec::new(),
    };
    let (mut loose, mut cut) = (0, 0);
    for p in primitives {
        if p["mode"].as_u64().unwrap_or(4) != 4 {
            return Err("the mesh is not made of triangles: delete loose edges and points".to_owned());
        }
        if !p["extensions"]["KHR_draco_mesh_compression"].is_null() {
            return Err("turn off Compression in the glTF export".to_owned());
        }
        let a = &p["attributes"];
        let need = |key: &str, what: &str| index(&a[key]).ok_or_else(|| what.to_owned());
        let positions = g.floats(need("POSITION", "the mesh has no points")?, 3)?;
        let count = positions.len() / 3;
        if out.positions.len() + count > MAX_VERTICES {
            return Err(format!("too many points: {MAX_VERTICES} at most"));
        }
        let normals = g.floats(need("NORMAL", "export the normals too (Geometry > Normals)")?, 3)?;
        let uvs = g.floats(need("TEXCOORD_0", "the mesh has no UV map")?, 2)?;
        let mut bone_ids = g.floats(need("JOINTS_0", "the mesh has no bone weights")?, 4)?;
        let mut weights = g.floats(need("WEIGHTS_0", "the mesh has no bone weights")?, 4)?;
        let mut width = 1;
        if let (Some(j), Some(w)) = (index(&a["JOINTS_1"]), index(&a["WEIGHTS_1"])) {
            bone_ids.extend(g.floats(j, 4)?);
            weights.extend(g.floats(w, 4)?);
            width = 2;
        }
        if normals.len() != count * 3
            || uvs.len() != count * 2
            || bone_ids.len() != count * 4 * width
            || weights.len() != count * 4 * width
        {
            return Err("the mesh data has different lengths".to_owned());
        }
        let first = out.positions.len();
        for i in 0..count {
            let mut own: Vec<(usize, f64)> = Vec::with_capacity(4);
            for k in (0..width).flat_map(|set| (0..4).map(move |k| (set * count + i) * 4 + k)) {
                let (bone, weight) = (bone_ids[k] as usize, weights[k]);
                if weight.is_finite() && weight > 1e-5 {
                    if bone >= out.bones.len() {
                        return Err("a weight points to a bone that does not exist".to_owned());
                    }
                    own.push((bone, weight));
                }
            }
            own.sort_by(|a, b| b.1.total_cmp(&a.1));
            if own.len() > 4 {
                cut += 1;
                own.truncate(4);
            }
            let sum: f64 = own.iter().map(|w| w.1).sum();
            if own.is_empty() {
                loose += 1;
            }
            own.iter_mut().for_each(|w| w.1 /= sum);
            let v: [f64; 3] = std::array::from_fn(|k| positions[i * 3 + k]);
            let n: [f64; 3] = std::array::from_fn(|k| normals[i * 3 + k]);
            let (mut pv, mut pn) = ([0.0; 3], [0.0; 3]);
            for (b, w) in &own {
                let m = &pose[*b];
                for r in 0..3 {
                    pv[r] += w * (m[r] * v[0] + m[4 + r] * v[1] + m[8 + r] * v[2] + m[12 + r]);
                    pn[r] += w * (m[r] * n[0] + m[4 + r] * n[1] + m[8 + r] * n[2]);
                }
            }
            if pv.iter().chain(&pn).any(|x| !x.is_finite()) {
                return Err("the mesh has broken numbers in it".to_owned());
            }
            out.positions.push(pv);
            out.normals.push(unit(pn));
            out.uvs.push([uvs[i * 2] as f32, uvs[i * 2 + 1] as f32]);
            out.weights.push(own);
        }
        let list: Vec<u32> = match index(&p["indices"]) {
            Some(a) => g.floats(a, 1)?.into_iter().map(|v| v as u32).collect(),
            None => (0..count as u32).collect(),
        };
        if list.iter().any(|i| *i as usize >= count) {
            return Err("a triangle points to a point that does not exist".to_owned());
        }
        let group = &mut out.groups[group_of(index(&p["material"]))];
        group.triangles.extend(list.chunks_exact(3).map(|t| std::array::from_fn(|k| t[k] + first as u32)));
    }
    if loose > 0 {
        return Err(format!("{loose} point(s) have no bone weight: paint them"));
    }
    if out.groups.iter().all(|g| g.triangles.is_empty()) {
        return Err("the mesh has no faces".to_owned());
    }
    if cut > 0 {
        notes.push(format!("{cut} point(s) had more than 4 bones: the 4 strongest are used"));
    }
    for (group, own) in out.groups.iter_mut().zip(&materials) {
        let Some(m) = own.first().copied().flatten().and_then(|m| g.json["materials"].get(m)) else { continue };
        let pbr = &m["pbrMetallicRoughness"];
        if let Some(c) = pbr["baseColorFactor"].as_array() {
            group.color = std::array::from_fn(|i| c.get(i).and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 1.0));
        }
        group.image = index(&pbr["baseColorTexture"]["index"])
            .and_then(|t| index(&g.json["textures"].get(t)?["source"]))
            .and_then(|i| index(&g.json["images"].get(i)?["bufferView"]))
            .and_then(|v| g.view(v).ok())
            .map(|(bytes, _)| bytes.to_vec());
        if group.image.is_none() && !pbr["baseColorTexture"].is_null() {
            notes.push("the material's picture is not inside the .glb".to_owned());
        }
    }
    out.notes = notes;
    Ok(Some(out))
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if len > 1e-9 { v.map(|x| x / len) } else { [0.0, 1.0, 0.0] }
}

fn index(v: &Value) -> Option<usize> {
    v.as_u64().map(|v| v as usize)
}

fn split(file: &[u8]) -> Result<(Value, &[u8]), String> {
    let word = |at: usize| file.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    if file.get(..4) != Some(b"glTF".as_slice()) || word(4) != Some(2) {
        return Err("not a .glb file: export as glTF Binary (.glb)".to_owned());
    }
    let (mut json, mut bin): (Option<Value>, &[u8]) = (None, &[]);
    let mut at = 12;
    while let (Some(len), Some(kind)) = (word(at), file.get(at + 4..at + 8)) {
        let end = (at + 8).checked_add(len).filter(|e| *e <= file.len()).ok_or("the file is cut short")?;
        let chunk = &file[at + 8..end];
        match kind {
            b"JSON" => json = Some(serde_json::from_slice(chunk).map_err(|e| format!("the file is damaged: {e}"))?),
            b"BIN\0" => bin = chunk,
            _ => {}
        }
        at = end;
    }
    Ok((json.ok_or("the file is damaged")?, bin))
}

struct Gltf<'a> {
    json: &'a Value,
    bin: &'a [u8],
}

impl<'a> Gltf<'a> {
    fn at(&self, list: &str, i: usize) -> Result<&'a Value, String> {
        self.json[list].get(i).ok_or_else(|| format!("the file is damaged ({list} {i})"))
    }

    fn list(&self, name: &str) -> &'a [Value] {
        self.json[name].as_array().map_or(&[], Vec::as_slice)
    }

    fn pick(&self, part: &str) -> Result<Option<(usize, &'a Value)>, String> {
        let mut all = Vec::new();
        for (i, node) in self.list("nodes").iter().enumerate() {
            if let Some(m) = index(&node["mesh"]) {
                let mesh = self.at("meshes", m)?;
                let names = [&node["name"], &mesh["name"]].map(|n| n.as_str().unwrap_or_default());
                let is = |name: &str, part: &str| name == part || name.strip_prefix(part).is_some_and(|r| r.starts_with('.'));
                if names.iter().any(|n| is(n, part)) {
                    return Ok(Some((i, mesh)));
                }
                let other = PARTS.iter().any(|p| names.iter().any(|n| is(n, p)));
                all.push((i, mesh, names[0].to_owned(), other));
            }
        }
        match &all[..] {
            [] => Err("the file has no mesh, only bones".to_owned()),
            [(i, mesh, _, false)] => Ok((part == PARTS[0]).then_some((*i, *mesh))),
            _ if all.iter().any(|m| m.3) => Ok(None),
            _ => {
                let names: Vec<&str> = all.iter().map(|m| m.2.as_str()).collect();
                Err(format!("no mesh is called {part} (found: {})", names.join(", ")))
            }
        }
    }

    fn parents(&self) -> Vec<Option<usize>> {
        let nodes = self.list("nodes");
        let mut out = vec![None; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            for c in n["children"].as_array().into_iter().flatten().filter_map(index) {
                if c < out.len() {
                    out[c] = Some(i);
                }
            }
        }
        out
    }

    fn globals(&self) -> Result<Vec<Mat4>, String> {
        let nodes = self.list("nodes");
        let locals: Vec<Mat4> = nodes.iter().map(local).collect();
        let parents = self.parents();
        (0..nodes.len())
            .map(|i| {
                let (mut m, mut at, mut depth) = (locals[i], parents[i], 0);
                while let Some(p) = at {
                    m = mul(&locals[p], &m);
                    at = parents[p];
                    depth += 1;
                    if depth > nodes.len() {
                        return Err("the bones form a loop".to_owned());
                    }
                }
                inverse(&m).map(|_| m).ok_or_else(|| format!("{} is scaled to zero", nodes[i]["name"]))
            })
            .collect()
    }

    fn view(&self, i: usize) -> Result<(&'a [u8], usize), String> {
        let v = self.at("bufferViews", i)?;
        let start = index(&v["byteOffset"]).unwrap_or(0);
        let bytes = index(&v["byteLength"])
            .and_then(|len| self.bin.get(start..start.checked_add(len)?))
            .filter(|_| index(&v["buffer"]).unwrap_or(0) == 0)
            .ok_or("the file is cut short")?;
        Ok((bytes, index(&v["byteStride"]).unwrap_or(0)))
    }

    fn floats(&self, i: usize, width: usize) -> Result<Vec<f64>, String> {
        let a = self.at("accessors", i)?;
        let expected = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            _ => 0,
        };
        if expected != width || !a["sparse"].is_null() {
            return Err(format!("unexpected data in the file (accessor {i})"));
        }
        let count = index(&a["count"]).unwrap_or(0);
        let (size, scale): (usize, f64) = match a["componentType"].as_u64() {
            Some(5120) => (1, 127.0),
            Some(5121) => (1, 255.0),
            Some(5122) => (2, 32767.0),
            Some(5123) => (2, 65535.0),
            Some(5125) => (4, 1.0),
            Some(5126) => (4, 1.0),
            _ => return Err(format!("unexpected number type in the file (accessor {i})")),
        };
        let kind = a["componentType"].as_u64().unwrap_or(0);
        let normalized = a["normalized"].as_bool().unwrap_or(false);
        let (bytes, stride) = self.view(index(&a["bufferView"]).ok_or("the file is damaged (empty data)")?)?;
        let stride = if stride == 0 { size * width } else { stride };
        let offset = index(&a["byteOffset"]).unwrap_or(0);
        let mut out = Vec::with_capacity(count.min(bytes.len()) * width);
        for n in 0..count {
            let item = n.checked_mul(stride).and_then(|o| o.checked_add(offset)).ok_or("the file is damaged")?;
            let item = bytes.get(item..).and_then(|b| b.get(..size * width)).ok_or("the file is cut short")?;
            for b in item.chunks_exact(size) {
                let v = match kind {
                    5120 => f64::from(b[0] as i8),
                    5121 => f64::from(b[0]),
                    5122 => f64::from(i16::from_le_bytes([b[0], b[1]])),
                    5123 => f64::from(u16::from_le_bytes([b[0], b[1]])),
                    5125 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    _ => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                };
                out.push(if normalized { (v / scale).max(-1.0) } else { v });
            }
        }
        Ok(out)
    }
}

fn local(node: &Value) -> Mat4 {
    let list = |key: &str| node[key].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect::<Vec<f64>>());
    if let Some(m) = list("matrix").filter(|m| m.len() == 16) {
        return std::array::from_fn(|i| m[i]);
    }
    let pick = |key: &str, default: [f32; 4]| -> [f32; 4] {
        list(key).map_or(default, |v| std::array::from_fn(|i| v.get(i).map_or(default[i], |x| *x as f32)))
    };
    let (t, r, s) =
        (pick("translation", [0.0; 4]), pick("rotation", [0.0, 0.0, 0.0, 1.0]), pick("scale", [1.0; 4]));
    super::super::skeleton::glb::from_trs([t[0], t[1], t[2]], r, [s[0], s[1], s[2]])
}
