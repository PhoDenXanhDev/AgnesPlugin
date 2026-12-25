use super::super::skeleton::glb::{inverse, mul, Mat4};
use super::gltf::Part;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct BoneWeight {
    pub(super) weights: [f32; 4],
    pub(super) bones: [i32; 4],
}

pub(super) struct Target {
    pub(super) bones: Vec<String>,
    pub(super) bind: Vec<Mat4>,
    pub(super) to_model: Mat4,
}

pub(super) struct Fitted {
    pub(super) positions: Vec<[f32; 3]>,
    pub(super) normals: Vec<[f32; 3]>,
    pub(super) tangents: Vec<[f32; 4]>,
    pub(super) uvs: Vec<[f32; 2]>,
    pub(super) triangles: Vec<Vec<i32>>,
    pub(super) weights: Vec<BoneWeight>,
    pub(super) notes: Vec<String>,
}

impl Fitted {
    pub(super) fn nothing() -> Self {
        Self {
            positions: vec![[0.0; 3]],
            normals: vec![[0.0, 1.0, 0.0]],
            tangents: vec![[1.0, 0.0, 0.0, 1.0]],
            uvs: vec![[0.0; 2]],
            triangles: Vec::new(),
            weights: vec![BoneWeight { weights: [1.0, 0.0, 0.0, 0.0], bones: [0; 4] }],
            notes: Vec::new(),
        }
    }
}

const MOVED: f64 = 0.02;

/// Moves a part from glTF space into the mesh space of the game's renderer and maps its bones by name.
/// A bone the part does not have falls back to its parent. With `other_outfit` the mesh follows bones
/// that rest elsewhere. Mirroring X flips the winding, so triangles are written in the other order.
pub(super) fn fit(part: &Part, target: &Target, other_outfit: bool) -> Result<Fitted, String> {
    let mut notes = part.notes.clone();
    let slot = |name: &str| target.bones.iter().position(|b| b == name);

    let mut used = vec![false; part.bones.len()];
    part.weights.iter().flatten().for_each(|(b, _)| used[*b] = true);
    let (mut unknown, mut lent) = (Vec::new(), Vec::new());
    let map: Vec<usize> = part
        .bones
        .iter()
        .zip(&used)
        .map(|(bone, used)| {
            if let Some(i) = slot(&bone.name) {
                return i;
            }
            match bone.parents.iter().find_map(|p| slot(p)) {
                Some(i) => {
                    if *used {
                        lent.push(bone.name.as_str());
                    }
                    i
                }
                None => {
                    if *used {
                        unknown.push(bone.name.as_str());
                    }
                    0
                }
            }
        })
        .collect();
    if !unknown.is_empty() {
        return Err(format!("this outfit has no bone called {}", some(&unknown)));
    }
    if !lent.is_empty() {
        notes.push(format!("not a bone of this part, its parent is used: {}", some(&lent)));
    }

    let height = |axis: usize| {
        let (lo, hi) = part.positions.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p[axis]), hi.max(p[axis])));
        hi - lo
    };
    let size = (0..3).map(height).fold(0.0, f64::max);
    if !(0.02..=10.0).contains(&size) {
        return Err(format!("the mesh is {size:.2} m big: apply the scale in Blender (Ctrl+A > All Transforms)"));
    }

    let shift = |name: &str, position: &[f64; 3]| -> Option<[f64; 3]> {
        let rest = mul(&target.to_model, &inverse(target.bind.get(slot(name)?)?)?);
        Some([-rest[12] - position[0], rest[13] - position[1], rest[14] - position[2]])
    };
    let far = |d: &[f64; 3]| d.iter().map(|x| x * x).sum::<f64>().sqrt() > MOVED;
    let moved: Vec<&str> = part
        .bones
        .iter()
        .filter(|bone| shift(&bone.name, &bone.position).is_some_and(|d| far(&d)))
        .map(|bone| bone.name.as_str())
        .collect();
    let mut follow = Vec::new();
    if other_outfit {
        follow.extend(part.bones.iter().map(|bone| {
            std::iter::once(&bone.name)
                .chain(&bone.parents)
                .find(|n| slot(n).is_some())
                .and_then(|n| part.bones.iter().find(|b| b.name == *n))
                .and_then(|b| shift(&b.name, &b.position))
                .unwrap_or_default()
        }));
        if !moved.is_empty() {
            notes.push(format!("this outfit has these bones in another place, the model follows them: {}", some(&moved)));
        }
    } else if !moved.is_empty() {
        notes.push(format!("moved in Blender, the game keeps its own place: {}", some(&moved)));
    }

    let to_mesh = inverse(&target.to_model).ok_or("the character has no size")?;
    let apply = |v: &[f64; 3], w: f64| -> [f64; 3] {
        let v = [-v[0], v[1], v[2]];
        std::array::from_fn(|r| to_mesh[r] * v[0] + to_mesh[4 + r] * v[1] + to_mesh[8 + r] * v[2] + to_mesh[12 + r] * w)
    };
    let positions = part
        .positions
        .iter()
        .zip(&part.weights)
        .map(|(p, own)| {
            let mut p = *p;
            for (d, w) in own.iter().filter_map(|(b, w)| Some((follow.get(*b)?, w))) {
                (0..3).for_each(|i| p[i] += d[i] * w);
            }
            apply(&p, 1.0).map(|x| x as f32)
        })
        .collect();
    let normals: Vec<[f32; 3]> = part.normals.iter().map(|n| unit(apply(n, 0.0)).map(|x| x as f32)).collect();
    let tangents = normals.iter().map(|n| tangent(*n)).collect();
    let uvs = part.uvs.iter().map(|uv| [uv[0], 1.0 - uv[1]]).collect();
    let turned = |t: &[u32; 3]| [t[0] as i32, t[2] as i32, t[1] as i32];
    let triangles = part.groups.iter().map(|g| g.triangles.iter().flat_map(turned).collect()).collect();

    let weights = part
        .weights
        .iter()
        .map(|own| {
            let mut merged: Vec<(usize, f64)> = Vec::with_capacity(4);
            for (b, w) in own {
                let bone = map[*b];
                match merged.iter_mut().find(|m| m.0 == bone) {
                    Some(m) => m.1 += w,
                    None => merged.push((bone, *w)),
                }
            }
            merged.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mut out = BoneWeight::default();
            for (k, (b, w)) in merged.iter().take(4).enumerate() {
                out.bones[k] = *b as i32;
                out.weights[k] = *w as f32;
            }
            out
        })
        .collect();
    Ok(Fitted { positions, normals, tangents, uvs, triangles, weights, notes })
}

pub(super) fn line_up(body: &Target, bones: &[String], bind: &[Mat4]) -> Option<Mat4> {
    let (b, p) = bones.iter().enumerate().find_map(|(p, name)| Some((body.bones.iter().position(|x| x == name)?, p)))?;
    let rest = mul(&body.to_model, &inverse(body.bind.get(b)?)?);
    Some(mul(&rest, bind.get(p)?))
}

fn some(names: &[&str]) -> String {
    let mut text = names.iter().take(5).copied().collect::<Vec<_>>().join(", ");
    if names.len() > 5 {
        text += &format!(" and {} more", names.len() - 5);
    }
    text
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if len > 1e-9 { v.map(|x| x / len) } else { [0.0, 1.0, 0.0] }
}

pub(super) fn tangent(n: [f32; 3]) -> [f32; 4] {
    let n = n.map(f64::from);
    let up = if n[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let t = unit([up[1] * n[2] - up[2] * n[1], up[2] * n[0] - up[0] * n[2], up[0] * n[1] - up[1] * n[0]]);
    [t[0] as f32, t[1] as f32, t[2] as f32, 1.0]
}

pub(super) fn median<const N: usize, T: Copy + PartialOrd + Default>(items: &[[T; N]]) -> [T; N] {
    std::array::from_fn(|c| {
        let mut all: Vec<T> = items.iter().map(|v| v[c]).collect();
        all.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        all.get(all.len() / 2).copied().unwrap_or_default()
    })
}

pub(super) fn plain_png(rgba: [u8; 4]) -> Vec<u8> {
    const SIDE: u32 = 4;
    let mut raw = Vec::new();
    for _ in 0..SIDE {
        raw.push(0);
        (0..SIDE).for_each(|_| raw.extend_from_slice(&rgba));
    }
    let len = raw.len() as u16;
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend_from_slice(&len.to_le_bytes());
    z.extend_from_slice(&(!len).to_le_bytes());
    z.extend_from_slice(&raw);
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), v| {
        let a = (a + u32::from(*v)) % 65521;
        (a, (b + a) % 65521)
    });
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut head = Vec::new();
    head.extend_from_slice(&SIDE.to_be_bytes());
    head.extend_from_slice(&SIDE.to_be_bytes());
    head.extend_from_slice(&[8, 6, 0, 0, 0]);
    for (kind, data) in [(b"IHDR", &head[..]), (b"IDAT", &z[..]), (b"IEND", &[][..])] {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = out[start..].iter().fold(!0u32, |mut c, v| {
            c ^= u32::from(*v);
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            c
        });
        out.extend_from_slice(&(!crc).to_be_bytes());
    }
    out
}
