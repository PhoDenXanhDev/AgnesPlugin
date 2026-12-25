use serde_json::{json, Value};

pub(in crate::graphics) type Mat4 = [f64; 16];

pub(in crate::graphics) const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

pub(in crate::graphics) fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    out
}

pub(in crate::graphics) fn inverse(m: &Mat4) -> Option<Mat4> {
    let at = |r: usize, c: usize| m[c * 4 + r];
    let cof = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        at(r1, c1) * at(r2, c2) - at(r1, c2) * at(r2, c1)
    };
    let det = at(0, 0) * cof(0, 0) + at(0, 1) * cof(0, 1) + at(0, 2) * cof(0, 2);
    if !det.is_finite() || det.abs() < 1e-18 {
        return None;
    }
    let mut out = IDENTITY;
    for r in 0..3 {
        for c in 0..3 {
            out[c * 4 + r] = cof(c, r) / det;
        }
    }
    for r in 0..3 {
        out[12 + r] = -(0..3).map(|k| out[k * 4 + r] * m[12 + k]).sum::<f64>();
    }
    Some(out)
}

pub(in crate::graphics) fn from_trs(p: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Mat4 {
    let [x, y, z, w] = q.map(f64::from);
    let [sx, sy, sz] = s.map(f64::from);
    [
        (1.0 - 2.0 * (y * y + z * z)) * sx,
        2.0 * (x * y + z * w) * sx,
        2.0 * (x * z - y * w) * sx,
        0.0,
        2.0 * (x * y - z * w) * sy,
        (1.0 - 2.0 * (x * x + z * z)) * sy,
        2.0 * (y * z + x * w) * sy,
        0.0,
        2.0 * (x * z + y * w) * sz,
        2.0 * (y * z - x * w) * sz,
        (1.0 - 2.0 * (x * x + y * y)) * sz,
        0.0,
        f64::from(p[0]),
        f64::from(p[1]),
        f64::from(p[2]),
        1.0,
    ]
}

pub(in crate::graphics) fn mirror_x(m: &Mat4) -> Mat4 {
    let mut out = *m;
    for i in [1, 2, 4, 8, 12] {
        out[i] = -out[i];
    }
    out
}

#[derive(Clone, Debug)]
pub(in crate::graphics) struct Node {
    pub(in crate::graphics) name: String,
    pub(in crate::graphics) parent: Option<usize>,
    pub(in crate::graphics) local: Mat4,
}

#[derive(Clone, Debug, Default)]
pub(in crate::graphics) struct Skin {
    pub(in crate::graphics) mesh: String,
    pub(in crate::graphics) bones: Vec<Option<usize>>,
    pub(in crate::graphics) bind: Vec<Mat4>,
    pub(in crate::graphics) to_model: Option<Mat4>,
}

impl Skin {
    fn rest(&self) -> Vec<(usize, Mat4)> {
        self.bones.iter().zip(&self.bind).filter_map(|(b, m)| Some(((*b)?, inverse(m)?))).collect()
    }
}

#[derive(Debug)]
pub(in crate::graphics) struct Rest {
    pub(in crate::graphics) global: Vec<Mat4>,
    pub(in crate::graphics) exact: Vec<bool>,
    pub(in crate::graphics) mismatch: f64,
}

pub(in crate::graphics) fn rest_pose(nodes: &[Node], skins: &[Skin]) -> Rest {
    let mut global: Vec<Option<Mat4>> = vec![None; nodes.len()];
    let mut mismatch = 0.0f64;
    let mut left: Vec<(&Skin, Vec<(usize, Mat4)>)> =
        skins.iter().map(|s| (s, s.rest())).filter(|(_, r)| !r.is_empty()).collect();
    left.sort_by_key(|(s, r)| (s.mesh != "M_Body", std::cmp::Reverse(r.len())));

    let mut first = true;
    while !left.is_empty() {
        let shared = |rest: &[(usize, Mat4)]| rest.iter().filter(|(b, _)| global[*b].is_some()).count();
        let pick = if first {
            0
        } else {
            let best = left.iter().map(|(_, r)| shared(r)).max().unwrap_or(0);
            left.iter().position(|(_, r)| shared(r) == best).unwrap_or(0)
        };
        let (skin, rest) = left.remove(pick);
        let place = if first {
            skin.to_model.unwrap_or(IDENTITY)
        } else if let Some((b, m)) = rest.iter().find(|(b, _)| global[*b].is_some()) {
            align(&global[*b].unwrap_or(IDENTITY), m)
        } else {
            let (b, m) = rest.iter().min_by_key(|(b, _)| *b).copied().unwrap_or((0, IDENTITY));
            align(&hang(nodes, &global, b), &m)
        };
        first = false;
        for (b, m) in rest {
            let g = mul(&place, &m);
            match &global[b] {
                Some(old) => {
                    let d = (12..15).map(|i| (old[i] - g[i]).powi(2)).sum::<f64>().sqrt();
                    mismatch = mismatch.max(d);
                }
                None => global[b] = Some(g),
            }
        }
    }

    let exact: Vec<bool> = global.iter().map(Option::is_some).collect();
    let mut holds_bone = exact.clone();
    for i in (0..nodes.len()).rev() {
        if let (true, Some(p)) = (holds_bone[i], nodes[i].parent) {
            holds_bone[p] = true;
        }
    }
    let mut out: Vec<Mat4> = Vec::with_capacity(nodes.len());
    for (i, node) in nodes.iter().enumerate() {
        let parent = node.parent.map_or(IDENTITY, |p| out[p]);
        out.push(match global[i] {
            Some(g) => g,
            None if holds_bone[i] => parent,
            None => mul(&parent, &node.local),
        });
    }
    Rest { global: out, exact, mismatch }
}

fn align(wanted: &Mat4, own: &Mat4) -> Mat4 {
    inverse(own).map_or(IDENTITY, |inv| mul(wanted, &inv))
}

fn hang(nodes: &[Node], global: &[Option<Mat4>], bone: usize) -> Mat4 {
    let mut local = IDENTITY;
    let mut at = Some(bone);
    while let Some(i) = at {
        if let Some(g) = &global[i] {
            return mul(g, &local);
        }
        local = mul(&nodes[i].local, &local);
        at = nodes[i].parent;
    }
    local
}

pub(in crate::graphics) fn write(name: &str, nodes: &[Node], rest: &Rest, extras: &Value) -> Vec<u8> {
    let global: Vec<Mat4> = rest.global.iter().map(mirror_x).collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        match n.parent {
            Some(p) => children[p].push(i),
            None => roots.push(i),
        }
    }
    let gltf_nodes: Vec<Value> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let local = match n.parent {
                Some(p) => inverse(&global[p]).map_or(global[i], |inv| mul(&inv, &global[i])),
                None => global[i],
            };
            let mut node = json!({ "name": n.name });
            if local != IDENTITY {
                node["matrix"] = json!(local.map(|v| v as f32));
            }
            if !children[i].is_empty() {
                node["children"] = json!(children[i]);
            }
            node
        })
        .collect();

    let mut bin: Vec<u8> = Vec::with_capacity(nodes.len() * 64);
    for g in &global {
        for v in inverse(g).unwrap_or(IDENTITY) {
            bin.extend_from_slice(&(v as f32).to_le_bytes());
        }
    }
    let mut skin = json!({ "name": name, "joints": (0..nodes.len()).collect::<Vec<_>>(), "inverseBindMatrices": 0 });
    if let [root] = roots[..] {
        skin["skeleton"] = json!(root);
    }
    let gltf = json!({
        "asset": { "version": "2.0", "generator": "AgnesPlugin" },
        "scene": 0,
        "scenes": [{ "name": name, "nodes": roots, "extras": extras }],
        "nodes": gltf_nodes,
        "skins": [skin],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": nodes.len(), "type": "MAT4" }],
        "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": bin.len() }],
        "buffers": [{ "byteLength": bin.len() }],
    });
    let mut text = serde_json::to_vec(&gltf).unwrap_or_default();
    text.resize(text.len().next_multiple_of(4), b' ');

    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", &text), (b"BIN\0", &bin)] {
        out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(chunk);
    }
    out
}
