use super::{library, *};
use building_dedup::{fbx, geometry, measurement, optimization};
use rayon::prelude::*;

#[path = "matching.rs"]
mod matching;
pub(super) use matching::normalized_mesh;

#[derive(Deserialize)]
struct LocalGroup {
    representative: Pose,
    placements: Vec<Pose>,
}

#[derive(Deserialize)]
struct PrimitiveInstance {
    template: String,
    source: String,
    geometry_id: i64,
    model_id: i64,
    unit_template_to_fbx_world_cm: Matrix,
}

#[derive(Deserialize)]
struct PrimitiveMesh {
    name: String,
    triangles_unit: Vec<Tri>,
}

struct Shape {
    geometry: Cached,
    placements: Vec<Pose>,
}

#[derive(Serialize)]
struct ExportMesh {
    key: String,
    asset_package: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    triangles_cm: Option<Vec<Tri>>,
}

#[derive(Serialize)]
struct ExportManifest {
    version: u32,
    target_map: String,
    meshes: Vec<ExportMesh>,
    batches: Vec<CityBatch>,
    statistics: Value,
}

fn pose_key(p: &Pose) -> Key {
    key(&p.source, p.geometry_id, p.model_id)
}

fn load_shapes(work: &Path, count: usize) -> Result<Vec<Shape>> {
    let mut groups = HashMap::new();
    for row in BufReader::new(File::open(work.join("exact_groups.jsonl"))?).lines() {
        let group: LocalGroup = serde_json::from_str(&row?)?;
        groups.insert(pose_key(&group.representative), group.placements);
    }
    let mut shapes = Vec::with_capacity(groups.len());
    for index in 0..count {
        let cache: Cache = bincode::deserialize_from(BufReader::new(File::open(
            work.join("cache").join(format!("{index:03}.bin")),
        )?))?;
        ensure!(cache.version == 2, "Unsupported geometry cache");
        for geometry in cache.meshes {
            if let Some(placements) = groups.remove(&pose_key(&geometry.placement)) {
                shapes.push(Shape {
                    geometry,
                    placements,
                });
            }
        }
    }
    ensure!(
        groups.is_empty(),
        "Missing {} city representative meshes",
        groups.len()
    );
    Ok(shapes)
}

fn recover(work: &Path, root: &Path) -> Result<(Vec<Fallback>, Vec<Key>, usize)> {
    let unresolved: Vec<Unknown> = read_json(&work.join("unresolved.json"))?;
    let mut files = BTreeMap::<&str, Vec<&Unknown>>::new();
    let mut unplaced = 0;
    for unknown in &unresolved {
        if unknown.model_id.is_some() {
            files.entry(&unknown.source).or_default().push(unknown);
        } else {
            unplaced += 1;
        }
    }
    let mut fallback = Vec::new();
    let mut no_faces = Vec::new();
    for (source, objects) in files {
        let path = root.join(source);
        let scene = fbx::read_scene(&path, &mut |_, _, _| Ok(()))?;
        let unit = scene
            .settings
            .get("UnitScaleFactor")
            .and_then(|v| v.first())
            .copied()
            .unwrap_or(1.);
        let parents: HashMap<_, _> = scene
            .connections
            .iter()
            .copied()
            .filter(|(id, _)| scene.models.contains_key(id))
            .collect();
        for unknown in objects {
            let mid = unknown.model_id.unwrap();
            let gid = unknown.geometry_id;
            let geometry = scene
                .geometries
                .get(&gid)
                .with_context(|| format!("{source} object {gid}: {}", unknown.reason))?;
            let id = key(source, gid, mid);
            if !geometry.polygons.iter().any(|face| face.len() >= 3) {
                no_faces.push(id);
                continue;
            }
            ensure!(
                parents.get(&mid).copied().unwrap_or(0) == 0,
                "{source} object {gid} uses an unsupported parent transform"
            );
            let model = scene.models.get(&mid).context("Missing fallback model")?;
            let matrix = measurement::model_matrix(&model.properties)
                .with_context(|| format!("{source} object {gid}"))?;
            let vertices: Vec<P> = geometry
                .vertices
                .iter()
                .map(|p| {
                    std::array::from_fn(|i| {
                        ((0..3).map(|j| matrix[i][j] * p[j]).sum::<f64>() + matrix[i][3]) * unit
                    })
                })
                .collect();
            let triangles = geometry::triangulate(&vertices, &geometry.polygons)
                .with_context(|| format!("Triangulate {source} object {gid}"))?;
            if triangles.is_empty() {
                no_faces.push(id);
                continue;
            }
            fallback.push(Fallback {
                source: source.into(),
                geometry_id: gid,
                model_id: mid,
                name: unknown.name.clone(),
                triangles_fbx_world_cm: triangles,
            });
        }
    }
    Ok((fallback, no_faces, unplaced))
}

pub fn export_incremental(
    prepared: &Path,
    out: &Path,
    root: &Path,
    world: &Path,
    catalog_path: &Path,
    map_name: Option<&str>,
    cell_m: f64,
) -> Result<()> {
    let project = world
        .parent()
        .context("ImportWorld is outside the project")?;
    let scan = prepared.join("measurements");
    let work = prepared.join("optimization");
    let summary: Value = read_json(&work.join("summary.json"))?;
    ensure!(
        summary["status"] == "prepared",
        "Expected the prepared directory of one city"
    );
    let report: Summary = read_json(&scan.join("summary.json"))?;
    let first = report.files.first().context("City has no FBX files")?;
    let name = city_name(&first.source)?;
    ensure!(
        !name.eq_ignore_ascii_case(SPB)
            && report
                .files
                .iter()
                .all(|entry| city_name(&entry.source).ok() == Some(name)),
        "Select one city other than the already imported Petersburg"
    );
    let (fallback, no_faces, unplaced) = recover(&work, root)?;
    println!(
        "{name}: {} face-free objects excluded, {} surface meshes retained, {unplaced} unplaced geometries",
        no_faces.len(),
        fallback.len()
    );
    let entries: Vec<_> = report.files.iter().collect();
    let mut city = prepare_city(map_name.unwrap_or(name), &entries, root, &scan, &fallback)?;
    ensure!(
        !city.map_name.is_empty() && !city.map_name.eq_ignore_ascii_case(SPB),
        "Invalid target map"
    );
    for id in &no_faces {
        city.selected.remove(id);
    }
    let sources: HashMap<_, _> = city
        .sources
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, source)| (source, i))
        .collect();
    let cell_cm = cell_m * 100.;
    let mut geometry = HashMap::<MeshKey, Vec<Tri>>::new();

    for row in BufReader::new(File::open(work.join("primitive_instances.jsonl"))?).lines() {
        let row: PrimitiveInstance = serde_json::from_str(&row?)?;
        let index = sources[&row.source];
        add_placement(
            &mut city,
            index,
            key(&row.source, row.geometry_id, row.model_id),
            MeshKey::Primitive(row.template),
            row.unit_template_to_fbx_world_cm,
            cell_cm,
        );
    }
    for template in read_json::<Vec<PrimitiveMesh>>(&work.join("primitive_library.json"))? {
        geometry.insert(
            MeshKey::Primitive(template.name),
            centimeters(&template.triangles_unit),
        );
    }
    for surface in &fallback {
        let pivot = surface.triangles_fbx_world_cm[0][0];
        let triangles: Vec<Tri> = surface
            .triangles_fbx_world_cm
            .iter()
            .map(|triangle| triangle.map(|p| geometry::sub(p, pivot)))
            .collect();
        let id = MeshKey::Surface(triangle_hash(&triangles));
        geometry.entry(id.clone()).or_insert(triangles);
        let mut transform = optimization::affine(0., pivot);
        for (i, axis) in transform.iter_mut().enumerate().take(3) {
            axis[i] = 100.;
        }
        add_placement(
            &mut city,
            sources[&surface.source],
            key(&surface.source, surface.geometry_id, surface.model_id),
            id,
            transform,
            cell_cm,
        );
    }
    let mut shapes = load_shapes(&work, entries.len())?;
    for shape in &mut shapes {
        shape
            .placements
            .retain(|pose| city.selected.contains(&pose_key(pose)));
    }
    shapes.retain(|shape| !shape.placements.is_empty());
    println!(
        "{name}: {} exact local shapes; comparing within the city",
        shapes.len()
    );
    let local = matching::local(&shapes);
    let count_local = local
        .iter()
        .enumerate()
        .filter(|(i, m)| *i == m.representative)
        .count();
    println!("{name}: {count_local} local representatives; looking up the Unreal mesh library");
    let catalog = library::read(catalog_path)?;
    let exact: HashMap<_, _> = catalog
        .assets
        .iter()
        .map(|(path, asset)| (asset.fingerprint, path.as_str()))
        .collect();
    let matches = matching::find_library(&shapes, &local, &catalog, &exact);
    for (i, shape) in shapes.iter().enumerate() {
        let direct = &local[i];
        let representative = direct.representative;
        let id = MeshKey::Shape(representative);
        for p in &shape.placements {
            let mut transform = direct.transform;
            if let Some(reused) = &matches[representative] {
                transform = optimization::compose(transform, reused.transform);
            }
            add_placement(
                &mut city,
                sources[&p.source],
                pose_key(p),
                id.clone(),
                optimization::compose(p.canonical_unit_to_fbx_world_cm, transform),
                cell_cm,
            );
        }
    }
    for (i, shape) in shapes.iter().enumerate() {
        if local[i].representative == i && matches[i].is_none() {
            geometry.insert(MeshKey::Shape(i), centimeters(&shape.geometry.triangles));
        }
    }
    ensure!(
        city.placed == city.selected,
        "{name}: {} objects are missing placements",
        city.selected.difference(&city.placed).count()
    );

    let mut batches = BTreeMap::<(i64, i64, String), CityBatch>::new();
    let mut meshes = BTreeMap::<String, ExportMesh>::new();
    let mut resolved = HashMap::<MeshKey, String>::new();
    let mut pending = HashMap::<[u8; 32], String>::new();
    for ((x, y, id), batch) in city.batches {
        let mesh_key = if let Some(mesh_key) = resolved.get(&id) {
            mesh_key.clone()
        } else {
            let library_match = match id {
                MeshKey::Shape(i) => matches[i].as_ref(),
                _ => None,
            };
            let record = if let Some(reused) = library_match {
                existing_mesh(project, &catalog, &reused.package)?
            } else {
                let triangles = geometry.remove(&id).context("Missing mesh geometry")?;
                let fingerprint = library::fingerprint(&triangles);
                if let Some(package) = exact.get(&fingerprint) {
                    existing_mesh(project, &catalog, package)?
                } else if let Some(key) = pending.get(&fingerprint) {
                    let reused = &meshes[key];
                    ExportMesh {
                        key: key.clone(),
                        asset_package: reused.asset_package.clone(),
                        triangles_cm: None,
                    }
                } else {
                    let digest = triangle_hash(&triangles);
                    let key = match &id {
                        MeshKey::Primitive(name) => name.clone(),
                        _ => format!("shape_{digest}"),
                    };
                    let asset_package = format!("{ASSET_ROOT}/Shared/{}/SM_{key}", &digest[..2]);
                    pending.insert(fingerprint, key.clone());
                    ExportMesh {
                        key,
                        asset_package,
                        triangles_cm: Some(triangles),
                    }
                }
            };
            let mesh_key = record.key.clone();
            if let Some(previous) = meshes.get(&mesh_key) {
                ensure!(
                    previous.asset_package == record.asset_package,
                    "Mesh key collision: {mesh_key}"
                );
            } else {
                meshes.insert(mesh_key.clone(), record);
            }
            resolved.insert(id, mesh_key.clone());
            mesh_key
        };
        let combined = batches
            .entry((x, y, mesh_key.clone()))
            .or_insert_with(|| CityBatch {
                mesh: mesh_key,
                cell: batch.cell,
                origin_cm: batch.origin_cm,
                ..CityBatch::default()
            });
        combined.transforms.extend(batch.transforms);
        combined.source_ids.extend(batch.source_ids);
    }
    let instances: usize = batches.values().map(|batch| batch.transforms.len()).sum();
    let new = meshes
        .values()
        .filter(|mesh| mesh.triangles_cm.is_some())
        .count();
    let reused = meshes.len() - new;
    let target_map = format!("/Game/ThirdPerson/Maps/{}", city.map_name);
    let statistics = json!({
        "city":name, "instances":instances, "batch_actors":batches.len(), "mesh_assets":meshes.len(),
        "new_assets":new, "reused_assets":reused, "exact_local_shapes":shapes.len(),
        "local_representatives":count_local, "normalized_error":0.05, "maximum_physical_error_m":3,
        "source_order":city.sources, "registration":city.registration, "physical_duplicates_removed":city.duplicates,
        "placed_source_objects":city.placed.len(), "objects_without_faces":no_faces.len(), "unplaced_geometries":unplaced,
    });
    fs::create_dir_all(out)?;
    let manifest = ExportManifest {
        version: 3,
        target_map,
        meshes: meshes.into_values().collect(),
        batches: batches.into_values().collect(),
        statistics,
    };
    let path = out.join("manifest.json");
    let temp = path.with_extension("json.tmp");
    let mut writer = BufWriter::new(File::create(&temp)?);
    serde_json::to_writer(&mut writer, &manifest)?;
    writer.flush()?;
    drop(writer);
    fs::rename(temp, &path)?;
    println!("{name}: {instances} instances, {reused} existing Unreal meshes, {new} new meshes");
    Ok(())
}

fn centimeters(triangles: &[Tri]) -> Vec<Tri> {
    triangles
        .iter()
        .map(|t| t.map(|p| p.map(|x| x * 100.)))
        .collect()
}

fn existing_mesh(project: &Path, catalog: &library::Catalog, package: &str) -> Result<ExportMesh> {
    ensure!(
        library::asset_file(project, package)?.is_file(),
        "Asset library references a missing Unreal mesh: {package}"
    );
    let asset = &catalog.assets[package];
    Ok(ExportMesh {
        key: asset.key.clone(),
        asset_package: package.into(),
        triangles_cm: None,
    })
}
