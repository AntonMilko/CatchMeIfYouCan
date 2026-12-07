//! Export city placement manifests from the selected cross-city catalogue.
use super::*;
use sha2::{Digest, Sha256};

#[path = "shared/incremental.rs"]
mod incremental;
#[path = "shared/library.rs"]
mod library;
pub use incremental::export_incremental;
pub use library::{publish_city, seed_library};

const SPB: &str = "Saint-Petersburg";
const ASSET_ROOT: &str = "/Game/ThirdPerson/CityGenerated";

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
enum MeshKey {
    Primitive(String),
    Shape(usize),
    Surface(String),
}

#[derive(Deserialize)]
struct SavedMeshLibrary {
    meshes: Vec<SavedMesh>,
}

#[derive(Deserialize)]
struct SavedMesh {
    key: String,
    triangles_cm: Vec<Tri>,
}

#[derive(Deserialize)]
struct Fallback {
    source: String,
    geometry_id: i64,
    model_id: i64,
    name: String,
    triangles_fbx_world_cm: Vec<Tri>,
}

#[derive(Serialize)]
struct SharedMesh {
    key: String,
    asset_package: String,
    triangles_cm: Vec<Tri>,
}

#[derive(Default, Serialize)]
struct CityBatch {
    mesh: String,
    cell: String,
    origin_cm: P,
    transforms: Vec<Matrix>,
    source_ids: Vec<String>,
}

struct City {
    map_name: String,
    sources: Vec<String>,
    selected: HashSet<Key>,
    placed: HashSet<Key>,
    offsets: Vec<P>,
    registration: Value,
    duplicates: usize,
    batches: BTreeMap<(i64, i64, MeshKey), CityBatch>,
}

fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("Read {}", path.display()))?)
}

fn city_name(source: &str) -> Result<&str> {
    source.split(['\\', '/']).next().context("Missing FBX city")
}

fn surface_bounds(mesh: &Fallback) -> (P, P) {
    let lo: P = std::array::from_fn(|i| {
        mesh.triangles_fbx_world_cm
            .iter()
            .flatten()
            .map(|p| p[i])
            .fold(f64::INFINITY, f64::min)
    });
    let hi: P = std::array::from_fn(|i| {
        mesh.triangles_fbx_world_cm
            .iter()
            .flatten()
            .map(|p| p[i])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    (
        std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5),
        [
            (hi[0] - lo[0]) / 100.,
            (hi[2] - lo[2]) / 100.,
            (hi[1] - lo[1]) / 100.,
        ],
    )
}

fn prepare_city(
    name: &str,
    entries: &[&Entry],
    root: &Path,
    scan: &Path,
    fallback: &[Fallback],
) -> Result<City> {
    let map_name = if name == "Nizhniy Novgorod" {
        "NizhniyNovgorod"
    } else {
        name
    };
    ensure!(
        map_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "Unsupported map name {map_name}"
    );
    let mut origins = Vec::new();
    let mut objects = Vec::new();
    let sources: Vec<_> = entries.iter().map(|entry| entry.source.clone()).collect();
    let anchor = sources
        .iter()
        .position(|source| source.split(['\\', '/']).nth(1) == Some("1"))
        .unwrap_or(0);

    for (index, entry) in entries.iter().enumerate() {
        let report: Report = read_json(&scan.join(&entry.result))?;
        let source_path = root.join(&entry.source);
        let folder = source_path.parent().context("Missing source folder")?;
        origins.push(raster_origin(&report, folder).with_context(|| entry.source.clone())?);
        for measured in report.measurements {
            if measured
                .name
                .to_ascii_uppercase()
                .starts_with("EXPORT_OSM_MAPNIK")
            {
                continue;
            }
            objects.push(Object {
                source: index,
                gid: measured.geometry_id,
                mid: measured.model_id,
                name: measured.name,
                center: measured.center_fbx_world_cm,
                size: measured.size_m,
            });
        }
    }
    let raster_offsets: Vec<_> = origins
        .iter()
        .map(|origin| {
            [
                (origin[0] - origins[anchor][0]) * 100.,
                0.,
                -(origin[2] - origins[anchor][2]) * 100.,
            ]
        })
        .collect();
    let (offsets, registration) = align(&objects, sources.len(), anchor, Some(&raster_offsets))
        .with_context(|| format!("Register {name}"))?;
    for mesh in fallback {
        if let Some(source) = sources.iter().position(|source| source == &mesh.source) {
            let (center, size) = surface_bounds(mesh);
            objects.push(Object {
                source,
                gid: mesh.geometry_id,
                mid: mesh.model_id,
                name: mesh.name.clone(),
                center,
                size,
            });
        }
    }
    objects.sort_by_key(|object| (object.source != anchor, object.source));
    let mut selected = HashSet::new();
    let mut prior: HashMap<&str, Vec<&Object>> = HashMap::new();
    let mut duplicates = 0;
    for object in &objects {
        let position = center(object, &offsets);
        if let Some(id) = identity(&object.name) {
            let previous = prior.entry(id).or_default();
            if previous.iter().any(|p| {
                let q = center(p, &offsets);
                (position[0] - q[0]).hypot(position[1] - q[1]) <= 200. && compatible(object, p)
            }) {
                duplicates += 1;
                continue;
            }
            previous.push(object);
        }
        ensure!(
            selected.insert(key(&sources[object.source], object.gid, object.mid)),
            "Duplicate source identity"
        );
    }
    println!(
        "{name}: {} tiles, {} retained objects, {duplicates} overlap duplicates",
        sources.len(),
        selected.len()
    );
    Ok(City {
        map_name: map_name.into(),
        sources,
        selected,
        placed: HashSet::new(),
        offsets,
        registration,
        duplicates,
        batches: BTreeMap::new(),
    })
}

fn add_placement(
    city: &mut City,
    source_index: usize,
    id: Key,
    mesh: MeshKey,
    matrix: Matrix,
    cell_cm: f64,
) {
    if !city.selected.contains(&id) {
        return;
    }
    let world = to_ue(matrix, city.offsets[source_index]);
    let x = (world[0][3] / cell_cm).floor() as i64;
    let y = (world[1][3] / cell_cm).floor() as i64;
    let batch = city
        .batches
        .entry((x, y, mesh))
        .or_insert_with(|| CityBatch {
            cell: format!("{x}_{y}"),
            origin_cm: [x as f64 * cell_cm, y as f64 * cell_cm, 0.],
            ..CityBatch::default()
        });
    batch.transforms.push(world);
    batch.source_ids.push(format!("{}|{}|{}", id.0, id.1, id.2));
    city.placed.insert(id);
}

fn triangle_hash(triangles: &[Tri]) -> String {
    let mut hash = Sha256::new();
    for coordinate in triangles.iter().flatten().flatten() {
        let value = if *coordinate == 0. { 0. } else { *coordinate };
        hash.update(value.to_le_bytes());
    }
    format!("{:x}", hash.finalize())
}

fn load_petersburg_assets(project: &Path, world: &Path) -> Result<HashMap<String, String>> {
    let saved: SavedMeshLibrary =
        read_json(&world.join("Results/CityImport/SPB_Full_import/manifest.json"))?;
    let assets = project.join("Content/ThirdPerson/CityGenerated/SPB_Test");
    Ok(saved
        .meshes
        .into_iter()
        .filter_map(|mesh| {
            let key = format!("SM_{}", mesh.key.replace('-', "_"));
            assets.join(format!("{key}.uasset")).is_file().then(|| {
                (
                    triangle_hash(&mesh.triangles_cm),
                    format!("{ASSET_ROOT}/SPB_Test/{key}"),
                )
            })
        })
        .collect())
}

pub fn export(run: &Path, out: &Path, root: &Path, world: &Path, cell_m: f64) -> Result<()> {
    let project = world
        .parent()
        .context("ImportWorld is outside the project")?;
    let work = run.join("optimization");
    let selection: Value = read_json(&work.join("selected_proposal.json"))?;
    ensure!(
        selection["normalized_error"] == 0.05
            && selection["maximum_physical_error_m"] == 3
            && selection["objects_without_faces_action"] == "exclude_from_export",
        "Expected the selected 5% scenario"
    );
    let optimizer: Value = read_json(&work.join("summary.json"))?;
    ensure!(
        optimizer["status"] == "complete_bounded_candidate_search",
        "Global comparison is incomplete"
    );
    let scan = run.join("measurements");
    let report: Summary = read_json(&scan.join("summary.json"))?;
    let mut cities_inputs: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    for entry in &report.files {
        let name = city_name(&entry.source)?;
        if name != SPB {
            cities_inputs.entry(name).or_default().push(entry);
        }
    }
    let fallback: Vec<Fallback> =
        BufReader::new(File::open(work.join("unresolved_surface_fallback.jsonl"))?)
            .lines()
            .map(|line| Ok(serde_json::from_str(&line?)?))
            .collect::<Result<_>>()?;
    ensure!(selection["source_surface_fallback_placements"] == fallback.len());
    let mut cities: BTreeMap<&str, City> = BTreeMap::new();
    for (name, entries) in cities_inputs {
        cities.insert(name, prepare_city(name, &entries, root, &scan, &fallback)?);
    }
    let indices: HashMap<String, usize> = cities
        .values()
        .flat_map(|city| {
            city.sources
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, s)| (s, i))
        })
        .collect();
    for (file, primitive) in [
        ("primitive_instances.jsonl", true),
        ("proposal_placements_5pct.jsonl", false),
    ] {
        for row in lines(&work.join(file))? {
            let row = row?;
            let source = row["source"].as_str().context("Missing placement source")?;
            let Some(&index) = indices.get(source) else {
                continue;
            };
            let city = cities.get_mut(city_name(source)?).context("Missing city")?;
            let id = key(
                source,
                row["geometry_id"].as_i64().context("Missing geometry ID")?,
                row["model_id"].as_i64().context("Missing model ID")?,
            );
            let (mesh, matrix) = if primitive {
                (
                    MeshKey::Primitive(
                        row["template"].as_str().context("Missing template")?.into(),
                    ),
                    &row["unit_template_to_fbx_world_cm"],
                )
            } else {
                (
                    MeshKey::Shape(
                        row["representative_shape_id"]
                            .as_u64()
                            .context("Missing representative")? as usize,
                    ),
                    &row["representative_unit_mesh_to_fbx_world_cm"],
                )
            };
            add_placement(
                city,
                index,
                id,
                mesh,
                serde_json::from_value(matrix.clone())?,
                cell_m * 100.,
            );
        }
    }

    let mut meshes = HashMap::<MeshKey, Vec<Tri>>::new();
    for surface in &fallback {
        let Some(&index) = indices.get(&surface.source) else {
            continue;
        };
        let pivot = surface
            .triangles_fbx_world_cm
            .first()
            .context("Empty recovered mesh")?[0];
        let triangles = surface
            .triangles_fbx_world_cm
            .iter()
            .map(|triangle| triangle.map(|p| std::array::from_fn(|i| p[i] - pivot[i])))
            .collect::<Vec<_>>();
        let id = MeshKey::Surface(triangle_hash(&triangles));
        meshes.entry(id.clone()).or_insert(triangles);
        let matrix = [
            [100., 0., 0., pivot[0]],
            [0., 100., 0., pivot[1]],
            [0., 0., 100., pivot[2]],
            [0., 0., 0., 1.],
        ];
        add_placement(
            cities
                .get_mut(city_name(&surface.source)?)
                .context("Missing fallback city")?,
            index,
            key(&surface.source, surface.geometry_id, surface.model_id),
            id,
            matrix,
            cell_m * 100.,
        );
    }
    let mut needed = HashSet::new();
    for (name, city) in &cities {
        ensure!(
            city.placed == city.selected,
            "{name}: missing placements for {} objects",
            city.selected.difference(&city.placed).count()
        );
        needed.extend(city.batches.keys().map(|(_, _, mesh)| mesh.clone()));
    }

    let library: Vec<Value> = read_json(&work.join("primitive_library.json"))?;
    for item in library {
        let name = item["name"].as_str().context("Missing template name")?;
        let id = MeshKey::Primitive(name.into());
        if needed.contains(&id) {
            let shape: Vec<Tri> = serde_json::from_value(item["triangles_unit"].clone())?;
            meshes.insert(
                id,
                shape
                    .into_iter()
                    .map(|t| t.map(|p| p.map(|v| v * 100.)))
                    .collect(),
            );
        }
    }
    let mut representatives = HashMap::new();
    for row in lines(&work.join("exact_groups.jsonl"))? {
        let g: Group = serde_json::from_value(row?)?;
        let mesh = MeshKey::Shape(g.shape_id);
        if needed.contains(&mesh) {
            let p = g.representative;
            representatives.insert(key(&p.source, p.geometry_id, p.model_id), mesh);
        }
    }
    for index in 0..report.files.len() {
        if representatives.is_empty() {
            break;
        }
        let cache: Cache = bincode::deserialize_from(BufReader::new(File::open(
            work.join("cache").join(format!("{index:03}.bin")),
        )?))?;
        ensure!(cache.version == 2, "Unsupported geometry cache");
        for item in cache.meshes {
            let p = item.placement;
            if let Some(mesh) = representatives.remove(&key(&p.source, p.geometry_id, p.model_id)) {
                meshes.insert(
                    mesh,
                    item.triangles
                        .into_iter()
                        .map(|t| t.map(|p| p.map(|v| v * 100.)))
                        .collect(),
                );
            }
        }
    }
    ensure!(
        representatives.is_empty(),
        "Missing {} representative meshes",
        representatives.len()
    );
    let existing = load_petersburg_assets(project, world)?;
    let mut packages = HashMap::new();
    for id in needed {
        let triangles = meshes
            .remove(&id)
            .context("Missing selected mesh geometry")?;
        let digest = triangle_hash(&triangles);
        let key = match &id {
            MeshKey::Primitive(name) => name.clone(),
            _ => format!("shape_{digest}"),
        };
        let asset_package = existing
            .get(&digest)
            .cloned()
            .unwrap_or_else(|| format!("{ASSET_ROOT}/Shared/{}/SM_{key}", &digest[..2]));
        packages.insert(
            id,
            SharedMesh {
                key,
                asset_package,
                triangles_cm: triangles,
            },
        );
    }

    let mut summary = Vec::new();
    for (name, city) in cities {
        let dir = out.join(&city.map_name);
        fs::create_dir_all(&dir)?;
        let mut used = BTreeMap::new();
        let mut batches = Vec::new();
        for ((_, _, id), mut batch) in city.batches {
            let mesh = &packages[&id];
            batch.mesh.clone_from(&mesh.key);
            used.insert(mesh.key.clone(), mesh);
            batches.push(batch);
        }
        let meshes = used.into_values().collect::<Vec<_>>();
        let instances: usize = batches.iter().map(|batch| batch.transforms.len()).sum();
        let reused_petersburg = meshes
            .iter()
            .filter(|m| m.asset_package.contains("/SPB_Test/"))
            .count();
        let stats = json!({
            "city": name, "tiles": city.sources.len(), "source_order": city.sources,
            "instances": instances, "batch_actors": batches.len(), "mesh_assets": meshes.len(),
            "reused_petersburg_assets": reused_petersburg, "physical_duplicates_removed": city.duplicates,
            "placed_source_objects": city.placed.len(), "registration": city.registration
        });
        #[derive(Serialize)]
        struct CityManifest<'a> {
            version: u32,
            target_map: String,
            meshes: Vec<&'a SharedMesh>,
            batches: Vec<CityBatch>,
            statistics: &'a Value,
        }
        let map = format!("/Game/ThirdPerson/Maps/{}", city.map_name);
        let manifest = dir.join("manifest.json");
        let temp = manifest.with_extension("json.tmp");
        let mut writer = BufWriter::new(File::create(&temp)?);
        serde_json::to_writer(
            &mut writer,
            &CityManifest {
                version: 2,
                target_map: map.clone(),
                meshes,
                batches,
                statistics: &stats,
            },
        )?;
        writer.flush()?;
        drop(writer);
        fs::rename(&temp, &manifest)?;
        summary.push(json!({"map":map,"manifest":manifest,"statistics":stats}));
        println!("{name}: {instances} instances, {reused_petersburg} meshes from Petersburg");
    }
    let summary_file = out.join("cities.json");
    building_dedup::analysis::atomic_json(
        &summary_file,
        &json!({"cities":summary,"unique_asset_packages":packages.values().map(|p|&p.asset_package).collect::<HashSet<_>>().len()}),
    )?;
    Ok(())
}
