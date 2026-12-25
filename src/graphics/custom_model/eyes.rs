use std::collections::BTreeMap;

use super::super::skeleton::glb::Mat4;
use super::fit::BoneWeight;

pub(super) struct Own<'a> {
    pub(super) positions: &'a [[f32; 3]],
    pub(super) uvs: &'a [[f32; 2]],
    pub(super) uv2: &'a [[f32; 2]],
    pub(super) weights: &'a [BoneWeight],
    pub(super) bones: &'a [String],
    pub(super) to_model: &'a Mat4,
}

pub(super) fn describe(own: &Own, corners: &[i32]) -> Vec<String> {
    let mut points: Vec<usize> = corners.iter().filter_map(|i| usize::try_from(*i).ok()).filter(|i| *i < own.positions.len()).collect();
    points.sort_unstable();
    points.dedup();
    let place = |i: usize| {
        let (p, m) = (own.positions[i].map(f64::from), own.to_model);
        [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
    };
    let (minus, plus): (Vec<usize>, Vec<usize>) = points.into_iter().partition(|i| place(*i)[0] < 0.0);
    [("x<0", minus), ("x>0", plus)]
        .into_iter()
        .map(|(side, list)| {
            if list.is_empty() {
                return format!("{side}: no points");
            }
            let at: Vec<[f64; 3]> = list.iter().map(|i| place(*i)).collect();
            let middle = [0, 1, 2].map(|a| {
                let (lo, hi) = at.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p[a]), hi.max(p[a])));
                format!("{lo:.4}..{hi:.4}")
            });
            let picture = |uvs: &[[f32; 2]]| {
                let pairs: Vec<([f64; 3], [f64; 2])> =
                    list.iter().zip(&at).filter_map(|(i, p)| Some((*p, uvs.get(*i)?.map(f64::from)))).collect();
                match plane(&pairs) {
                    Some([u, v]) => format!(
                        "u={:.3}{:+.3}x{:+.3}y v={:.3}{:+.3}x{:+.3}y (off by up to {:.3})",
                        u[0], u[1], u[2], v[0], v[1], v[2], error(&pairs, u, v)
                    ),
                    None => "none".to_owned(),
                }
            };
            let mut carry: BTreeMap<&str, f32> = BTreeMap::new();
            for w in list.iter().filter_map(|i| own.weights.get(*i)) {
                for (weight, bone) in w.weights.iter().zip(w.bones) {
                    let name = usize::try_from(bone).ok().and_then(|b| own.bones.get(b));
                    if let Some(name) = name.filter(|_| *weight > 0.0) {
                        *carry.entry(name).or_default() += weight / list.len() as f32;
                    }
                }
            }
            let mut carry: Vec<(&str, f32)> = carry.into_iter().collect();
            carry.sort_by(|a, b| b.1.total_cmp(&a.1));
            let carry: Vec<String> = carry.iter().take(4).map(|(n, w)| format!("{n} {w:.2}")).collect();
            format!(
                "{side}: {} points, x {} y {} z {}, picture {}, second picture {}, bones {}",
                list.len(),
                middle[0],
                middle[1],
                middle[2],
                picture(own.uvs),
                picture(own.uv2),
                carry.join(", ")
            )
        })
        .collect()
}

type Pair = ([f64; 3], [f64; 2]);

fn plane(pairs: &[Pair]) -> Option<[[f64; 3]; 2]> {
    if pairs.len() < 3 {
        return None;
    }
    let n = pairs.len() as f64;
    let mean = |f: &dyn Fn(&Pair) -> f64| pairs.iter().map(f).sum::<f64>() / n;
    let (mx, my) = (mean(&|p| p.0[0]), mean(&|p| p.0[1]));
    let xx = mean(&|p| (p.0[0] - mx).powi(2));
    let yy = mean(&|p| (p.0[1] - my).powi(2));
    let xy = mean(&|p| (p.0[0] - mx) * (p.0[1] - my));
    let det = xx * yy - xy * xy;
    if det <= xx * yy * 1e-9 {
        return None;
    }
    Some([0, 1].map(|k| {
        let mk = mean(&|p| p.1[k]);
        let xk = mean(&|p| (p.0[0] - mx) * (p.1[k] - mk));
        let yk = mean(&|p| (p.0[1] - my) * (p.1[k] - mk));
        let (b, c) = ((xk * yy - yk * xy) / det, (yk * xx - xk * xy) / det);
        [mk - b * mx - c * my, b, c]
    }))
}

fn error(pairs: &[Pair], u: [f64; 3], v: [f64; 3]) -> f64 {
    let at = |k: [f64; 3], p: &[f64; 3]| k[0] + k[1] * p[0] + k[2] * p[1];
    pairs.iter().map(|(p, uv)| (at(u, p) - uv[0]).abs().max((at(v, p) - uv[1]).abs())).fold(0.0, f64::max)
}
