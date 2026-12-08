use super::*;
use building_dedup::search;
use geometry::Metrics;

const TOLERANCE: f64 = 0.05;
const METRES: f64 = 3.;
const NEIGHBOURS: usize = 20;

pub(in crate::shared) struct NormalizedMesh {
    triangles: Vec<Tri>,
    vertices: Vec<P>,
    faces: Vec<Vec<usize>>,
    size: P,
    center: P,
}

impl NormalizedMesh {
    pub(in crate::shared) fn descriptor(&self) -> Option<[f64; D]> {
        geometry::descriptor(&self.vertices, &self.faces, &self.triangles).ok()
    }

    fn input_to_normalized(&self) -> Matrix {
        let mut matrix = measurement::identity();
        for (i, row) in matrix.iter_mut().enumerate().take(3) {
            row[i] = 1. / self.size[i];
            row[3] = -self.center[i] / self.size[i];
        }
        matrix
    }

    fn normalized_to_input(&self) -> Matrix {
        let mut matrix = measurement::identity();
        for (i, row) in matrix.iter_mut().enumerate().take(3) {
            row[i] = self.size[i];
            row[3] = self.center[i];
        }
        matrix
    }

    fn points(&self) -> Vec<P> {
        geometry::sample(&self.vertices, &self.triangles, 64)
    }
}

pub(in crate::shared) fn normalized_mesh(triangles_cm: &[Tri]) -> Option<NormalizedMesh> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in triangles_cm.iter().flatten() {
        for i in 0..3 {
            low[i] = low[i].min(point[i]);
            high[i] = high[i].max(point[i]);
        }
    }
    let size = std::array::from_fn(|i| (high[i] - low[i]) / 100.);
    if !size.iter().all(|x| x.is_finite() && *x > 1e-7) {
        return None;
    }
    let center = std::array::from_fn(|i| (high[i] + low[i]) / 200.);
    let triangles: Vec<_> = triangles_cm
        .iter()
        .map(|t| t.map(|p| std::array::from_fn(|i| (p[i] / 100. - center[i]) / size[i])))
        .collect();
    let mut vertices = Vec::new();
    let mut vertex_ids = HashMap::new();
    let faces = triangles
        .iter()
        .map(|t| {
            t.iter()
                .map(|p| {
                    let key = p.map(|x| if x == 0. { 0 } else { x.to_bits() });
                    *vertex_ids.entry(key).or_insert_with(|| {
                        let id = vertices.len();
                        vertices.push(*p);
                        id
                    })
                })
                .collect()
        })
        .collect();
    Some(NormalizedMesh {
        triangles,
        vertices,
        faces,
        size,
        center,
    })
}

pub(super) struct Direct {
    pub representative: usize,
    pub transform: Matrix,
    pub error: f64,
}

pub(super) struct Reuse {
    pub package: String,
    pub transform: Matrix,
}

fn pose_scale(shape: &Shape, mesh: &NormalizedMesh) -> f64 {
    shape
        .placements
        .iter()
        .flat_map(|p| {
            p.scale_m
                .into_iter()
                .zip(mesh.size)
                .map(|(scale, size)| scale * size)
        })
        .fold(0., f64::max)
}

fn pair_transform(
    target: &NormalizedMesh,
    source: &NormalizedMesh,
    metrics: &Metrics,
    inverse: bool,
) -> Matrix {
    let mut angle = metrics.yaw_b_to_a;
    let mut translation = metrics.translation_b_to_a;
    if inverse {
        angle = -angle;
        translation = geometry::rotate(geometry::mul(translation, -1.), angle);
    }
    optimization::compose(
        target.normalized_to_input(),
        optimization::compose(
            optimization::affine(angle, translation),
            source.input_to_normalized(),
        ),
    )
}

fn topology(a: &[f64; D], b: &[f64; D]) -> bool {
    (a[4] - b[4]).abs() < 1e-8 && (a[5] - b[5]).abs() < 1e-8
}

fn nearest_library(
    tree: &search::Tree,
    query: usize,
    library_size: usize,
    total: usize,
) -> Vec<usize> {
    let wanted = NEIGHBOURS.min(library_size);
    let mut k = wanted;
    loop {
        let hits: Vec<_> = tree
            .nearest(query, k)
            .into_iter()
            .filter(|&id| id < library_size)
            .take(wanted)
            .collect();
        if hits.len() == wanted || k >= total - 1 {
            return hits;
        }
        k = (k * 2).min(total - 1);
    }
}

fn library_neighbours(queries: &[[f64; D]], library: &[[f64; D]]) -> Vec<Vec<usize>> {
    if queries.is_empty() || library.is_empty() {
        return vec![vec![]; queries.len()];
    }
    let all: Vec<_> = library.iter().chain(queries).copied().collect();
    let full = search::Tree::new(search::normalize(&all, true));
    let surface = search::Tree::new(search::normalize(&all, false));
    (library.len()..all.len())
        .into_par_iter()
        .map(|id| {
            let a = nearest_library(&full, id, library.len(), all.len());
            let b = nearest_library(&surface, id, library.len(), all.len());
            let mut seen = HashSet::new();
            (0..NEIGHBOURS)
                .flat_map(|rank| [b.get(rank), a.get(rank)].into_iter().flatten().copied())
                .filter(|&candidate| seen.insert(candidate))
                .take(NEIGHBOURS)
                .collect()
        })
        .collect()
}

struct Candidate {
    id: usize,
    mesh: NormalizedMesh,
    descriptor: [f64; D],
    points: Vec<P>,
    scale_m: f64,
}

fn candidates(shapes: &[Shape], ids: impl IntoIterator<Item = usize>) -> Vec<Candidate> {
    ids.into_iter()
        .filter_map(|id| {
            let mesh = normalized_mesh(&centimeters(&shapes[id].geometry.triangles))?;
            let descriptor = mesh.descriptor()?;
            let points = mesh.points();
            let scale_m = pose_scale(&shapes[id], &mesh);
            Some(Candidate {
                id,
                mesh,
                descriptor,
                points,
                scale_m,
            })
        })
        .collect()
}

pub(super) fn local(shapes: &[Shape]) -> Vec<Direct> {
    let candidates = candidates(shapes, 0..shapes.len());
    let descriptors: Vec<_> = candidates.iter().map(|c| c.descriptor).collect();
    let pairs = search::candidates(&descriptors, NEIGHBOURS);
    let matches: Vec<_> = pairs
        .par_iter()
        .filter_map(|&[a, b]| {
            let (a, b) = (a as usize, b as usize);
            let (left, right) = (&candidates[a], &candidates[b]);
            if !topology(&left.descriptor, &right.descriptor) {
                return None;
            }
            let m = optimization::compare(
                &left.points,
                &left.mesh.triangles,
                &right.points,
                &right.mesh.triangles,
                &|| true,
            )?;
            (m.max_m <= TOLERANCE && m.max_m * left.scale_m.max(right.scale_m) <= METRES)
                .then_some((a, b, m))
        })
        .collect();
    let mut edges = vec![Vec::new(); candidates.len()];
    for (a, b, metrics) in &matches {
        edges[*a].push((*b, metrics, false));
        edges[*b].push((*a, metrics, true));
    }
    let mut order: Vec<_> = (0..candidates.len()).collect();
    order.sort_by_key(|&i| {
        (
            std::cmp::Reverse(edges[i].len()),
            candidates[i].mesh.triangles.len(),
            candidates[i].id,
        )
    });
    let mut used = vec![false; candidates.len()];
    let mut result: Vec<_> = (0..shapes.len())
        .map(|i| Direct {
            representative: i,
            transform: measurement::identity(),
            error: 0.,
        })
        .collect();
    for i in order {
        if used[i] {
            continue;
        }
        used[i] = true;
        for &(member, metrics, inverse) in &edges[i] {
            if used[member] {
                continue;
            }
            let root = &candidates[i];
            let member_mesh = &candidates[member];
            used[member] = true;
            result[member_mesh.id] = Direct {
                representative: root.id,
                transform: pair_transform(&member_mesh.mesh, &root.mesh, metrics, !inverse),
                error: metrics.max_m,
            };
        }
    }
    result
}

pub(super) fn find_library(
    shapes: &[Shape],
    local: &[Direct],
    catalog: &library::Catalog,
    exact: &HashMap<[u8; 32], &str>,
) -> Vec<Option<Reuse>> {
    let mut result: Vec<Option<Reuse>> = (0..shapes.len()).map(|_| None).collect();
    let mut missing = vec![];
    let mut error = vec![0_f64; shapes.len()];
    let mut scale = vec![0_f64; shapes.len()];
    for (i, group) in local.iter().enumerate() {
        error[group.representative] = error[group.representative].max(group.error);
        if let Some(mesh) = normalized_mesh(&centimeters(&shapes[i].geometry.triangles)) {
            scale[group.representative] =
                scale[group.representative].max(pose_scale(&shapes[i], &mesh));
        }
        if group.representative != i {
            continue;
        }
        if let Some(&package) = exact.get(&library::fingerprint(&centimeters(
            &shapes[i].geometry.triangles,
        ))) {
            result[i] = Some(Reuse {
                package: package.into(),
                transform: measurement::identity(),
            });
        } else {
            missing.push(i);
        }
    }
    let queries = candidates(shapes, missing);
    let catalogue: Vec<_> = catalog
        .assets
        .iter()
        .filter_map(|(package, asset)| {
            // Primitive replacements are decided during initial box/primitive detection.
            if !asset.key.starts_with("shape_") && !asset.key.starts_with("shape-") {
                return None;
            }
            Some((package, asset, asset.descriptor?))
        })
        .collect();
    let descriptors: Vec<_> = catalogue
        .iter()
        .map(|&(_, _, descriptor)| descriptor)
        .collect();
    let query_descriptors: Vec<_> = queries.iter().map(|q| q.descriptor).collect();
    let neighbours = library_neighbours(&query_descriptors, &descriptors);
    // Prepare geometry once for each library candidate, even if many queries share it.
    let ids: HashSet<_> = neighbours.iter().flatten().copied().collect();
    let geometry: HashMap<_, _> = ids
        .into_par_iter()
        .filter_map(|id| {
            let mesh = normalized_mesh(&catalogue[id].1.triangles_cm)?;
            let points = mesh.points();
            Some((id, (mesh, points)))
        })
        .collect();
    let matches: Vec<_> = queries
        .par_iter()
        .zip(&neighbours)
        .filter_map(|(q, neighbours)| {
            let limit = TOLERANCE.min(METRES / scale[q.id]) - error[q.id];
            if limit < 0. {
                return None;
            }
            let best = neighbours
                .iter()
                .filter_map(|id| {
                    let (package, _, descriptor) = &catalogue[*id];
                    if !topology(&q.descriptor, descriptor) {
                        return None;
                    }
                    let (mesh, points) = geometry.get(id)?;
                    let m = optimization::compare(
                        &q.points,
                        &q.mesh.triangles,
                        points,
                        &mesh.triangles,
                        &|| true,
                    )?;
                    (m.max_m <= limit).then_some((package, mesh, m))
                })
                .min_by(|a, b| a.2.max_m.total_cmp(&b.2.max_m).then(a.0.cmp(b.0)))?;
            Some((
                q.id,
                Reuse {
                    package: best.0.to_string(),
                    transform: pair_transform(&q.mesh, best.1, &best.2, false),
                },
            ))
        })
        .collect();
    for (id, reuse) in matches {
        result[id] = Some(reuse);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_candidates_exclude_other_city_shapes() {
        let queries = vec![[0.; D]; 64];
        let assets = [[1.; D], [2.; D]];
        assert!(
            library_neighbours(&queries, &assets)
                .iter()
                .all(|hits| hits == &[0, 1])
        );
    }

    #[test]
    fn reuse_transform_preserves_asset_pivot_and_axis_scale() {
        let target =
            normalized_mesh(&[[[0., 0., 0.], [100., 200., 0.], [0., 200., 400.]]]).unwrap();
        let asset =
            normalized_mesh(&[[[20., 50., -1.], [70., 450., -1.], [20., 450., 299.]]]).unwrap();
        let metrics = Metrics {
            max_m: 0.,
            p95_m: 0.,
            rms_m: 0.,
            yaw_b_to_a: 0.,
            translation_b_to_a: [0.; 3],
            samples: 64,
        };
        let transform = pair_transform(&target, &asset, &metrics, false);
        let asset_max = [0.7, 4.5, 2.99, 1.];
        let expected = [1., 2., 4.];
        for i in 0..3 {
            let actual: f64 = transform[i].iter().zip(asset_max).map(|(a, b)| a * b).sum();
            assert!((actual - expected[i]).abs() < 1e-10);
        }
    }
}
