//! Native box diagnostics. Distances are measurements, never replacement approvals.
use crate::{
    fbx,
    geometry::{P, add, cross, dot, length, mul, sub},
};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

pub type Matrix = [[f64; 4]; 4];
#[derive(Clone, Serialize, Deserialize)]
pub struct BoxFit {
    pub center_fbx_world_cm: P,
    pub axes_fbx_world_columns: [[f64; 3]; 3],
    pub size_cm: P,
    pub size_m: P,
    pub quadrilateral_envelope: bool,
    pub footprint_hull_corner_count: usize,
    pub footprint_hull_local_cm: Vec<[f64; 2]>,
    pub footprint_hull_area_m2: f64,
    pub footprint_box_fill_ratio: f64,
    pub footprint_angles_deg: Vec<f64>,
    pub max_right_angle_error_deg: f64,
    pub max_deviation_m: f64,
    pub max_deviation_pct_shortest_dimension: f64,
    pub max_face_plane_error_m: f64,
    pub rms_face_plane_error_m: f64,
    pub max_corner_displacement_m: f64,
    pub corner_displacements_m: Vec<f64>,
    pub max_vertex_surface_distance_m: f64,
    pub rms_vertex_surface_distance_m: f64,
    pub approx_face_coverage: [f64; 6],
    pub boundary_edges: usize,
    pub nonmanifold_edges: usize,
    pub connected_components: usize,
    pub degenerate_faces: usize,
    pub replacement_approved: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Measurement {
    pub geometry_id: i64,
    pub model_id: i64,
    pub name: String,
    pub model_name: String,
    pub source_vertex_count: usize,
    pub model_world_matrix_source_units: Matrix,
    #[serde(flatten)]
    pub fit: BoxFit,
}
#[derive(Serialize, Deserialize)]
pub struct Unmeasured {
    pub geometry_id: i64,
    pub model_id: Option<i64>,
    pub name: String,
    pub reason: String,
}
#[derive(Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub measurement_version: u32,
    pub source: String,
    pub source_size_bytes: u64,
    pub source_mtime_ns: u64,
    pub settings: BTreeMap<String, Vec<f64>>,
    pub placement_count: usize,
    pub counts: BTreeMap<String, usize>,
    pub measurements: Vec<Measurement>,
    pub unmeasured: Vec<Unmeasured>,
    pub deviation_summary_all: Value,
    pub deviation_summary_quadrilateral: Value,
}
pub fn identity() -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1. } else { 0. }))
}
fn mm(a: Matrix, b: Matrix) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}
pub fn model_matrix(p: &BTreeMap<String, Vec<f64>>) -> Result<Matrix> {
    for key in [
        "RotationOffset",
        "RotationPivot",
        "ScalingOffset",
        "ScalingPivot",
        "PreRotation",
        "PostRotation",
        "GeometricTranslation",
        "GeometricRotation",
    ] {
        ensure!(
            !p.get(key)
                .is_some_and(|v| v.iter().any(|x| !x.is_finite() || x.abs() > 1e-9)),
            "unsupported_transform:{key}"
        );
    }
    if let Some(v) = p.get("GeometricScaling") {
        ensure!(
            v.iter()
                .all(|x| x.is_finite() && (*x - 1.).abs() <= 1.001e-5),
            "unsupported_transform:GeometricScaling"
        );
    }
    ensure!(
        p.get("RotationOrder")
            .and_then(|v| v.first())
            .copied()
            .unwrap_or(0.)
            == 0.,
        "unsupported_transform:RotationOrder"
    );
    let vector = |key: &str, default: P| -> Result<P> {
        match p.get(key) {
            Some(v) => {
                ensure!(
                    v.len() == 3 && v.iter().all(|x| x.is_finite()),
                    "Invalid {key}"
                );
                Ok([v[0], v[1], v[2]])
            }
            None => Ok(default),
        }
    };
    let t = vector("Lcl Translation", [0.; 3])?;
    let s = vector("Lcl Scaling", [1.; 3])?;
    let r = vector("Lcl Rotation", [0.; 3])?.map(f64::to_radians);
    let (sx, cx) = r[0].sin_cos();
    let (sy, cy) = r[1].sin_cos();
    let (sz, cz) = r[2].sin_cos();
    let x = [
        [1., 0., 0., 0.],
        [0., cx, -sx, 0.],
        [0., sx, cx, 0.],
        [0., 0., 0., 1.],
    ];
    let y = [
        [cy, 0., sy, 0.],
        [0., 1., 0., 0.],
        [-sy, 0., cy, 0.],
        [0., 0., 0., 1.],
    ];
    let z = [
        [cz, -sz, 0., 0.],
        [sz, cz, 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    let mut m = mm(mm(z, y), x);
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] *= s[j];
        }
        m[i][3] = t[i];
    }
    Ok(m)
}
fn cross2(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
pub fn hull2(mut p: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let mut lower = Vec::new();
    let mut upper = Vec::new();
    for (iter, h) in [
        (p.iter().collect::<Vec<_>>(), &mut lower),
        (p.iter().rev().collect::<Vec<_>>(), &mut upper),
    ] {
        for &v in iter {
            while h.len() >= 2 && cross2(h[h.len() - 2], h[h.len() - 1], v) <= 0. {
                h.pop();
            }
            h.push(v);
        }
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}
fn area(p: &[[f64; 2]]) -> f64 {
    if p.len() < 3 {
        return 0.;
    }
    (0..p.len())
        .map(|i| p[i][0] * p[(i + 1) % p.len()][1] - p[i][1] * p[(i + 1) % p.len()][0])
        .sum::<f64>()
        .abs()
        / 2.
}
fn outline(mut h: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    while h.len() > 3 {
        let (i, e) = (0..h.len())
            .map(|i| {
                let a = h[(i + h.len() - 1) % h.len()];
                let c = h[(i + 1) % h.len()];
                let len = (c[0] - a[0]).hypot(c[1] - a[1]).max(1e-12);
                (i, cross2(a, c, h[i]).abs() / len)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        if e > 0.1 {
            break;
        }
        h.remove(i);
    }
    h
}
pub fn measure_box(vertices: &[P], faces: &[Vec<usize>], up: usize, sign: f64) -> Result<BoxFit> {
    ensure!(
        vertices.len() >= 4 && !faces.is_empty(),
        "too_few_vertices_or_no_faces"
    );
    ensure!(
        vertices.iter().flatten().all(|x| x.is_finite()),
        "nonfinite_vertices"
    );
    ensure!(up < 3 && (sign == 1. || sign == -1.), "invalid_up_axis");
    ensure!(
        faces.iter().flatten().all(|&i| i < vertices.len()),
        "invalid_polygon_indices"
    );
    let origin = mul(
        vertices.iter().copied().fold([0.; 3], add),
        1. / vertices.len() as f64,
    );
    let points: Vec<_> = vertices.iter().map(|&p| sub(p, origin)).collect();
    let horizontal: Vec<_> = (0..3).filter(|&i| i != up).collect();
    let hull = hull2(
        points
            .iter()
            .map(|p| [p[horizontal[0]], p[horizontal[1]]])
            .collect(),
    );
    let minz = points
        .iter()
        .map(|p| p[up] * sign)
        .fold(f64::INFINITY, f64::min);
    let maxz = points
        .iter()
        .map(|p| p[up] * sign)
        .fold(f64::NEG_INFINITY, f64::max);
    ensure!(
        hull.len() >= 3 && maxz - minz >= 0.001,
        "flat_or_degenerate"
    );
    let mut angles: Vec<_> = (0..hull.len())
        .map(|i| {
            let a = hull[i];
            let b = hull[(i + 1) % hull.len()];
            ((b[1] - a[1])
                .atan2(b[0] - a[0])
                .rem_euclid(std::f64::consts::FRAC_PI_2)
                * 1e12)
                .round_ties_even()
                / 1e12
        })
        .collect();
    angles.sort_by(f64::total_cmp);
    angles.dedup();
    let mut best = (f64::INFINITY, 0.);
    for angle in angles {
        let (s, c) = angle.sin_cos();
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for p in &hull {
            let q = [p[0] * c + p[1] * s, -p[0] * s + p[1] * c];
            for j in 0..2 {
                lo[j] = lo[j].min(q[j]);
                hi[j] = hi[j].max(q[j]);
            }
        }
        let a = (hi[0] - lo[0]) * (hi[1] - lo[1]);
        if a < best.0 {
            best = (a, angle);
        }
    }
    ensure!(best.0 > 1e-12, "flat_or_degenerate");
    let (s, c) = best.1.sin_cos();
    let local: Vec<P> = points
        .iter()
        .map(|p| {
            let (x, y) = (p[horizontal[0]], p[horizontal[1]]);
            [x * c + y * s, -x * s + y * c, p[up] * sign]
        })
        .collect();
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &local {
        for j in 0..3 {
            lo[j] = lo[j].min(p[j]);
            hi[j] = hi[j].max(p[j]);
        }
    }
    let size = sub(hi, lo);
    let shortest = size.into_iter().fold(f64::INFINITY, f64::min);
    ensure!(shortest >= 0.001, "flat_or_degenerate");
    let corner_errors: Vec<f64> = (0..8)
        .map(|mask| {
            let target = std::array::from_fn(|j| if mask & (1 << j) == 0 { lo[j] } else { hi[j] });
            local
                .iter()
                .map(|&p| length(sub(p, target)))
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    let surface_errors: Vec<_> = local
        .iter()
        .map(|p| {
            (0..3)
                .map(|j| (p[j] - lo[j]).abs().min((p[j] - hi[j]).abs()))
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    let mut welded = HashMap::new();
    let mut remap = Vec::new();
    for p in &points {
        let key = p.map(|x| (x / 0.001).round_ties_even() as i64);
        let n = welded.len();
        let id = *welded.entry(key).or_insert(n);
        remap.push(id);
    }
    let mut edge_counts = HashMap::<(usize, usize), usize>::new();
    let mut adjacency = HashMap::<usize, Vec<usize>>::new();
    let mut degenerate = 0;
    let mut face_errors = Vec::new();
    let mut face_areas = [0.; 6];
    for ids in faces {
        if ids.len() < 3 {
            degenerate += 1;
            continue;
        }
        let distances: [f64; 6] = std::array::from_fn(|plane| {
            let j = plane / 2;
            let bound = if plane % 2 == 0 { lo[j] } else { hi[j] };
            ids.iter()
                .map(|&i| (local[i][j] - bound).abs())
                .fold(0., f64::max)
        });
        let id = (0..6)
            .min_by(|&a, &b| distances[a].total_cmp(&distances[b]))
            .unwrap();
        face_errors.push(distances[id]);
        let axes: Vec<_> = (0..3).filter(|&j| j != id / 2).collect();
        face_areas[id] += area(
            &ids.iter()
                .map(|&i| [local[i][axes[0]], local[i][axes[1]]])
                .collect::<Vec<_>>(),
        );
        if ids.iter().map(|&i| remap[i]).collect::<HashSet<_>>().len() < 3 {
            degenerate += 1;
        }
        for i in 0..ids.len() {
            let (a, b) = (remap[ids[i]], remap[ids[(i + 1) % ids.len()]]);
            *edge_counts.entry((a.min(b), a.max(b))).or_default() += 1;
            adjacency.entry(a).or_default().push(b);
            adjacency.entry(b).or_default().push(a);
        }
    }
    ensure!(!face_errors.is_empty(), "no_valid_faces");
    let mut remaining: HashSet<_> = adjacency.keys().copied().collect();
    let mut components = 0;
    while let Some(&first) = remaining.iter().next() {
        components += 1;
        let mut pending = vec![first];
        while let Some(v) = pending.pop() {
            if remaining.remove(&v) {
                pending.extend(
                    adjacency[&v]
                        .iter()
                        .copied()
                        .filter(|x| remaining.contains(x)),
                );
            }
        }
    }
    let outline = outline(hull.clone());
    let angles_deg: Vec<_> = (0..outline.len())
        .map(|i| {
            let p = outline[i];
            let a = outline[(i + outline.len() - 1) % outline.len()];
            let b = outline[(i + 1) % outline.len()];
            let u = [a[0] - p[0], a[1] - p[1]];
            let v = [b[0] - p[0], b[1] - p[1]];
            ((u[0] * v[0] + u[1] * v[1]) / (u[0].hypot(u[1]) * v[0].hypot(v[1])).max(1e-12))
                .clamp(-1., 1.)
                .acos()
                .to_degrees()
        })
        .collect();
    let mut axes = [[0.; 3]; 3];
    axes[horizontal[0]] = [c, -s, 0.];
    axes[horizontal[1]] = [s, c, 0.];
    axes[up][2] = sign;
    let columns: [P; 3] = std::array::from_fn(|j| std::array::from_fn(|i| axes[i][j]));
    if dot(columns[0], cross(columns[1], columns[2])) < 0. {
        for row in &mut axes {
            row[1] *= -1.;
        }
    }
    let mid = mul(add(lo, hi), 0.5);
    let mut center = origin;
    center[horizontal[0]] += c * mid[0] - s * mid[1];
    center[horizontal[1]] += s * mid[0] + c * mid[1];
    center[up] += mid[2] * sign;
    let max_face = face_errors.iter().copied().fold(0., f64::max);
    let max_corner = corner_errors.iter().copied().fold(0., f64::max);
    let deviation = max_face.max(max_corner);
    let expected = [size[1] * size[2], size[0] * size[2], size[0] * size[1]];
    Ok(BoxFit {
        center_fbx_world_cm: center,
        axes_fbx_world_columns: axes,
        size_cm: size,
        size_m: size.map(|x| x / 100.),
        quadrilateral_envelope: outline.len() == 4,
        footprint_hull_corner_count: outline.len(),
        footprint_hull_local_cm: outline,
        footprint_hull_area_m2: area(&hull) / 10000.,
        footprint_box_fill_ratio: area(&hull) / best.0,
        max_right_angle_error_deg: angles_deg
            .iter()
            .map(|x| (x - 90.).abs())
            .fold(0., f64::max),
        footprint_angles_deg: angles_deg,
        max_deviation_m: deviation / 100.,
        max_deviation_pct_shortest_dimension: deviation / shortest * 100.,
        max_face_plane_error_m: max_face / 100.,
        rms_face_plane_error_m: (face_errors.iter().map(|x| x * x).sum::<f64>()
            / face_errors.len() as f64)
            .sqrt()
            / 100.,
        max_corner_displacement_m: max_corner / 100.,
        corner_displacements_m: corner_errors.into_iter().map(|x| x / 100.).collect(),
        max_vertex_surface_distance_m: surface_errors.iter().copied().fold(0., f64::max) / 100.,
        rms_vertex_surface_distance_m: (surface_errors.iter().map(|x| x * x).sum::<f64>()
            / surface_errors.len() as f64)
            .sqrt()
            / 100.,
        approx_face_coverage: std::array::from_fn(|i| face_areas[i] / expected[i / 2]),
        boundary_edges: edge_counts.values().filter(|&&n| n == 1).count(),
        nonmanifold_edges: edge_counts.values().filter(|&&n| n > 2).count(),
        connected_components: components,
        degenerate_faces: degenerate,
        replacement_approved: false,
    })
}
pub fn deviation_summary(mut values: Vec<f64>) -> Value {
    values.sort_by(f64::total_cmp);
    let mut quantiles = BTreeMap::new();
    for q in [0., 0.25, 0.5, 0.75, 0.9, 0.95, 0.99, 1.] {
        let v = if values.is_empty() {
            None
        } else {
            let p = q * (values.len() - 1) as f64;
            let i = p.floor() as usize;
            Some(values[i] + (values[p.ceil() as usize] - values[i]) * p.fract())
        };
        let key = if q == 0. {
            "0".into()
        } else if q == 1. {
            "1".into()
        } else {
            q.to_string()
        };
        quantiles.insert(key, v);
    }
    json!({"measured_placements":values.len(),"quantiles_m":quantiles,"scenarios":([0.05,0.1,0.2,0.5,1.,2.,3.,5.,10.].map(|t|json!({"max_deviation_m":t,"placements_at_or_below":values.partition_point(|x|*x<=t),"placements_above":values.len()-values.partition_point(|x|*x<=t)})))})
}
pub fn scan_scene(
    path: &Path,
    scene: fbx::Scene,
    active: &(dyn Fn() -> bool + Sync),
    pool: &rayon::ThreadPool,
    emit: &mut dyn FnMut(Value),
) -> Result<Report> {
    use rayon::prelude::*;
    let unit = scene
        .settings
        .get("UnitScaleFactor")
        .and_then(|v| v.first())
        .copied()
        .unwrap_or(1.);
    let up = scene
        .settings
        .get("UpAxis")
        .and_then(|v| v.first())
        .copied()
        .unwrap_or(1.);
    let sign = scene
        .settings
        .get("UpAxisSign")
        .and_then(|v| v.first())
        .copied()
        .unwrap_or(1.);
    ensure!(
        unit.is_finite() && unit > 0. && [0., 1., 2.].contains(&up) && [-1., 1.].contains(&sign),
        "Invalid FBX axis/unit settings"
    );
    let mut placements = Vec::new();
    let mut linked = HashSet::new();
    let mut parents = HashMap::new();
    for &(a, b) in &scene.connections {
        if scene.names.contains_key(&a) && scene.models.contains_key(&b) {
            placements.push((a, Some(b)));
            linked.insert(a);
        }
        if scene.models.contains_key(&a) {
            parents.insert(a, b);
        }
    }
    for &g in scene.names.keys() {
        if !linked.contains(&g) {
            placements.push((g, None));
        }
    }
    placements.sort();
    let total = placements.len();
    let mut measurements = Vec::new();
    let mut unknown = Vec::new();
    for chunk in placements.chunks(128) {
        ensure!(active(), "ANALYSIS_INTERRUPTED");
        let results: Vec<_> = pool.install(|| {
            chunk
                .par_iter()
                .map(|&(gid, mid)| {
                    let result = (|| -> Result<Measurement> {
                        let mid = mid.ok_or_else(|| anyhow::anyhow!("unplaced_geometry"))?;
                        ensure!(
                            *parents.get(&mid).unwrap_or(&0) == 0,
                            "unsupported_parented_transform"
                        );
                        if let Some(error) = scene.geometry_errors.get(&gid) {
                            bail!("{error}");
                        }
                        let model = &scene.models[&mid];
                        let matrix = model_matrix(&model.properties)?;
                        let g = &scene.geometries[&gid];
                        let world: Vec<P> = g
                            .vertices
                            .iter()
                            .map(|p| {
                                std::array::from_fn(|i| {
                                    ((0..3).map(|j| matrix[i][j] * p[j]).sum::<f64>()
                                        + matrix[i][3])
                                        * unit
                                })
                            })
                            .collect();
                        let fit = measure_box(&world, &g.polygons, up as usize, sign)?;
                        Ok(Measurement {
                            geometry_id: gid,
                            model_id: mid,
                            name: scene.names[&gid].clone(),
                            model_name: model.name.clone(),
                            source_vertex_count: g.vertices.len(),
                            model_world_matrix_source_units: matrix,
                            fit,
                        })
                    })();
                    result.map_err(|e| Unmeasured {
                        geometry_id: gid,
                        model_id: mid,
                        name: scene.names[&gid].clone(),
                        reason: format!("{e:#}"),
                    })
                })
                .collect()
        });
        for r in results {
            match r {
                Ok(m) => measurements.push(m),
                Err(e) => unknown.push(e),
            }
        }
        emit(
            json!({"phase":"measure","file":path,"objects_done":measurements.len()+unknown.len(),"objects_total":total,"measured":measurements.len(),"unmeasured":unknown.len()}),
        );
    }
    ensure!(active(), "ANALYSIS_INTERRUPTED");
    let metadata = std::fs::metadata(path)?;
    let mut counts = BTreeMap::new();
    counts.insert("measured".into(), measurements.len());
    counts.insert(
        "quadrilateral_envelopes".into(),
        measurements
            .iter()
            .filter(|m| m.fit.quadrilateral_envelope)
            .count(),
    );
    counts.insert("unmeasured".into(), unknown.len());
    for e in &unknown {
        *counts.entry(format!("reason:{}", e.reason)).or_default() += 1;
    }
    let all = deviation_summary(measurements.iter().map(|m| m.fit.max_deviation_m).collect());
    let quads = deviation_summary(
        measurements
            .iter()
            .filter(|m| m.fit.quadrilateral_envelope)
            .map(|m| m.fit.max_deviation_m)
            .collect(),
    );
    Ok(Report {
        schema_version: 2,
        measurement_version: 1,
        source: path.to_string_lossy().into_owned(),
        source_size_bytes: metadata.len(),
        source_mtime_ns: metadata
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos() as u64,
        settings: scene.settings,
        placement_count: total,
        counts,
        measurements,
        unmeasured: unknown,
        deviation_summary_all: all,
        deviation_summary_quadrilateral: quads,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cube() -> (Vec<P>, Vec<Vec<usize>>) {
        let v = vec![
            [0., 0., 0.],
            [2000., 0., 0.],
            [2000., 1000., 0.],
            [0., 1000., 0.],
            [0., 0., 800.],
            [2000., 0., 800.],
            [2000., 1000., 800.],
            [0., 1000., 800.],
        ];
        let f = vec![
            vec![3, 2, 1, 0],
            vec![4, 5, 6, 7],
            vec![0, 1, 5, 4],
            vec![1, 2, 6, 5],
            vec![2, 3, 7, 6],
            vec![3, 0, 4, 7],
        ];
        (v, f)
    }
    #[test]
    fn exact_rotated_box_and_large_offset() {
        let (v, f) = cube();
        for a in [0_f64, 37., 126.] {
            let (s, c) = a.to_radians().sin_cos();
            let v: Vec<_> = v
                .iter()
                .map(|p| {
                    [
                        p[0] * c - p[1] * s + 8e7,
                        p[0] * s + p[1] * c - 7e7,
                        p[2] + 500.,
                    ]
                })
                .collect();
            let b = measure_box(&v, &f, 2, 1.).unwrap();
            assert!(b.max_deviation_m < 1e-6);
            assert!(b.quadrilateral_envelope);
            assert_eq!(b.boundary_edges, 0);
            assert_eq!(b.connected_components, 1);
            assert!(!b.replacement_approved);
            let cols: [P; 3] =
                std::array::from_fn(|j| std::array::from_fn(|i| b.axes_fbx_world_columns[i][j]));
            assert!((dot(cols[0], cross(cols[1], cols[2])) - 1.).abs() < 1e-9);
        }
    }
    #[test]
    fn skew_is_measured_not_rejected() {
        let (mut v, f) = cube();
        v[6][0] += 450.;
        let b = measure_box(&v, &f, 2, 1.).unwrap();
        assert!(b.max_deviation_m > 0.2);
        assert!(!b.replacement_approved);
    }
    #[test]
    fn topology_and_flat_errors() {
        let (v, mut f) = cube();
        f.pop();
        assert_eq!(measure_box(&v, &f, 2, 1.).unwrap().boundary_edges, 4);
        let v: Vec<_> = v.iter().map(|p| [p[0], p[1], 0.]).collect();
        assert!(measure_box(&v, &f, 2, 1.).is_err());
    }
    #[test]
    fn y_up_and_reversed_up() {
        let (v, f) = cube();
        let v: Vec<_> = v.iter().map(|p| [p[0], p[2], -p[1]]).collect();
        for sign in [-1., 1.] {
            assert!(measure_box(&v, &f, 1, sign).unwrap().max_deviation_m < 1e-8);
        }
    }
    #[test]
    fn matrix_order_and_pivot_rejection() {
        let mut p = BTreeMap::new();
        p.insert("Lcl Translation".into(), vec![1., 2., 3.]);
        p.insert("Lcl Scaling".into(), vec![2.; 3]);
        let m = model_matrix(&p).unwrap();
        assert_eq!(m[0], [2., 0., 0., 1.]);
        p.insert("RotationPivot".into(), vec![1., 0., 0.]);
        assert!(model_matrix(&p).is_err());
    }
    #[test]
    fn diagnostic_thresholds() {
        let s = deviation_summary(vec![0., 0.3, 0.5, 1.5, 4., 50.]);
        assert_eq!(s["scenarios"][3]["placements_at_or_below"], 3);
        assert_eq!(s["quantiles_m"]["0.5"], 1.);
        assert!(deviation_summary(vec![])["quantiles_m"]["0.5"].is_null());
    }
}
