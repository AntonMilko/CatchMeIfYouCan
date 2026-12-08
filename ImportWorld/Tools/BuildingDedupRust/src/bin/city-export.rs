//! Prepare a georegistered, spatially batched Unreal manifest from Rust V2.
use anyhow::{Context, Result, bail, ensure};
use building_dedup::geometry::{D, P, Tri};
use building_dedup::optimization::PrimitiveFit;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};
#[path = "city-export/shared.rs"]
mod shared;
type Matrix = [[f64; 4]; 4];
#[derive(Deserialize)]
struct Entry {
    source: String,
    result: String,
}
#[derive(Deserialize)]
struct Summary {
    files: Vec<Entry>,
}
#[derive(Deserialize)]
struct Raw {
    geometry_id: i64,
    model_id: i64,
    name: String,
    center_fbx_world_cm: P,
    size_m: P,
}
#[derive(Deserialize)]
struct Report {
    measurements: Vec<Raw>,
}
#[derive(Clone, Deserialize, Serialize)]
struct Pose {
    source: String,
    geometry_id: i64,
    model_id: i64,
    name: String,
    canonical_unit_to_fbx_world_cm: Matrix,
    surface_warning: bool,
    scale_m: P,
    primitive_fit: Option<PrimitiveFit>,
}
#[derive(Deserialize)]
struct Cached {
    placement: Pose,
    key: String,
    vertices: Vec<P>,
    triangles: Vec<Tri>,
    features: [f64; D],
    points: Vec<P>,
}
#[derive(Deserialize)]
#[allow(dead_code)]
struct Unknown {
    source: String,
    geometry_id: i64,
    model_id: Option<i64>,
    name: String,
    reason: String,
}
#[derive(Deserialize)]
struct Cache {
    version: u32,
    report_hash: String,
    meshes: Vec<Cached>,
    primitives: Vec<Pose>,
    maps: usize,
    unresolved: Vec<Unknown>,
}
#[derive(Deserialize)]
struct Group {
    shape_id: usize,
    representative: Pose,
}
#[derive(Clone)]
struct Object {
    source: usize,
    gid: i64,
    mid: i64,
    name: String,
    center: P,
    size: P,
}
#[derive(Serialize)]
struct Mesh {
    key: String,
    triangles_cm: Vec<Tri>,
}
#[derive(Serialize)]
struct Batch {
    mesh: String,
    cell: String,
    origin_cm: P,
    transforms: Vec<Matrix>,
}
#[derive(Serialize)]
struct Manifest {
    version: u32,
    meshes: Vec<Mesh>,
    batches: Vec<Batch>,
    statistics: Value,
}
type Key = (String, i64, i64);
fn key(s: &str, gid: i64, mid: i64) -> Key {
    (s.into(), gid, mid)
}
fn identity(name: &str) -> Option<&str> {
    let base = name.split('.').next()?;
    if !base.is_empty() && base.bytes().all(|v| v.is_ascii_digit()) {
        Some(base)
    } else {
        None
    }
}
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}
fn compatible(a: &Object, b: &Object) -> bool {
    let mut x = [a.size[0], a.size[1]];
    let mut y = [b.size[0], b.size[1]];
    x.sort_by(f64::total_cmp);
    y.sort_by(f64::total_cmp);
    (0..2).all(|i| (x[i] - y[i]).abs() < (0.5_f64).max(x[i] * 0.01))
}
fn align(
    objects: &[Object],
    count: usize,
    anchor: usize,
    fallback: Option<&[P]>,
) -> Result<(Vec<P>, Value)> {
    let mut names: HashMap<&str, Vec<&Object>> = HashMap::new();
    for o in objects {
        if let Some(id) = identity(&o.name) {
            names.entry(id).or_default().push(o);
        }
    }
    let mut pairs: HashMap<(usize, usize), Vec<[f64; 2]>> = HashMap::new();
    for list in names.values() {
        for i in 0..list.len() {
            for j in i + 1..list.len() {
                let (mut a, mut b) = (list[i], list[j]);
                if a.source == b.source || !compatible(a, b) {
                    continue;
                }
                if a.source > b.source {
                    std::mem::swap(&mut a, &mut b)
                }
                pairs
                    .entry((a.source, b.source))
                    .or_default()
                    .push([a.center[0] - b.center[0], a.center[2] - b.center[2]]);
            }
        }
    }
    let mut edges = Vec::new();
    for ((a, b), v) in pairs {
        if v.len() < 5 {
            continue;
        }
        let mut x: Vec<_> = v.iter().map(|v| v[0]).collect();
        let mut y: Vec<_> = v.iter().map(|v| v[1]).collect();
        let d = [median(&mut x), median(&mut y)];
        let inliers = v
            .iter()
            .filter(|v| (v[0] - d[0]).hypot(v[1] - d[1]) <= 30.)
            .count();
        if inliers >= 5 && inliers * 10 >= v.len() * 7 {
            edges.push((a, b, d, inliers));
        }
    }
    edges.sort_by_key(|a| std::cmp::Reverse(a.3));
    let mut offset = vec![None; count];
    offset[anchor] = Some([0.; 3]);
    loop {
        let mut changed = false;
        for &(a, b, d, _) in &edges {
            match (offset[a], offset[b]) {
                (Some(x), None) => {
                    offset[b] = Some([x[0] + d[0], 0., x[2] + d[1]]);
                    changed = true
                }
                (None, Some(x)) => {
                    offset[a] = Some([x[0] - d[0], 0., x[2] - d[1]]);
                    changed = true
                }
                _ => {}
            }
        }
        if !changed {
            break;
        }
    }
    let mut fallback_count = 0;
    if let Some(origins) = fallback {
        for i in 0..count {
            if offset[i].is_none() {
                offset[i] = Some(origins[i]);
                fallback_count += 1;
            }
        }
    }
    ensure!(
        offset.iter().all(Option::is_some),
        "Tile registration graph is disconnected; refusing to overlap unregistered tiles"
    );
    let offset: Vec<P> = offset.into_iter().map(Option::unwrap).collect();
    let mut maximum = 0_f64;
    for &(a, b, d, _) in &edges {
        maximum = maximum
            .max((offset[b][0] - offset[a][0] - d[0]).hypot(offset[b][2] - offset[a][2] - d[1]));
    }
    ensure!(
        maximum <= 50.,
        "Tile registration cycle residual too large: {maximum}cm"
    );
    Ok((
        offset.clone(),
        json!({"anchor_source_index":anchor,"supported_edges":edges.len(),"raster_georeference_fallback_tiles":fallback_count,"max_cycle_residual_cm":maximum,"offsets_fbx_cm":offset,"vertical_offsets_applied":false}),
    ))
}
fn raster_origin(report: &Report, folder: &Path) -> Result<P> {
    let wld: Vec<f64> = fs::read_to_string(folder.join("OSM_MAPNIK_WM.wld"))?
        .split_whitespace()
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()?;
    ensure!(wld.len() == 6, "Invalid world file");
    let ground = report
        .measurements
        .iter()
        .find(|m| m.name.to_uppercase().starts_with("EXPORT_OSM_MAPNIK"))
        .context("Raster mesh missing")?;
    let mut f = BufReader::new(File::open(folder.join("OSM_MAPNIK_WM.tif"))?);
    let mut header = [0; 8];
    f.read_exact(&mut header)?;
    let le = &header[..2] == b"II";
    ensure!(le || &header[..2] == b"MM", "Invalid TIFF endian header");
    let u16v = |v: [u8; 2]| {
        if le {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        }
    };
    let u32v = |v: [u8; 4]| {
        if le {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        }
    };
    ensure!(
        u16v(header[2..4].try_into()?) == 42,
        "Only classic TIFF supported for georeference"
    );
    f.seek(SeekFrom::Start(u32v(header[4..8].try_into()?) as u64))?;
    let mut n = [0; 2];
    f.read_exact(&mut n)?;
    let (mut width, mut height) = (None, None);
    for _ in 0..u16v(n) {
        let mut entry = [0; 12];
        f.read_exact(&mut entry)?;
        let tag = u16v(entry[..2].try_into()?);
        if tag == 256 || tag == 257 {
            ensure!(
                u32v(entry[4..8].try_into()?) == 1,
                "Unexpected TIFF dimensions"
            );
            let value = match u16v(entry[2..4].try_into()?) {
                3 => u16v(entry[8..10].try_into()?) as u32,
                4 => u32v(entry[8..12].try_into()?),
                _ => bail!("Unexpected TIFF dimension encoding"),
            };
            if tag == 256 {
                width = Some(value)
            } else {
                height = Some(value)
            }
        }
    }
    let w = width.context("TIFF width missing")? as f64;
    let h = height.context("TIFF height missing")? as f64;
    let cx = wld[4] + wld[0] * (w - 1.) / 2. + wld[2] * (h - 1.) / 2.;
    let cy = wld[5] + wld[1] * (w - 1.) / 2. + wld[3] * (h - 1.) / 2.;
    Ok([
        cx - ground.center_fbx_world_cm[0] / 100.,
        0.,
        cy + ground.center_fbx_world_cm[2] / 100.,
    ])
}
fn center(o: &Object, offset: &[P]) -> P {
    [
        o.center[0] + offset[o.source][0],
        -o.center[2] - offset[o.source][2],
        o.center[1],
    ]
}
fn to_ue(mut m: Matrix, offset: P) -> Matrix {
    m[0][3] += offset[0];
    m[2][3] += offset[2];
    let mut out = m;
    out[0] = m[0];
    out[1] = m[2].map(|v| -v);
    out[2] = m[1];
    for row in out.iter_mut().take(3) {
        for v in row.iter_mut().take(3) {
            *v /= 100.;
        }
    }
    out
}
fn lines(path: &Path) -> Result<impl Iterator<Item = Result<Value>>> {
    Ok(BufReader::new(File::open(path)?)
        .lines()
        .filter_map(|l| match l {
            Ok(v) if v.trim().is_empty() => None,
            Ok(v) => Some(serde_json::from_str(&v).map_err(Into::into)),
            Err(e) => Some(Err(e.into())),
        }))
}
fn run() -> Result<()> {
    let project = building_dedup::paths::world_root();
    let mut run = project.join("Results/BuildingDedupRust/saint_petersburg_3m_v2");
    let mut out = project.join("Results/CityImport/SPB_Test");
    let mut root = project.join("ArtSource");
    let mut scan = project.join("Results/BoxScanner/20261203_200347_688090");
    let mut area_center: Option<[f64; 2]> = None;
    let mut full = false;
    let mut area = 1000_f64;
    let mut cell = 256_f64;
    let mut args = std::env::args().skip(1);
    let mut global_run = None;
    let mut seed = None;
    let mut prepared = None;
    let mut publish = None;
    let mut library = project.join("AssetLibrary/city-meshes.bin.gz");
    let mut map_name = None;
    while let Some(a) = args.next() {
        if a == "--help" {
            println!(
                "city-export [--root DIR] [--run DIR] [--scan DIR] [--out DIR] [--area-m 1000] [--center-m X,Y] [--cell-m 256] [--full]\ncity-export --global-run DIR --out DIR [--root DIR] [--cell-m 256]\ncity-export --seed-library IMPORTED_MANIFEST_ROOT [--library FILE]\ncity-export --prepared-city PREPARED_DIR --out DIR [--map-name NAME] [--library FILE] [--root DIR] [--cell-m 256]\ncity-export --publish-city EXPORT_DIR [--library FILE]\nSource root defaults to ImportWorld/ArtSource. Exports JSON manifests; never launches Unreal."
            );
            return Ok(());
        }
        if a == "--full" {
            full = true;
            continue;
        }
        let v = args.next().context("Missing argument")?;
        match a.as_str() {
            "--global-run" => global_run = Some(std::path::PathBuf::from(v)),
            "--seed-library" => seed = Some(std::path::PathBuf::from(v)),
            "--prepared-city" => prepared = Some(std::path::PathBuf::from(v)),
            "--publish-city" => publish = Some(std::path::PathBuf::from(v)),
            "--library" => library = v.into(),
            "--map-name" => map_name = Some(v),
            "--root" => root = v.into(),
            "--run" => run = v.into(),
            "--out" => out = v.into(),
            "--scan" => scan = v.into(),
            "--center-m" => {
                let p: Vec<f64> = v
                    .split(',')
                    .map(str::parse)
                    .collect::<std::result::Result<_, _>>()?;
                ensure!(
                    p.len() == 2 && p.iter().all(|v| v.is_finite()),
                    "Center must be X,Y in metres"
                );
                area_center = Some([p[0], p[1]]);
            }
            "--area-m" => area = v.parse()?,
            "--cell-m" => cell = v.parse()?,
            _ => bail!("Unknown argument {a}"),
        }
    }
    ensure!(
        area.is_finite() && cell.is_finite() && area >= 256. && cell >= 128.,
        "Invalid spatial sizes"
    );
    ensure!([&global_run, &seed, &prepared, &publish].into_iter().filter(|v| v.is_some()).count() <= 1,
        "Choose just one export or library operation");
    if let Some(seed) = seed {
        return shared::seed_library(&library, &seed, &project);
    }
    if let Some(prepared) = prepared {
        ensure!(out != project.join("Results/CityImport/SPB_Test"), "Use an explicit --out for incremental city manifests");
        return shared::export_incremental(&prepared, &out, &root, &project, &library, map_name.as_deref(), cell);
    }
    if let Some(publish) = publish {
        return shared::publish_city(&library, &publish, &project);
    }
    if let Some(global_run) = global_run {
        ensure!(out != project.join("Results/CityImport/SPB_Test"), "Use an explicit --out for shared city manifests");
        return shared::export(&global_run, &out, &root, &project, cell);
    }
    fs::create_dir_all(&out)?;
    let results: Value =
        serde_json::from_reader(BufReader::new(File::open(run.join("summary.json"))?))?;
    ensure!(
        results["status"] == "complete_bounded_candidate_search",
        "Optimizer run is not complete"
    );
    let summary: Summary =
        serde_json::from_reader(BufReader::new(File::open(scan.join("summary.json"))?))?;
    let sources: Vec<_> = summary.files.iter().map(|e| e.source.clone()).collect();
    let anchor = sources
        .iter()
        .position(|s| s.split(['\\', '/']).nth(1) == Some("10"))
        .context("Anchor tile 10 missing")?;
    let mut objects = Vec::new();
    let mut origins = Vec::new();
    for (i, e) in summary.files.iter().enumerate() {
        println!("[scan {}/{}] {}", i + 1, summary.files.len(), e.source);
        let r: Report = serde_json::from_reader(BufReader::new(File::open(scan.join(&e.result))?))?;
        let source = root.join(&e.source);
        let folder = source.parent().context("FBX folder missing")?;
        origins.push(raster_origin(&r, folder)?);
        for m in r.measurements {
            if !m.name.to_uppercase().starts_with("EXPORT_OSM_MAPNIK") {
                // A Blender startup cube in tile 4 sits at the geographic origin,
                // thousands of kilometres from its source tile. Keep source intact.
                if m.name == "Cube" && m.center_fbx_world_cm.iter().any(|v| v.abs() > 20_000_000.) {
                    println!(
                        "[quarantine source] {} / {}: Cube outside the city",
                        e.source, m.geometry_id
                    );
                    continue;
                }
                objects.push(Object {
                    source: i,
                    gid: m.geometry_id,
                    mid: m.model_id,
                    name: m.name,
                    center: m.center_fbx_world_cm,
                    size: m.size_m,
                });
            }
        }
    }
    let raster_offsets: Vec<P> = origins
        .iter()
        .map(|p| {
            [
                (p[0] - origins[anchor][0]) * 100.,
                0.,
                -(p[2] - origins[anchor][2]) * 100.,
            ]
        })
        .collect();
    let (offset, geo) = align(&objects, sources.len(), anchor, Some(&raster_offsets))?;
    println!(
        "Registered {} tiles; {}",
        sources.len(),
        geo["max_cycle_residual_cm"]
    );
    let mut order: Vec<_> = (0..objects.len()).collect();
    order.sort_by_key(|&i| (objects[i].source != anchor, objects[i].source));
    let mut seen: HashMap<String, Vec<usize>> = HashMap::new();
    let mut selected = HashSet::new();
    let mut duplicate_count = 0;
    for i in order {
        let o = &objects[i];
        let pos = center(o, &offset);
        if let Some(name) = identity(&o.name) {
            let previous = seen.entry(name.into()).or_default();
            if previous.iter().any(|&j| {
                let p = &objects[j];
                let q = center(p, &offset);
                (pos[0] - q[0]).hypot(pos[1] - q[1]) <= 200. && compatible(o, p)
            }) {
                duplicate_count += 1;
                continue;
            }
            previous.push(i);
        }
        selected.insert(i);
    }
    let width = area * 100.;
    let mut density: BTreeMap<(i64, i64), usize> = BTreeMap::new();
    for &i in &selected {
        let p = center(&objects[i], &offset);
        if p[0].abs() <= 200000. && p[1].abs() <= 150000. {
            *density
                .entry(((p[0] / width).floor() as i64, (p[1] / width).floor() as i64))
                .or_default() += 1;
        }
    }
    let (&(bx, by), _) = density
        .iter()
        .max_by_key(|(k, n)| (**n, -k.0.abs() - k.1.abs()))
        .context("No buildings in safe test range")?;
    let mut region = [
        bx as f64 * width,
        by as f64 * width,
        (bx + 1) as f64 * width,
        (by + 1) as f64 * width,
    ];
    if let Some(c) = area_center {
        region = region_from_center(c, area);
    }
    let mut selected_objects = HashSet::new();
    let mut centers = Vec::new();
    for &i in &selected {
        let o = &objects[i];
        let p = center(o, &offset);
        if full || (region[0] <= p[0] && p[0] < region[2] && region[1] <= p[1] && p[1] < region[3])
        {
            selected_objects.insert(key(&sources[o.source], o.gid, o.mid));
            centers.push((p, o.size));
        }
    }
    if full {
        region = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for (p, s) in &centers {
            let radius = s[0].max(s[1]) * 50.;
            region[0] = region[0].min(p[0] - radius);
            region[1] = region[1].min(p[1] - radius);
            region[2] = region[2].max(p[0] + radius);
            region[3] = region[3].max(p[1] + radius);
        }
    }
    let index: HashMap<_, _> = sources
        .iter()
        .enumerate()
        .map(|(i, s)| (s.clone(), i))
        .collect();
    let mut batches: BTreeMap<(i64, i64, String), Vec<Matrix>> = BTreeMap::new();
    let mut needed = HashSet::new();
    let mut instances = 0;
    let mut emitted = HashSet::new();
    let mut references = BufWriter::new(File::create(out.join("instance_sources.jsonl"))?);
    for (file, primitive) in [
        ("primitive_instances.jsonl", true),
        ("proposal_placements_2pct.jsonl", false),
    ] {
        for value in lines(&run.join(file))? {
            let v = value?;
            let source = v["source"].as_str().context("Source missing")?;
            let gid = v["geometry_id"].as_i64().context("Geometry ID missing")?;
            let mid = v["model_id"].as_i64().context("Model ID missing")?;
            if !selected_objects.contains(&key(source, gid, mid)) {
                continue;
            }
            let name = if primitive {
                v["template"].as_str().context("Template missing")?.into()
            } else {
                format!(
                    "shape_{}",
                    v["representative_shape_id"]
                        .as_u64()
                        .context("Shape ID missing")?
                )
            };
            let m: Matrix = serde_json::from_value(
                v[if primitive {
                    "unit_template_to_fbx_world_cm"
                } else {
                    "representative_unit_mesh_to_fbx_world_cm"
                }]
                .clone(),
            )?;
            let m = to_ue(m, offset[index[source]]);
            let cx = (m[0][3] / (cell * 100.)).floor() as i64;
            let cy = (m[1][3] / (cell * 100.)).floor() as i64;
            needed.insert(name.clone());
            let group = batches.entry((cx, cy, name.clone())).or_default();
            serde_json::to_writer(
                &mut references,
                &json!({"source":source,"geometry_id":gid,"model_id":mid,"mesh":name,"cell":format!("{cx}_{cy}"),"instance_index":group.len()}),
            )?;
            references.write_all(b"\n")?;
            group.push(m);
            emitted.insert(key(source, gid, mid));
            instances += 1;
        }
    }
    references.flush()?;
    ensure!(
        emitted == selected_objects,
        "Missing placements for {} selected buildings",
        selected_objects.difference(&emitted).count()
    );
    println!(
        "[placements] {} buildings -> {} instances in {} batches",
        emitted.len(),
        instances,
        batches.len()
    );
    let mut meshes = Vec::new();
    let library: Vec<Value> = serde_json::from_reader(BufReader::new(File::open(
        run.join("primitive_library.json"),
    )?))?;
    for item in library {
        let name = item["name"].as_str().context("Bad library key")?;
        if needed.remove(name) {
            let t: Vec<Tri> = serde_json::from_value(item["triangles_unit"].clone())?;
            meshes.push(Mesh {
                key: name.into(),
                triangles_cm: t
                    .into_iter()
                    .map(|t| t.map(|p| p.map(|x| x * 100.)))
                    .collect(),
            });
        }
    }
    let mut representatives: HashMap<Key, String> = HashMap::new();
    for v in lines(&run.join("exact_groups.jsonl"))? {
        let g: Group = serde_json::from_value(v?)?;
        let name = format!("shape_{}", g.shape_id);
        if needed.contains(&name) {
            let p = g.representative;
            representatives.insert(key(&p.source, p.geometry_id, p.model_id), name);
        }
    }
    #[allow(dead_code)]
    fn cache_touch(c: &Cache) {
        let _ = (&c.report_hash, &c.primitives, c.maps, &c.unresolved);
    }
    for i in 0..sources.len() {
        if representatives.is_empty() {
            break;
        }
        println!(
            "[geometry {}/{}] {} prototypes remaining",
            i + 1,
            sources.len(),
            representatives.len()
        );
        let c: Cache = bincode::deserialize_from(BufReader::new(File::open(
            run.join("cache").join(format!("{i:03}.bin")),
        )?))?;
        ensure!(c.version == 2, "Wrong geometry cache version");
        cache_touch(&c);
        for m in c.meshes {
            let _ = (&m.key, &m.vertices, &m.features, &m.points);
            if let Some(name) = representatives.remove(&key(
                &m.placement.source,
                m.placement.geometry_id,
                m.placement.model_id,
            )) {
                needed.remove(&name);
                meshes.push(Mesh {
                    key: name,
                    triangles_cm: m
                        .triangles
                        .into_iter()
                        .map(|t| t.map(|p| p.map(|x| x * 100.)))
                        .collect(),
                });
            }
        }
    }
    ensure!(
        needed.is_empty(),
        "Missing geometry for {} prototype meshes",
        needed.len()
    );
    meshes.sort_by(|a, b| a.key.cmp(&b.key));
    let mut output_batches = Vec::new();
    for ((x, y, name), transforms) in batches {
        output_batches.push(Batch {
            mesh: name,
            cell: format!("{x}_{y}"),
            origin_cm: [x as f64 * cell * 100., y as f64 * cell * 100., 0.],
            transforms,
        });
    }
    let mut spawn = [
        (region[0] + region[2]) / 2.,
        (region[1] + region[3]) / 2.,
        200.,
    ];
    'outer: for dx in 1..10 {
        for dy in 1..10 {
            let x = region[0] + width * dx as f64 / 10.;
            let y = region[1] + width * dy as f64 / 10.;
            if centers.iter().all(|(p, s)| {
                (p[0] - x).abs() > s[0].max(s[1]) * 50. + 100.
                    || (p[1] - y).abs() > s[0].max(s[1]) * 50. + 100.
            }) {
                spawn = [x, y, 200.];
                break 'outer;
            }
        }
    }
    let statistics = json!({"mode":if full{"full_city"}else{"test_area"},"area_bounds_ue_cm":region,"cell_size_m":cell,"anchor_source":sources[anchor],"source_objects_before_dedup":objects.len(),"physical_numeric_id_duplicates_removed":duplicate_count,"selected_source_buildings":selected_objects.len(),"instances":instances,"mesh_assets":meshes.len(),"batch_actors":output_batches.len(),"registration":geo,"source_order":sources,"player_start_ue_cm":spawn,"coordinate_conversion":"Legacy manifest=(FBX.x,-FBX.z,FBX.y), centimetres; native importer reflects whole components to Unreal east/south/up; height preserved","runtime_collision":"box-only initial benchmark","runtime_streaming":"spatial manifest; sample import remains bounded to selected test area"});
    let manifest = Manifest {
        version: 1,
        meshes,
        batches: output_batches,
        statistics: statistics.clone(),
    };
    let mut f = BufWriter::new(File::create(out.join("manifest.json"))?);
    serde_json::to_writer(&mut f, &manifest)?;
    f.flush()?;
    serde_json::to_writer_pretty(File::create(out.join("summary.json"))?, &statistics)?;
    println!("{}", serde_json::to_string_pretty(&statistics)?);
    Ok(())
}
fn region_from_center(center: [f64; 2], area_m: f64) -> [f64; 4] {
    let half = area_m * 50.;
    [
        center[0] * 100. - half,
        center[1] * 100. - half,
        center[0] * 100. + half,
        center[1] * 100. + half,
    ]
}
fn main() {
    if let Err(e) = run() {
        eprintln!("EXPORT ERROR: {e:#}");
        std::process::exit(1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn centered_region_is_in_centimetres_and_crosses_negative_cells() {
        assert_eq!(
            region_from_center([0., 0.], 4000.),
            [-200000., -200000., 200000., 200000.]
        );
        assert_eq!(
            region_from_center([10., -20.], 1000.),
            [-49000., -52000., 51000., 48000.]
        );
    }
    #[test]
    fn registration_and_coordinate_units() {
        let a = Object {
            source: 0,
            gid: 1,
            mid: 1,
            name: "100".into(),
            center: [100., 300., 200.],
            size: [10., 20., 5.],
        };
        let mut objects = Vec::new();
        for id in 0..7 {
            let mut x = a.clone();
            x.name = format!("{}", 100 + id);
            x.center[0] += id as f64 * 100.;
            objects.push(x.clone());
            x.source = 1;
            x.center[0] -= 10000.;
            x.center[2] += 20000.;
            objects.push(x);
        }
        let (offset, _) = align(&objects, 2, 0, None).unwrap();
        assert_eq!(offset[1], [10000., 0., -20000.]);
        assert_eq!(center(&objects[0], &offset), center(&objects[1], &offset));
    }
    #[test]
    fn disconnected_tiles_rejected() {
        assert!(align(&[], 2, 0, None).is_err());
    }
    #[test]
    fn unit_template_transform_keeps_size() {
        let m = [
            [2000., 0., 0., 1000.],
            [0., 0., 800., 300.],
            [0., -500., 0., 2000.],
            [0., 0., 0., 1.],
        ];
        let t = to_ue(m, [100., 0., 200.]);
        assert_eq!(t[0], [20., 0., 0., 1100.]);
        assert_eq!(t[1], [0., 5., 0., -2200.]);
        assert_eq!(t[2], [0., 0., 8., 300.]);
    }
}
