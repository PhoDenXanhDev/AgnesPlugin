use std::collections::HashMap;

use super::fit::BoneWeight;

pub(super) struct Hair<'a> {
    pub(super) positions: &'a [[f32; 3]],
    pub(super) weights: &'a [BoneWeight],
    pub(super) bones: &'a [String],
}

#[derive(Debug, PartialEq)]
pub(super) struct Ears {
    pub(super) points: Vec<usize>,
    pub(super) triangles: Vec<i32>,
}

impl Ears {
    pub(super) fn of<T: Copy>(&self, all: &[T]) -> Vec<T> {
        self.points.iter().filter_map(|i| all.get(*i).copied()).collect()
    }
}

fn is_ear(bone: &str) -> bool {
    bone.starts_with("Ear_") || bone.starts_with("Sp_He_Ear")
}

fn root(up: &mut [usize], mut i: usize) -> usize {
    while up[i] != i {
        up[i] = up[up[i]];
        i = up[i];
    }
    i
}

pub(super) fn find(hair: &Hair, corners: &[i32]) -> Option<Ears> {
    let count = hair.positions.len();
    if hair.weights.len() != count || corners.iter().any(|c| *c < 0 || *c as usize >= count) {
        return None;
    }
    let pull: Vec<f32> = hair
        .weights
        .iter()
        .map(|w| (0..4).filter(|k| hair.bones.get(w.bones[*k] as usize).is_some_and(|b| is_ear(b))).map(|k| w.weights[k]).sum())
        .collect();

    let mut up: Vec<usize> = (0..count).collect();
    let mut places = HashMap::new();
    for (i, p) in hair.positions.iter().enumerate() {
        let first = *places.entry(p.map(|x| (x * 1e5).round() as i64)).or_insert(i);
        let (a, b) = (root(&mut up, i), root(&mut up, first));
        up[a] = b;
    }
    for t in corners.chunks_exact(3) {
        for other in &t[1..] {
            let (a, b) = (root(&mut up, t[0] as usize), root(&mut up, *other as usize));
            up[a] = b;
        }
    }
    let mut pieces: HashMap<usize, (usize, usize)> = HashMap::new();
    for (i, pull) in pull.iter().enumerate() {
        let piece = pieces.entry(root(&mut up, i)).or_default();
        piece.0 += 1;
        piece.1 += usize::from(*pull > 0.3);
    }
    let mut whole = |i: usize| pieces.get(&root(&mut up, i)).is_some_and(|(all, ear)| ear * 5 >= all * 2);
    let mut faces: Vec<i32> = corners.chunks_exact(3).filter(|t| whole(t[0] as usize)).flatten().copied().collect();
    if faces.is_empty() {
        faces = corners.chunks_exact(3).filter(|t| t.iter().all(|c| pull[*c as usize] > 0.01)).flatten().copied().collect();
    }
    if faces.is_empty() {
        return None;
    }
    let (mut points, mut new) = (Vec::new(), HashMap::new());
    let triangles = faces
        .iter()
        .map(|c| {
            *new.entry(*c).or_insert_with(|| {
                points.push(*c as usize);
                points.len() as i32 - 1
            })
        })
        .collect();
    Some(Ears { points, triangles })
}
