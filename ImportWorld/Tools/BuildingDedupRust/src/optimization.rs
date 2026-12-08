//! Scale-independent reuse and shared primitive/modular templates.
use crate::geometry::{self as g, Metrics, P, Tri};
use anyhow::{Result, ensure};
use geo::{
    Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon, TriangulateEarcut, unary_union,
};
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI};

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Component {
    pub template: String,
    pub center: P,
    pub size: P,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct PrimitiveFit {
    pub kind: String,
    pub components: Vec<Component>,
    pub normalized_error: f64,
    pub error_bound_m: f64,
    pub holes: usize,
    pub bottom: bool,
}
pub struct Template {
    pub name: String,
    pub vertices: Vec<P>,
    pub triangles: Vec<Tri>,
}

pub fn normalize(vertices: &[P]) -> Result<(Vec<P>, P)> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for p in vertices {
        for i in 0..3 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }
    let scale = std::array::from_fn(|i| high[i] - low[i]);
    ensure!(
        scale.iter().all(|v| v.is_finite() && *v > 1e-7),
        "Degenerate normalization"
    );
    // The stored box centre already is the midpoint; keeping origin unchanged
    // preserves the exact placement matrix. Extents are used ONLY for scaling.
    Ok((
        vertices
            .iter()
            .map(|p| std::array::from_fn(|i| p[i] / scale[i]))
            .collect(),
        scale,
    ))
}
pub fn footprint(triangles: &[Tri]) -> MultiPolygon<f64> {
    let polygons: Vec<_> = triangles
        .iter()
        .filter_map(|t| {
            let mut p = [t[0], t[1], t[2]];
            let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
            if area.abs() < 1e-10 {
                return None;
            }
            if area < 0. {
                p.swap(1, 2)
            }
            Some(Polygon::new(
                LineString::new(p.iter().map(|v| Coord { x: v[0], y: v[1] }).collect()),
                vec![],
            ))
        })
        .collect();
    unary_union(&polygons)
}
fn prism(outline: &[[f64; 2]], bottom: bool) -> Template {
    let n = outline.len();
    let vertices: Vec<P> = [-0.5, 0.5]
        .iter()
        .flat_map(|&z| outline.iter().map(move |p| [p[0], p[1], z]))
        .collect();
    let mut faces = vec![(n..2 * n).collect::<Vec<_>>()];
    if bottom {
        faces.push((0..n).rev().collect());
    }
    for i in 0..n {
        faces.push(vec![i, (i + 1) % n, (i + 1) % n + n, i + n]);
    }
    let triangles = g::triangulate(&vertices, &faces).unwrap();
    Template {
        name: String::new(),
        vertices,
        triangles,
    }
}
pub fn templates(bottom: bool) -> Vec<Template> {
    let mut all = Vec::new();
    let mut cube = prism(
        &[[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]],
        bottom,
    );
    cube.name = "box".into();
    all.push(cube);
    for n in [3, 5, 6, 8, 64] {
        let mut outline: Vec<_> = (0..n)
            .map(|i| {
                let a = 2. * PI * i as f64 / n as f64;
                [0.5 * a.cos(), 0.5 * a.sin()]
            })
            .collect();
        for axis in 0..2 {
            let low = outline
                .iter()
                .map(|p| p[axis])
                .fold(f64::INFINITY, f64::min);
            let high = outline
                .iter()
                .map(|p| p[axis])
                .fold(f64::NEG_INFINITY, f64::max);
            for point in &mut outline {
                point[axis] = (point[axis] - (low + high) / 2.) / (high - low);
            }
        }
        let mut t = prism(&outline, bottom);
        t.name = if n == 64 {
            "cylinder".into()
        } else {
            format!("prism_{n}")
        };
        all.push(t);
    }
    for wall in [0., 0.25] {
        let vertices = vec![
            [-0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5],
            [0.5, 0.5, -0.5],
            [-0.5, 0.5, -0.5],
            [-0.5, -0.5, wall],
            [0.5, -0.5, wall],
            [0.5, 0.5, wall],
            [-0.5, 0.5, wall],
            [-0.5, 0., 0.5],
            [0.5, 0., 0.5],
        ];
        let mut faces = vec![
            vec![0, 1, 5, 4],
            vec![1, 2, 6, 9, 5],
            vec![2, 3, 7, 6],
            vec![3, 0, 4, 8, 7],
            vec![4, 5, 9, 8],
            vec![8, 9, 6, 7],
        ];
        if bottom {
            faces.push(vec![3, 2, 1, 0]);
        }
        let triangles = g::triangulate(&vertices, &faces).unwrap();
        all.push(Template {
            name: format!("gable_{}", if wall == 0. { "half" } else { "quarter" }),
            vertices,
            triangles,
        });
    }
    all
}
pub fn library() -> serde_json::Value {
    let mut items = templates(true);
    let rotated: Vec<_> = items
        .iter()
        .filter(|t| t.name.starts_with("gable_") || t.name.starts_with("prism_"))
        .flat_map(|t| {
            (1..if t.name.starts_with("gable_") { 2 } else { 4 }).map(move |turn| Template {
                name: format!("{}_rot{}", t.name, turn * 90),
                vertices: t
                    .vertices
                    .iter()
                    .map(|&p| g::rotate(p, turn as f64 * FRAC_PI_2))
                    .collect(),
                triangles: t
                    .triangles
                    .iter()
                    .map(|q| q.map(|p| g::rotate(p, turn as f64 * FRAC_PI_2)))
                    .collect(),
            })
        })
        .collect();
    items.extend(rotated);
    serde_json::json!(items.iter().map(|t|serde_json::json!({"name":t.name,"vertices_unit":t.vertices,"triangles_unit":t.triangles})).collect::<Vec<_>>())
}

pub fn compose(a: [[f64; 4]; 4], b: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}
pub fn affine(angle: f64, translation: P) -> [[f64; 4]; 4] {
    let mut m = [[0.; 4]; 4];
    m[3][3] = 1.;
    for j in 0..3 {
        let mut v = [0.; 3];
        v[j] = 1.;
        let r = g::rotate(v, angle);
        for i in 0..3 {
            m[i][j] = r[i];
        }
    }
    for i in 0..3 {
        m[i][3] = translation[i];
    }
    m
}

/// Quarter turns and translation only: composition with nonuniform instance
/// scaling remains representable by Unreal TRS, with no shear matrix required.
pub fn compare(
    a: &[P],
    ta: &[Tri],
    b: &[P],
    tb: &[Tri],
    active: &impl Fn() -> bool,
) -> Option<Metrics> {
    let mut best: Option<Metrics> = None;
    for turn in 0..4 {
        if !active() {
            return None;
        }
        let angle = turn as f64 * FRAC_PI_2;
        let moved: Vec<_> = b.iter().map(|&p| g::rotate(p, angle)).collect();
        let mut t = [0.; 3];
        // Retain the exact centred pose as well as the translated refinement.
        for iteration in 0..4 {
            if !active() {
                return None;
            }
            if iteration > 0 {
                let shift = moved
                    .iter()
                    .map(|&p| {
                        let q = g::add(p, t);
                        g::sub(g::nearest_surface(q, ta), q)
                    })
                    .fold([0.; 3], g::add);
                t = g::add(t, g::mul(shift, 1. / moved.len() as f64));
            }
            let mut distances: Vec<_> = moved
                .iter()
                .map(|&p| {
                    let q = g::add(p, t);
                    g::length(g::sub(q, g::nearest_surface(q, ta)))
                })
                .collect();
            distances.extend(a.iter().map(|&p| {
                let q = g::rotate(g::sub(p, t), -angle);
                g::length(g::sub(q, g::nearest_surface(q, tb)))
            }));
            distances.sort_by(f64::total_cmp);
            let result = Metrics {
                max_m: *distances.last().unwrap(),
                p95_m: distances[(distances.len() - 1) * 95 / 100],
                rms_m: (distances.iter().map(|d| d * d).sum::<f64>() / distances.len() as f64)
                    .sqrt(),
                yaw_b_to_a: angle,
                translation_b_to_a: t,
                samples: distances.len(),
            };
            if best
                .as_ref()
                .is_none_or(|old| (result.max_m, result.rms_m) < (old.max_m, old.rms_m))
            {
                best = Some(result)
            }
            if best.as_ref().is_some_and(|v| v.max_m < 1e-7) {
                return best;
            }
        }
    }
    best
}
fn measure(a: &[P], ta: &[Tri], b: &[P], tb: &[Tri]) -> f64 {
    let forward = b
        .iter()
        .map(|&p| g::length(g::sub(p, g::nearest_surface(p, ta))));
    let backward = a
        .iter()
        .map(|&p| g::length(g::sub(p, g::nearest_surface(p, tb))));
    forward.chain(backward).fold(0., f64::max)
}
fn snap_values(mut values: Vec<f64>, tolerance: f64) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    let mut out = Vec::new();
    let mut i = 0;
    while i < values.len() {
        let start = i;
        while i < values.len() && values[i] - values[start] <= tolerance {
            i += 1;
        }
        out.push(values[start..i].iter().sum::<f64>() / (i - start) as f64);
    }
    out
}
fn near(value: f64, levels: &[f64]) -> f64 {
    *levels
        .iter()
        .min_by(|&&a, &&b| (value - a).abs().total_cmp(&(value - b).abs()))
        .unwrap()
}

/// Scanline rectangle partition, even-odd holes intact. Adjacent spans merge;
/// arbitrary L/U/courtyard prisms reuse the ONE box mesh with multiple instances.
pub fn rectangle_partition(
    fp: &MultiPolygon<f64>,
    scale: P,
) -> Option<(Vec<Component>, MultiPolygon<f64>)> {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for p in &fp.0 {
        for ring in std::iter::once(p.exterior()).chain(p.interiors()) {
            for v in &ring.0 {
                xs.push(v.x);
                ys.push(v.y);
            }
        }
    }
    if xs.is_empty() {
        return None;
    }
    let xs = snap_values(xs, (3. / scale[0]).min(0.02));
    let ys = snap_values(ys, (3. / scale[1]).min(0.02));
    let mut polygons = Vec::new();
    for p in &fp.0 {
        let mut rings = Vec::new();
        for ring in std::iter::once(p.exterior()).chain(p.interiors()) {
            let mut points: Vec<Coord> = ring
                .0
                .iter()
                .map(|p| Coord {
                    x: near(p.x, &xs),
                    y: near(p.y, &ys),
                })
                .collect();
            points.dedup();
            if points.first() != points.last() {
                points.push(points[0]);
            }
            if points.len() < 5 {
                return None;
            }
            if points
                .windows(2)
                .any(|w| w[0].x != w[1].x && w[0].y != w[1].y)
            {
                return None;
            }
            let ring = LineString::new(points);
            if Polygon::new(ring.clone(), vec![]).unsigned_area() < 1e-8 {
                return None;
            }
            rings.push(ring);
        }
        let exterior = rings.remove(0);
        polygons.push(Polygon::new(exterior, rings));
    }
    let snapped = MultiPolygon(polygons);
    let source_holes: usize = fp.0.iter().map(|p| p.interiors().len()).sum();
    let normalized = unary_union(&snapped.0);
    if normalized.0.len() != fp.0.len()
        || normalized
            .0
            .iter()
            .map(|p| p.interiors().len())
            .sum::<usize>()
            != source_holes
    {
        return None;
    }
    let difference = fp.xor(&normalized).unsigned_area();
    if difference > fp.unsigned_area() * 0.05 {
        return None;
    }
    let mut rectangles: Vec<[f64; 4]> = Vec::new();
    for y in ys.windows(2) {
        if y[1] - y[0] < 1e-8 {
            continue;
        }
        let mid = (y[0] + y[1]) / 2.;
        let mut intersections = Vec::new();
        for p in &normalized.0 {
            for ring in std::iter::once(p.exterior()).chain(p.interiors()) {
                for e in ring.0.windows(2) {
                    if (e[0].y <= mid && mid < e[1].y) || (e[1].y <= mid && mid < e[0].y) {
                        intersections.push(e[0].x);
                    }
                }
            }
        }
        intersections.sort_by(f64::total_cmp);
        if intersections.len() % 2 != 0 {
            return None;
        }
        for pair in intersections.as_chunks::<2>().0 {
            if pair[1] - pair[0] < 1e-8 {
                continue;
            }
            if let Some(r) = rectangles
                .iter_mut()
                .find(|r| r[0] == pair[0] && r[2] == pair[1] && r[3] == y[0])
            {
                r[3] = y[1];
            } else {
                rectangles.push([pair[0], y[0], pair[1], y[1]]);
            }
        }
    }
    if rectangles.is_empty() || rectangles.len() > 64 {
        return None;
    }
    let parts = rectangles
        .iter()
        .map(|r| Component {
            template: "box".into(),
            center: [(r[0] + r[2]) / 2., (r[1] + r[3]) / 2., 0.],
            size: [r[2] - r[0], r[3] - r[1], 1.],
        })
        .collect();
    Some((parts, normalized))
}
fn extruded(fp: &MultiPolygon<f64>, bottom: bool) -> Vec<Tri> {
    let mut tris = Vec::new();
    for polygon in &fp.0 {
        for tri in polygon.earcut_triangles() {
            let points = [tri.v1(), tri.v2(), tri.v3()];
            tris.push(points.map(|p| [p.x, p.y, 0.5]));
            if bottom {
                tris.push(points.map(|p| [p.x, p.y, -0.5]));
            }
        }
        for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors()) {
            for e in ring.0.windows(2) {
                let (a, b) = ([e[0].x, e[0].y, -0.5], [e[1].x, e[1].y, -0.5]);
                let (c, d) = ([b[0], b[1], 0.5], [a[0], a[1], 0.5]);
                tris.extend([[a, b, c], [a, c, d]]);
            }
        }
    }
    tris
}
pub fn classify(
    vertices: &[P],
    triangles: &[Tri],
    scale: P,
    bottom: bool,
    active: &impl Fn() -> bool,
) -> Option<PrimitiveFit> {
    if !active() {
        return None;
    }
    let fp = footprint(triangles);
    let holes = fp.0.iter().map(|p| p.interiors().len()).sum::<usize>();
    let points = g::sample(vertices, triangles, 96);
    let max_scale = scale.into_iter().fold(0., f64::max);
    let mut best: Option<PrimitiveFit> = None;
    if let Some((parts, snapped)) = rectangle_partition(&fp, scale) {
        let tris = extruded(&snapped, bottom);
        let v: Vec<_> = tris.iter().flatten().copied().collect();
        let samples = g::sample(&v, &tris, 128);
        let error = measure(&points, triangles, &samples, &tris);
        if error * max_scale <= 3. && error <= 0.05 {
            best = Some(PrimitiveFit {
                kind: if parts.len() == 1 {
                    "box"
                } else {
                    "modular_boxes"
                }
                .into(),
                components: parts,
                normalized_error: error,
                error_bound_m: error * max_scale,
                holes,
                bottom,
            });
        }
    }
    if best
        .as_ref()
        .is_some_and(|p| p.error_bound_m < 0.05 && p.normalized_error < 0.005)
    {
        return best;
    }
    if holes == 0 && fp.0.len() == 1 {
        let ratio = fp.unsigned_area();
        for t in templates(bottom) {
            if !active() {
                return None;
            }
            if t.name == "box" {
                continue;
            }
            let round = t.name == "cylinder" || t.name.starts_with("prism_");
            if (round && ratio > 0.92) || (!round && ratio < 0.92) {
                continue;
            }
            // Gable ridge may run along either local horizontal axis.
            for turn in 0..if t.name == "cylinder" {
                1
            } else if round {
                4
            } else {
                2
            } {
                let a = turn as f64 * FRAC_PI_2;
                let v: Vec<_> = t.vertices.iter().map(|&p| g::rotate(p, a)).collect();
                let tris: Vec<_> = t
                    .triangles
                    .iter()
                    .map(|q| q.map(|p| g::rotate(p, a)))
                    .collect();
                let samples = g::sample(&v, &tris, 96);
                let error = measure(&points, triangles, &samples, &tris);
                if error <= 0.05
                    && error * max_scale <= 3.
                    && best.as_ref().is_none_or(|old| error < old.normalized_error)
                {
                    best = Some(PrimitiveFit {
                        kind: t.name.clone(),
                        components: vec![Component {
                            template: format!(
                                "{}{}",
                                t.name,
                                if turn > 0 {
                                    format!("_rot{}", turn * 90)
                                } else {
                                    String::new()
                                }
                            ),
                            center: [0.; 3],
                            size: [1.; 3],
                        }],
                        normalized_error: error,
                        error_bound_m: error * max_scale,
                        holes: 0,
                        bottom,
                    });
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(outline: &[[f64; 2]]) -> (Vec<P>, Vec<Tri>) {
        let t = prism(outline, false);
        (t.vertices, t.triangles)
    }
    #[test]
    fn scale_normalization_matches_different_sizes() {
        let (v, t) = source(&[[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]);
        let scaled: Vec<_> = v
            .iter()
            .map(|p| [p[0] * 12., p[1] * 4., p[2] * 8.])
            .collect();
        let (n, s) = normalize(&scaled).unwrap();
        assert_eq!(s, [12., 4., 8.]);
        assert_eq!(n, v);
        assert!(
            compare(
                &g::sample(&v, &t, 32),
                &t,
                &g::sample(&n, &t, 32),
                &t,
                &|| true
            )
            .unwrap()
            .max_m
                < 1e-8
        );
    }
    #[test]
    fn box_with_subdivided_walls_is_primitive() {
        let (v, t) = source(&[
            [-0.5, -0.5],
            [0., -0.5],
            [0.5, -0.5],
            [0.5, 0.5],
            [0., 0.5],
            [-0.5, 0.5],
        ]);
        assert_eq!(
            classify(&v, &t, [20., 10., 8.], false, &|| true)
                .unwrap()
                .kind,
            "box"
        );
    }
    #[test]
    fn l_shape_partitions_without_filling_notch() {
        let (v, t) = source(&[
            [-0.5, -0.5],
            [0.5, -0.5],
            [0.5, 0.],
            [0., 0.],
            [0., 0.5],
            [-0.5, 0.5],
        ]);
        let fp = footprint(&t);
        let (parts, _) = rectangle_partition(&fp, [20., 20., 8.]).unwrap();
        let area: f64 = parts.iter().map(|p| p.size[0] * p.size[1]).sum();
        assert!((area - 0.75).abs() < 1e-8);
        assert_eq!(parts.len(), 2);
        assert_eq!(
            classify(&v, &t, [20., 20., 8.], false, &|| true)
                .unwrap()
                .kind,
            "modular_boxes"
        );
    }
    #[test]
    fn courtyard_not_filled() {
        let outer = LineString::from(vec![
            (-0.5, -0.5),
            (0.5, -0.5),
            (0.5, 0.5),
            (-0.5, 0.5),
            (-0.5, -0.5),
        ]);
        let hole = LineString::from(vec![
            (-0.2, -0.2),
            (-0.2, 0.2),
            (0.2, 0.2),
            (0.2, -0.2),
            (-0.2, -0.2),
        ]);
        let fp = MultiPolygon(vec![Polygon::new(outer, vec![hole])]);
        let (parts, p) = rectangle_partition(&fp, [20., 20., 8.]).unwrap();
        assert_eq!(p.0[0].interiors().len(), 1);
        assert!((parts.iter().map(|p| p.size[0] * p.size[1]).sum::<f64>() - 0.84).abs() < 1e-8);
        assert!(
            parts
                .iter()
                .all(|r| r.center[0].abs() >= 0.2 || r.center[1].abs() >= 0.2)
        );
    }
    #[test]
    fn small_hole_not_erased_by_snapping() {
        let outer = LineString::from(vec![
            (-0.5, -0.5),
            (0.5, -0.5),
            (0.5, 0.5),
            (-0.5, 0.5),
            (-0.5, -0.5),
        ]);
        let hole = LineString::from(vec![
            (-0.001, -0.001),
            (-0.001, 0.001),
            (0.001, 0.001),
            (0.001, -0.001),
            (-0.001, -0.001),
        ]);
        assert!(
            rectangle_partition(
                &MultiPolygon(vec![Polygon::new(outer, vec![hole])]),
                [100., 100., 10.]
            )
            .is_none()
        );
    }
    #[test]
    fn cylinder_detected() {
        let t = templates(false)
            .into_iter()
            .find(|t| t.name == "cylinder")
            .unwrap();
        assert_eq!(
            classify(&t.vertices, &t.triangles, [10., 10., 6.], false, &|| true)
                .unwrap()
                .kind,
            "cylinder"
        );
    }
    #[test]
    fn triangular_prism_and_gable_are_recognized() {
        for name in ["prism_3", "gable_quarter"] {
            let t = templates(false)
                .into_iter()
                .find(|t| t.name == name)
                .unwrap();
            let fit = classify(&t.vertices, &t.triangles, [10., 10., 8.], false, &|| true).unwrap();
            assert_eq!(fit.kind, name);
            assert!(fit.normalized_error < 1e-6);
            let library = library();
            assert!(
                library
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m["name"] == fit.components[0].template)
            );
        }
    }
    #[test]
    fn courtyard_classification_keeps_void() {
        let outer = LineString::from(vec![
            (-0.5, -0.5),
            (0.5, -0.5),
            (0.5, 0.5),
            (-0.5, 0.5),
            (-0.5, -0.5),
        ]);
        let hole = LineString::from(vec![
            (-0.2, -0.2),
            (-0.2, 0.2),
            (0.2, 0.2),
            (0.2, -0.2),
            (-0.2, -0.2),
        ]);
        let fp = MultiPolygon(vec![Polygon::new(outer, vec![hole])]);
        let tris = extruded(&fp, false);
        let v = tris.iter().flatten().copied().collect::<Vec<_>>();
        let fit = classify(&v, &tris, [20., 20., 8.], false, &|| true).unwrap();
        assert_eq!(fit.holes, 1);
        assert_eq!(fit.kind, "modular_boxes");
        assert_eq!(fit.components.len(), 4);
    }
    #[test]
    fn scaled_quarter_turn_composition_has_no_shear() {
        let world = [
            [2000., 0., 0., 50.],
            [0., 300., 0., 20.],
            [0., 0., 800., 100.],
            [0., 0., 0., 1.],
        ];
        let r = compose(world, affine(FRAC_PI_2, [0.02, 0.01, 0.]));
        for a in 0..3 {
            for b in a + 1..3 {
                let x = [r[0][a], r[1][a], r[2][a]];
                let y = [r[0][b], r[1][b], r[2][b]];
                assert!(g::dot(x, y).abs() < 1e-8);
            }
        }
    }
    #[test]
    fn missing_wall_not_converted_to_solid_box() {
        let (v, mut t) = source(&[[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]);
        t.truncate(2);
        assert!(classify(&v, &t, [100., 100., 20.], false, &|| true).is_none());
    }
}
