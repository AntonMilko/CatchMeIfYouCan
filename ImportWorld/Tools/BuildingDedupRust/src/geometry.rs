use anyhow::{Result, bail, ensure};
use geo::{Area, Coord, LineString, Polygon, unary_union};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    f64::consts::{FRAC_PI_2, PI},
};

pub type P = [f64; 3];
pub type Tri = [P; 3];
pub const D: usize = 16;
pub fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: P, s: f64) -> P {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn length(a: P) -> f64 {
    dot(a, a).sqrt()
}
pub fn rotate(p: P, angle: f64) -> P {
    let (c, s) = (angle.cos(), angle.sin());
    [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]]
}
fn cross2(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

pub fn triangulate(vertices: &[P], faces: &[Vec<usize>]) -> Result<Vec<Tri>> {
    let mut triangles = Vec::new();
    for face in faces {
        let mut ids = face.clone();
        ensure!(ids.len() >= 3, "Face has fewer than 3 vertices");
        if ids.first() == ids.last() {
            ids.pop();
        }
        ensure!(ids.len() >= 3, "Degenerate face");
        let normal = (0..ids.len()).fold([0.; 3], |n, i| {
            add(
                n,
                cross(vertices[ids[i]], vertices[ids[(i + 1) % ids.len()]]),
            )
        });
        let dropped = (0..3)
            .max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))
            .unwrap();
        let axes: Vec<_> = (0..3).filter(|&x| x != dropped).collect();
        let project = |id: usize| [vertices[id][axes[0]], vertices[id][axes[1]], 0.];
        let signed = (0..ids.len())
            .map(|i| {
                let a = project(ids[i]);
                let b = project(ids[(i + 1) % ids.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>();
        ensure!(signed.abs() > 1e-12, "Zero-area face");
        let sign = signed.signum();
        while ids.len() > 3 {
            let n = ids.len();
            if let Some(i) = (0..n).find(|&i| {
                cross2(
                    project(ids[(i + n - 1) % n]),
                    project(ids[i]),
                    project(ids[(i + 1) % n]),
                )
                .abs()
                    < 1e-12
            }) {
                ids.remove(i);
            } else {
                break;
            }
        }
        while ids.len() > 3 {
            let n = ids.len();
            let mut found = false;
            for i in 0..n {
                let (a, b, c) = (ids[(i + n - 1) % n], ids[i], ids[(i + 1) % n]);
                let (pa, pb, pc) = (project(a), project(b), project(c));
                if sign * cross2(pa, pb, pc) <= 1e-12 {
                    continue;
                }
                let inside = ids.iter().any(|&k| {
                    k != a && k != b && k != c && {
                        let p = project(k);
                        [cross2(pa, pb, p), cross2(pb, pc, p), cross2(pc, pa, p)]
                            .iter()
                            .all(|v| sign * v >= -1e-12)
                    }
                });
                if !inside {
                    triangles.push([vertices[a], vertices[b], vertices[c]]);
                    ids.remove(i);
                    found = true;
                    break;
                }
            }
            if !found {
                bail!("Cannot triangulate concave/invalid face without guessing")
            }
        }
        if ids.len() == 3 {
            triangles.push([vertices[ids[0]], vertices[ids[1]], vertices[ids[2]]]);
        }
    }
    triangles.retain(|t| length(cross(sub(t[1], t[0]), sub(t[2], t[0]))) > 1e-12);
    ensure!(!triangles.is_empty(), "No surface triangles");
    Ok(triangles)
}

fn cycle_min(ids: &[usize]) -> Vec<usize> {
    let mut best: Option<Vec<usize>> = None;
    for reverse in [false, true] {
        let v: Vec<_> = if reverse {
            ids.iter().rev().copied().collect()
        } else {
            ids.to_vec()
        };
        for start in 0..v.len() {
            let c: Vec<_> = (0..v.len()).map(|i| v[(i + start) % v.len()]).collect();
            if best.as_ref().is_none_or(|b| c < *b) {
                best = Some(c)
            }
        }
    }
    best.unwrap_or_default()
}
pub fn canonical(vertices: &[P], faces: &[Vec<usize>]) -> (String, Vec<P>, f64) {
    let mut best: Option<(Vec<u8>, Vec<P>, f64)> = None;
    for turn in 0..4 {
        let angle = turn as f64 * FRAC_PI_2;
        let v: Vec<_> = vertices.iter().map(|&p| rotate(p, angle)).collect();
        let quantized: Vec<[i64; 3]> = v
            .iter()
            .map(|p| p.map(|x| (x / 1e-6).round() as i64))
            .collect();
        let mut unique = quantized.clone();
        unique.sort();
        unique.dedup();
        let map: BTreeMap<_, _> = unique.iter().enumerate().map(|(i, p)| (*p, i)).collect();
        let mut topo: Vec<_> = faces
            .iter()
            .map(|f| cycle_min(&f.iter().map(|&i| map[&quantized[i]]).collect::<Vec<_>>()))
            .collect();
        topo.sort();
        let mut bytes = Vec::new();
        for p in unique {
            for x in p {
                bytes.extend(x.to_le_bytes())
            }
        }
        bytes.extend(b"TOPOLOGY");
        for f in topo {
            bytes.extend((f.len() as u64).to_le_bytes());
            for x in f {
                bytes.extend((x as u64).to_le_bytes());
            }
        }
        if best.as_ref().is_none_or(|b| bytes < b.0) {
            best = Some((bytes, v, angle));
        }
    }
    let (bytes, v, angle) = best.unwrap();
    (format!("{:x}", Sha256::digest(bytes)), v, angle)
}

/// No bounding width, length, height, diameter or bounding-box ratio is used.
pub fn descriptor(vertices: &[P], faces: &[Vec<usize>], triangles: &[Tri]) -> Result<[f64; D]> {
    let mut projected = Vec::new();
    let mut surface = 0.;
    for t in triangles {
        surface += length(cross(sub(t[1], t[0]), sub(t[2], t[0]))) / 2.;
        let mut xy = [t[0], t[1], t[2]];
        let signed = cross2(xy[0], xy[1], xy[2]);
        if signed.abs() < 1e-8 {
            continue;
        }
        if signed < 0. {
            xy.swap(1, 2)
        }
        projected.push(Polygon::new(
            LineString::new(xy.iter().map(|p| Coord { x: p[0], y: p[1] }).collect()),
            vec![],
        ));
    }
    ensure!(!projected.is_empty(), "No projected footprint");
    let footprint = unary_union(&projected);
    let area = footprint.unsigned_area();
    let (mut perimeter, mut lengths, mut angles, mut holes) = (0., Vec::new(), [0.; 6], 0usize);
    for polygon in &footprint.0 {
        holes += polygon.interiors().len();
        for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors().iter()) {
            let mut points: Vec<P> = ring.0.iter().map(|p| [p.x, p.y, 0.]).collect();
            if points.first() == points.last() {
                points.pop();
            }
            // Millimetre numerical simplification only, not replacement tolerance.
            loop {
                let n = points.len();
                if n <= 3 {
                    break;
                }
                let removable = (0..n).find(|&i| {
                    let (a, b, c) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
                    cross2(a, b, c).abs() / length(sub(c, a)).max(1e-12) < 0.001
                });
                if let Some(i) = removable {
                    points.remove(i);
                } else {
                    break;
                }
            }
            for i in 0..points.len() {
                let (a, b, c) = (
                    points[(i + points.len() - 1) % points.len()],
                    points[i],
                    points[(i + 1) % points.len()],
                );
                let length_edge = length(sub(c, b));
                if length_edge < 1e-8 {
                    continue;
                }
                perimeter += length_edge;
                lengths.push(length_edge);
                let u = sub(a, b);
                let v = sub(c, b);
                let angle = (dot(u, v) / (length(u) * length(v)).max(1e-20))
                    .clamp(-1., 1.)
                    .acos()
                    * 180.
                    / PI;
                // Smooth bins: a tiny perturbation around 90 degrees must not
                // move a whole corner abruptly from one bin to another.
                let position = (angle / 30. - 0.5).clamp(0., 5.);
                let low = position.floor() as usize;
                let fraction = position - low as f64;
                angles[low] += 1. - fraction;
                angles[(low + 1).min(5)] += fraction;
            }
        }
    }
    ensure!(perimeter > 1e-8 && area > 1e-10, "Degenerate footprint");
    lengths.sort_by(f64::total_cmp);
    let total_angles = angles.iter().sum::<f64>().max(1.);
    let mut f = [0.; D];
    f[0] = perimeter.ln_1p();
    f[1] = area.ln_1p();
    f[2] = surface.ln_1p();
    f[3] = 4. * PI * area / (perimeter * perimeter);
    f[4] = (holes as f64).ln_1p();
    f[5] = (footprint.0.len() as f64).ln_1p();
    f[6] = (vertices.len() as f64).ln_1p();
    f[7] = (faces.len() as f64).ln_1p();
    for i in 0..6 {
        f[i + 8] = angles[i] / total_angles
    }
    f[14] = lengths[lengths.len() / 4] / perimeter;
    f[15] = lengths[lengths.len() * 3 / 4] / perimeter;
    ensure!(f.iter().all(|x| x.is_finite()), "Non-finite descriptor");
    Ok(f)
}

pub fn nearest_on_triangle(p: P, t: &Tri) -> P {
    let (a, b, c) = (t[0], t[1], t[2]);
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0. && d2 <= 0. {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0. && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0. && d1 >= 0. && d3 <= 0. {
        return add(a, mul(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0. && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0. && d2 >= 0. && d6 <= 0. {
        return add(a, mul(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0. && (d4 - d3) >= 0. && (d5 - d6) >= 0. {
        return add(b, mul(sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6))));
    }
    let inv = 1. / (va + vb + vc);
    add(a, add(mul(ab, vb * inv), mul(ac, vc * inv)))
}
pub fn nearest_surface(p: P, triangles: &[Tri]) -> P {
    triangles
        .iter()
        .map(|t| nearest_on_triangle(p, t))
        .min_by(|&a, &b| dot(sub(p, a), sub(p, a)).total_cmp(&dot(sub(p, b), sub(p, b))))
        .unwrap()
}
pub fn sample(vertices: &[P], triangles: &[Tri], n: usize) -> Vec<P> {
    let mut points = Vec::new();
    for i in 0..vertices.len().min(64) {
        points.push(vertices[i * vertices.len() / vertices.len().min(64)])
    }
    let mut cumulative = Vec::new();
    let mut total = 0.;
    for t in triangles {
        total += length(cross(sub(t[1], t[0]), sub(t[2], t[0]))) / 2.;
        cumulative.push(total);
    }
    let mut seed = 73129u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 11) as f64) / (1u64 << 53) as f64
    };
    for i in 0..n {
        let position = (i as f64 + 0.5) / n as f64 * total;
        let index = cumulative
            .partition_point(|&v| v < position)
            .min(triangles.len() - 1);
        let t = triangles[index];
        let (mut u, mut v) = (random(), random());
        if u + v > 1. {
            u = 1. - u;
            v = 1. - v;
        }
        points.push(add(
            t[0],
            add(mul(sub(t[1], t[0]), u), mul(sub(t[2], t[0]), v)),
        ));
    }
    points
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Metrics {
    pub max_m: f64,
    pub p95_m: f64,
    pub rms_m: f64,
    pub yaw_b_to_a: f64,
    pub translation_b_to_a: P,
    pub samples: usize,
}
fn evaluate(a: &[P], ta: &[Tri], b: &[P], tb: &[Tri], angle: f64, translation: P) -> Metrics {
    let mut d: Vec<_> = b
        .iter()
        .map(|&p| {
            let q = add(rotate(p, angle), translation);
            length(sub(q, nearest_surface(q, ta)))
        })
        .collect();
    d.extend(a.iter().map(|&p| {
        let q = rotate(sub(p, translation), -angle);
        length(sub(q, nearest_surface(q, tb)))
    }));
    d.sort_by(f64::total_cmp);
    Metrics {
        max_m: *d.last().unwrap(),
        p95_m: d[((d.len() - 1) as f64 * 0.95) as usize],
        rms_m: (d.iter().map(|v| v * v).sum::<f64>() / d.len() as f64).sqrt(),
        yaw_b_to_a: angle,
        translation_b_to_a: translation,
        samples: d.len(),
    }
}
fn alignment(source: &[P], target: &[P]) -> (f64, P) {
    let a = mul(
        source.iter().copied().fold([0.; 3], add),
        1. / source.len() as f64,
    );
    let b = mul(
        target.iter().copied().fold([0.; 3], add),
        1. / target.len() as f64,
    );
    let (mut sine, mut cosine) = (0., 0.);
    for (&p, &q) in source.iter().zip(target) {
        let x = sub(p, a);
        let y = sub(q, b);
        sine += x[0] * y[1] - x[1] * y[0];
        cosine += x[0] * y[0] + x[1] * y[1];
    }
    let angle = sine.atan2(cosine);
    (angle, sub(b, rotate(a, angle)))
}
pub fn compare(
    a: &[P],
    ta: &[Tri],
    b: &[P],
    tb: &[Tri],
    active: &impl Fn() -> bool,
) -> Option<Metrics> {
    if !active() {
        return None;
    }
    let mut best = evaluate(a, ta, b, tb, 0., [0.; 3]);
    if best.max_m < 1e-7 {
        return Some(best);
    }
    let ca: Vec<_> = a
        .iter()
        .step_by((a.len() / 48).max(1))
        .copied()
        .take(48)
        .collect();
    let cb: Vec<_> = b
        .iter()
        .step_by((b.len() / 48).max(1))
        .copied()
        .take(48)
        .collect();
    let mut starts = Vec::new();
    for turn in 0..4 {
        if !active() {
            return None;
        }
        let (mut angle, mut t) = (turn as f64 * FRAC_PI_2, [0.; 3]);
        for _ in 0..8 {
            let source: Vec<_> = cb.iter().map(|&p| add(rotate(p, angle), t)).collect();
            let target: Vec<_> = source
                .iter()
                .map(|&p| {
                    *ca.iter()
                        .min_by(|&&x, &&y| length(sub(p, x)).total_cmp(&length(sub(p, y))))
                        .unwrap()
                })
                .collect();
            let (da, dt) = alignment(&source, &target);
            angle += da;
            t = add(rotate(t, da), dt);
        }
        let score = cb
            .iter()
            .map(|&p| {
                let q = add(rotate(p, angle), t);
                ca.iter()
                    .map(|&x| dot(sub(q, x), sub(q, x)))
                    .fold(f64::INFINITY, f64::min)
            })
            .sum::<f64>();
        starts.push((score, angle, t));
    }
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, mut angle, mut t) in starts.into_iter().take(2) {
        for _ in 0..4 {
            if !active() {
                return None;
            }
            let source: Vec<_> = cb.iter().map(|&p| add(rotate(p, angle), t)).collect();
            let target: Vec<_> = source.iter().map(|&p| nearest_surface(p, ta)).collect();
            let (da, dt) = alignment(&source, &target);
            angle += da;
            t = add(rotate(t, da), dt);
        }
        if !active() {
            return None;
        }
        let result = evaluate(a, ta, b, tb, angle, t);
        if result
            .max_m
            .total_cmp(&best.max_m)
            .then_with(|| result.rms_m.total_cmp(&best.rms_m))
            == Ordering::Less
        {
            best = result
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn prism(outline: &[[f64; 2]], height: f64) -> (Vec<P>, Vec<Vec<usize>>) {
        let n = outline.len();
        let v = [0., height]
            .iter()
            .flat_map(|&z| outline.iter().map(move |p| [p[0], p[1], z]))
            .collect();
        let mut f = vec![(0..n).rev().collect(), (n..2 * n).collect()];
        for i in 0..n {
            f.push(vec![i, (i + 1) % n, (i + 1) % n + n, i + n])
        }
        (v, f)
    }
    #[test]
    fn triangle_distances() {
        let t = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        assert!(length(sub(nearest_on_triangle([0.2, 0.2, 1.], &t), [0.2, 0.2, 0.])) < 1e-12);
        assert_eq!(nearest_on_triangle([2., 0., 0.], &t), [1., 0., 0.]);
    }
    #[test]
    fn concave_notch_is_not_filled() {
        let (v, f) = prism(
            &[
                [0., 0.],
                [20., 0.],
                [20., 5.],
                [5., 5.],
                [5., 10.],
                [0., 10.],
            ],
            8.,
        );
        let t = triangulate(&v, &f).unwrap();
        assert!((length(sub([15., 8., 8.], nearest_surface([15., 8., 8.], &t))) - 3.).abs() < 1e-8);
    }
    #[test]
    fn projection_keeps_l_shape_area_perimeter() {
        let (v, f) = prism(
            &[
                [0., 0.],
                [20., 0.],
                [20., 5.],
                [5., 5.],
                [5., 10.],
                [0., 10.],
            ],
            8.,
        );
        let d = descriptor(&v, &f, &triangulate(&v, &f).unwrap()).unwrap();
        assert!((d[0].exp_m1() - 60.).abs() < 0.001);
        assert!((d[1].exp_m1() - 125.).abs() < 0.001);
    }
    #[test]
    fn descriptor_ignores_position_and_yaw() {
        let (v, f) = prism(&[[0., 0.], [20., 0.], [20., 10.], [0., 10.]], 8.);
        let t = triangulate(&v, &f).unwrap();
        let a = descriptor(&v, &f, &t).unwrap();
        let w: Vec<_> = v
            .iter()
            .map(|&p| add(rotate(p, 0.37), [10., -15., 7.]))
            .collect();
        let b = descriptor(&w, &f, &triangulate(&w, &f).unwrap()).unwrap();
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 0.001, "{x} != {y}");
        }
    }
    #[test]
    fn exact_key_preserves_connectivity() {
        let (v, f) = prism(&[[0., 0.], [20., 0.], [20., 10.], [0., 10.]], 8.);
        assert_ne!(canonical(&v, &f).0, canonical(&v, &f[1..]).0);
        let w: Vec<_> = v.iter().map(|&p| rotate(p, FRAC_PI_2)).collect();
        assert_eq!(canonical(&v, &f).0, canonical(&w, &f).0);
    }
    #[test]
    fn rotated_surface_alignment() {
        let (v, f) = prism(
            &[
                [0., 0.],
                [20., 0.],
                [20., 5.],
                [5., 5.],
                [5., 10.],
                [0., 10.],
            ],
            8.,
        );
        let t = triangulate(&v, &f).unwrap();
        let w: Vec<_> = v
            .iter()
            .map(|&p| add(rotate(p, 0.12), [0.1, -0.2, 0.05]))
            .collect();
        let u = triangulate(&w, &f).unwrap();
        let result = compare(&sample(&v, &t, 48), &t, &sample(&w, &u, 48), &u, &|| true).unwrap();
        assert!(result.max_m < 0.1, "{}", result.max_m);
    }
    #[test]
    fn deadline_cancels() {
        let (v, f) = prism(&[[0., 0.], [2., 0.], [2., 1.], [0., 1.]], 1.);
        let t = triangulate(&v, &f).unwrap();
        assert!(compare(&v, &t, &v, &t, &|| false).is_none());
    }
    #[test]
    fn missing_roof_is_detected() {
        let (v, f) = prism(&[[0., 0.], [20., 0.], [20., 10.], [0., 10.]], 8.);
        let t = triangulate(&v, &f).unwrap();
        let mut open = f.clone();
        open.remove(1);
        let other = triangulate(&v, &open).unwrap();
        let result = compare(
            &sample(&v, &t, 64),
            &t,
            &sample(&v, &other, 64),
            &other,
            &|| true,
        )
        .unwrap();
        assert!(result.max_m > 1.);
    }
    #[test]
    fn different_tessellation_same_surface() {
        let (v, f) = prism(&[[0., 0.], [20., 0.], [20., 10.], [0., 10.]], 8.);
        let t = triangulate(&v, &f).unwrap();
        let mut other = Vec::new();
        for tri in &t {
            let center = mul(add(add(tri[0], tri[1]), tri[2]), 1. / 3.);
            other.extend([
                [tri[0], tri[1], center],
                [tri[1], tri[2], center],
                [tri[2], tri[0], center],
            ]);
        }
        let result = compare(
            &sample(&v, &t, 32),
            &t,
            &sample(&v, &other, 32),
            &other,
            &|| true,
        )
        .unwrap();
        assert!(result.max_m < 1e-7);
    }
    #[test]
    fn footprint_preserves_courtyard() {
        let outline = [
            [0., 0.],
            [10., 0.],
            [10., 10.],
            [0., 10.],
            [3., 3.],
            [7., 3.],
            [7., 7.],
            [3., 7.],
        ];
        let v: Vec<P> = [0., 8.]
            .iter()
            .flat_map(|&z| outline.iter().map(move |p| [p[0], p[1], z]))
            .collect();
        let mut f = Vec::new();
        for i in 0..4 {
            let j = (i + 1) % 4;
            f.push(vec![i + 8, j + 8, j + 12, i + 12]);
            f.push(vec![i, i + 4, j + 4, j]);
            f.push(vec![i, j, j + 8, i + 8]);
            f.push(vec![i + 4, i + 12, j + 12, j + 4]);
        }
        let d = descriptor(&v, &f, &triangulate(&v, &f).unwrap()).unwrap();
        assert!((d[0].exp_m1() - 56.).abs() < 0.001);
        assert!((d[1].exp_m1() - 84.).abs() < 0.001);
        assert!((d[4].exp_m1() - 1.).abs() < 0.001);
    }
}
