use anyhow::{Context, Result, bail, ensure};
use building_dedup::{
    fbx,
    geometry::{self, D, Metrics, P, Tri},
    optimization, search,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

const VERSION: u32 = 2;
#[derive(Clone)]
struct Args {
    scan: PathBuf,
    work: PathBuf,
    neighbors: usize,
    samples: usize,
    workers: usize,
    seconds: f64,
    file_limit: Option<usize>,
    max_pairs: Option<usize>,
}
impl Args {
    fn parse() -> Result<Self> {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let mut a = Self {
            scan: project.join("Saved/BoxScanner/20261203_200347_688090"),
            work: project.join("Saved/BuildingDedupRust/saint_petersburg_3m_v2"),
            neighbors: 20,
            samples: 64,
            workers: 4,
            seconds: 21600.,
            file_limit: None,
            max_pairs: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(key) = args.next() {
            if key == "--help" {
                println!(
                    "building-dedup [--scan DIR] [--work DIR] [--neighbors 20] [--samples 64] [--workers 4] [--seconds 21600] [--file-limit N] [--max-pairs N]\nNo bounding dimensions are compared. Source FBX is read-only. Same work directory resumes saved batches. Approximate matches are review proposals."
                );
                std::process::exit(0)
            }
            let value = args
                .next()
                .with_context(|| format!("Missing value for {key}"))?;
            match key.as_str() {
                "--scan" => a.scan = value.into(),
                "--work" => a.work = value.into(),
                "--neighbors" => a.neighbors = value.parse()?,
                "--samples" => a.samples = value.parse()?,
                "--workers" => a.workers = value.parse()?,
                "--seconds" => a.seconds = value.parse()?,
                "--file-limit" => a.file_limit = Some(value.parse()?),
                "--max-pairs" => a.max_pairs = Some(value.parse()?),
                _ => bail!("Unknown option {key}"),
            }
        }
        ensure!((1..=100).contains(&a.neighbors), "neighbors must be 1..100");
        ensure!((16..=512).contains(&a.samples), "samples must be 16..512");
        ensure!(
            (1..=32).contains(&a.workers) && a.seconds.is_finite() && a.seconds > 0.,
            "Invalid workers/time budget"
        );
        ensure!(
            a.file_limit != Some(0) && a.max_pairs != Some(0),
            "Validation limits must be positive"
        );
        Ok(a)
    }
}
struct Logger {
    start: Instant,
    file: std::sync::Mutex<BufWriter<File>>,
}
impl Logger {
    fn log(&self, text: impl AsRef<str>) {
        let line = format!(
            "[+{:>8.1}s] {}",
            self.start.elapsed().as_secs_f64(),
            text.as_ref()
        );
        println!("{line}");
        let _ = std::io::stdout().flush();
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
    }
}
struct Budget {
    start: Instant,
    duration: Duration,
    stop: Arc<AtomicBool>,
}
impl Budget {
    fn active(&self) -> bool {
        self.start.elapsed() < self.duration && !self.stop.load(Ordering::Relaxed)
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let temp = path.with_extension("json.tmp");
    {
        let mut f = BufWriter::new(File::create(&temp)?);
        serde_json::to_writer_pretty(&mut f, value)?;
        f.flush()?;
        f.get_ref().sync_all()?;
    }
    fs::rename(temp, path)?;
    Ok(())
}
fn atomic_binary(path: &Path, value: &impl Serialize) -> Result<()> {
    let temp = path.with_extension("bin.tmp");
    {
        let mut f = BufWriter::new(File::create(&temp)?);
        bincode::serialize_into(&mut f, value)?;
        f.flush()?;
        f.get_ref().sync_all()?;
    }
    fs::rename(temp, path)?;
    Ok(())
}
#[derive(Deserialize)]
struct Entry {
    source: String,
    result: String,
}
#[derive(Deserialize)]
struct ScanSummary {
    status: String,
    root: String,
    files: Vec<Entry>,
    errors: Vec<Value>,
}
#[derive(Clone, Deserialize)]
struct Measurement {
    geometry_id: i64,
    model_id: i64,
    name: String,
    center_fbx_world_cm: P,
    axes_fbx_world_columns: [[f64; 3]; 3],
    model_world_matrix_source_units: [[f64; 4]; 4],
    approx_face_coverage: [f64; 6],
    nonmanifold_edges: usize,
    connected_components: usize,
    degenerate_faces: usize,
}
#[derive(Deserialize)]
struct Unknown {
    geometry_id: i64,
    model_id: Option<i64>,
    name: String,
    reason: String,
}
#[derive(Deserialize)]
struct Report {
    source: String,
    source_size_bytes: u64,
    source_mtime_ns: u64,
    settings: Value,
    measurements: Vec<Measurement>,
    unmeasured: Vec<Unknown>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Placement {
    source: String,
    geometry_id: i64,
    model_id: i64,
    name: String,
    canonical_unit_to_fbx_world_cm: [[f64; 4]; 4],
    surface_warning: bool,
    scale_m: P,
    primitive_fit: Option<optimization::PrimitiveFit>,
}
#[derive(Serialize, Deserialize)]
struct Unresolved {
    source: String,
    geometry_id: i64,
    model_id: Option<i64>,
    name: String,
    reason: String,
}
#[derive(Serialize, Deserialize)]
struct CachedMesh {
    placement: Placement,
    key: String,
    vertices: Vec<P>,
    triangles: Vec<Tri>,
    features: [f64; D],
    points: Vec<P>,
}
#[derive(Serialize, Deserialize)]
struct FileCache {
    version: u32,
    report_hash: String,
    meshes: Vec<CachedMesh>,
    primitives: Vec<Placement>,
    maps: usize,
    unresolved: Vec<Unresolved>,
}
struct Shape {
    key: String,
    triangles: Vec<Tri>,
    features: [f64; D],
    points: Vec<P>,
    members: Vec<Placement>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Pair {
    a: u32,
    b: u32,
    #[serde(rename = "normalized_unit_space_metrics")]
    metrics: Metrics,
    worst_case_error_bound_m: f64,
}
#[derive(Default, Serialize, Deserialize)]
struct Checkpoint {
    next_pair: usize,
    match_file_bytes: u64,
}

fn warning(m: &Measurement) -> bool {
    !([0, 1, 2, 3, 5]
        .iter()
        .all(|&i| (m.approx_face_coverage[i] - 1.).abs() <= 0.02)
        && (m.approx_face_coverage[4] <= 0.001 || (m.approx_face_coverage[4] - 1.).abs() <= 0.02)
        && m.nonmanifold_edges == 0
        && m.connected_components == 1
        && m.degenerate_faces == 0)
}
fn placement(m: &Measurement, source: &str, angle: f64, scale: P) -> Placement {
    let mut matrix = [[0.; 4]; 4];
    matrix[3][3] = 1.;
    for col in 0..3 {
        let mut e = [0.; 3];
        e[col] = 1.;
        let v = geometry::rotate(e, -angle);
        for (row, out) in matrix.iter_mut().enumerate().take(3) {
            out[col] = (0..3)
                .map(|k| m.axes_fbx_world_columns[row][k] * scale[k] * v[k] * 100.)
                .sum();
        }
    }
    for (row, out) in matrix.iter_mut().enumerate().take(3) {
        out[3] = m.center_fbx_world_cm[row];
    }
    Placement {
        source: source.into(),
        geometry_id: m.geometry_id,
        model_id: m.model_id,
        name: m.name.clone(),
        canonical_unit_to_fbx_world_cm: matrix,
        surface_warning: warning(m),
        scale_m: [
            geometry::length([matrix[0][0], matrix[1][0], matrix[2][0]]) / 100.,
            geometry::length([matrix[0][1], matrix[1][1], matrix[2][1]]) / 100.,
            geometry::length([matrix[0][2], matrix[1][2], matrix[2][2]]) / 100.,
        ],
        primitive_fit: None,
    }
}
fn make_mesh(
    m: &Measurement,
    source: &str,
    unit: f64,
    g: &fbx::Geometry,
    samples: usize,
    active: &impl Fn() -> bool,
) -> Result<CachedMesh> {
    let local: Vec<P> = g
        .vertices
        .iter()
        .map(|p| {
            let world: P = std::array::from_fn(|row| {
                ((0..3)
                    .map(|col| m.model_world_matrix_source_units[row][col] * p[col])
                    .sum::<f64>()
                    + m.model_world_matrix_source_units[row][3])
                    * unit
                    - m.center_fbx_world_cm[row]
            });
            std::array::from_fn(|col| {
                (0..3)
                    .map(|row| world[row] * m.axes_fbx_world_columns[row][col])
                    .sum::<f64>()
                    / 100.
            })
        })
        .collect();
    ensure!(
        !local.is_empty() && local.iter().flatten().all(|x| x.is_finite()),
        "Invalid source vertices"
    );
    let (normalized, scale) = optimization::normalize(&local)?;
    let faces: Vec<Vec<usize>> = g
        .polygons
        .iter()
        .filter(|face| {
            if face.len() < 3 {
                return false;
            }
            let a = normalized[face[0]];
            face[1..].windows(2).any(|p| {
                geometry::length(geometry::cross(
                    geometry::sub(normalized[p[0]], a),
                    geometry::sub(normalized[p[1]], a),
                )) > 1e-12
            })
        })
        .cloned()
        .collect();
    let (key, vertices, angle) = geometry::canonical(&normalized, &faces);
    let triangles = geometry::triangulate(&vertices, &faces)?;
    let features = geometry::descriptor(&vertices, &faces, &triangles)?;
    let points = geometry::sample(&vertices, &triangles, samples);
    let mut pose = placement(m, source, angle, scale);
    pose.primitive_fit = optimization::classify(
        &vertices,
        &triangles,
        pose.scale_m,
        m.approx_face_coverage[4] > 0.5,
        active,
    );
    Ok(CachedMesh {
        placement: pose,
        key,
        vertices,
        triangles,
        features,
        points,
    })
}
fn extract(
    report: &Report,
    source: &str,
    report_hash: String,
    args: &Args,
    budget: &Budget,
    log: &Logger,
) -> Result<Option<FileCache>> {
    let geometries = fbx::read(Path::new(&report.source))?;
    let unit = report
        .settings
        .get("UnitScaleFactor")
        .and_then(|v| v.get(0))
        .and_then(Value::as_f64)
        .unwrap_or(1.);
    ensure!(unit.is_finite() && unit > 0., "Invalid source unit scale");
    let mut cache = FileCache {
        version: VERSION,
        report_hash,
        meshes: vec![],
        primitives: vec![],
        maps: 0,
        unresolved: vec![],
    };
    for (i, m) in report.measurements.iter().enumerate() {
        if !budget.active() {
            return Ok(None);
        }
        if m.name.to_uppercase().starts_with("EXPORT_OSM_MAPNIK") {
            cache.maps += 1;
        } else {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let g = geometries
                    .get(&m.geometry_id)
                    .context("Geometry missing from FBX")?;
                make_mesh(m, source, unit, g, args.samples, &|| budget.active())
            }));
            match result {
                Ok(Ok(mesh)) => {
                    if mesh.placement.primitive_fit.is_some() {
                        cache.primitives.push(mesh.placement)
                    } else {
                        cache.meshes.push(mesh)
                    }
                }
                other => {
                    let reason = match other {
                        Ok(Err(e)) => format!("{e:#}"),
                        _ => "Geometry library rejected invalid input".into(),
                    };
                    log.log(format!("WARNING {} {}: {}", source, m.geometry_id, reason));
                    cache.unresolved.push(Unresolved {
                        source: source.into(),
                        geometry_id: m.geometry_id,
                        model_id: Some(m.model_id),
                        name: m.name.clone(),
                        reason,
                    });
                }
            }
        }
        if (i + 1) % 500 == 0 {
            log.log(format!(
                "Extraction {}/{}; remaining {}; primitives {}; meshes {}",
                i + 1,
                report.measurements.len(),
                report.measurements.len() - i - 1,
                cache.primitives.len(),
                cache.meshes.len()
            ));
        }
    }
    if !budget.active() {
        return Ok(None);
    }
    cache
        .unresolved
        .extend(report.unmeasured.iter().map(|m| Unresolved {
            source: source.into(),
            geometry_id: m.geometry_id,
            model_id: m.model_id,
            name: m.name.clone(),
            reason: m.reason.clone(),
        }));
    Ok(Some(cache))
}
fn find_fbx(root: &Path, out: &mut HashSet<PathBuf>) -> Result<()> {
    for e in fs::read_dir(root)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            find_fbx(&e.path(), out)?;
        } else if e
            .path()
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("fbx"))
        {
            out.insert(e.path().canonicalize()?);
        }
    }
    Ok(())
}
fn write_catalog(
    work: &Path,
    shapes: &[Shape],
    primitives: &[Placement],
    unresolved: &[Unresolved],
) -> Result<()> {
    let mut f = BufWriter::new(File::create(work.join("exact_groups.jsonl"))?);
    for (i, s) in shapes.iter().enumerate() {
        serde_json::to_writer(
            &mut f,
            &json!({"shape_id":i,"fingerprint":s.key,"representative":s.members[0],"placements":s.members}),
        )?;
        writeln!(f)?;
    }
    f.flush()?;
    let mut f = BufWriter::new(File::create(work.join("primitive_instances.jsonl"))?);
    for p in primitives {
        if let Some(fit) = &p.primitive_fit {
            for component in &fit.components {
                let mut matrix = optimization::affine(0., component.center);
                for (i, axis) in matrix.iter_mut().enumerate().take(3) {
                    axis[i] = component.size[i];
                }
                let world = optimization::compose(p.canonical_unit_to_fbx_world_cm, matrix);
                serde_json::to_writer(
                    &mut f,
                    &json!({"template":component.template,"source":p.source,"geometry_id":p.geometry_id,"model_id":p.model_id,"unit_template_to_fbx_world_cm":world,"fitting_error_bound_m":fit.error_bound_m}),
                )?;
                writeln!(f)?;
            }
        }
    }
    f.flush()?;
    atomic_json(
        &work.join("primitive_library.json"),
        &optimization::library(),
    )?;
    let mut f = BufWriter::new(File::create(work.join("primitive_placements.jsonl"))?);
    for p in primitives {
        serde_json::to_writer(&mut f, p)?;
        writeln!(f)?;
    }
    f.flush()?;
    atomic_json(&work.join("unresolved.json"), &unresolved)?;
    Ok(())
}
fn load_pairs(path: &Path) -> Result<Vec<Pair>> {
    let mut out = Vec::new();
    if path.exists() {
        for line in BufReader::new(File::open(path)?).lines() {
            let line = line?;
            if !line.trim().is_empty() {
                out.push(serde_json::from_str(&line)?);
            }
        }
    }
    Ok(out)
}
fn proposals(shapes: &[Shape], pairs: &[Pair], work: &Path) -> Result<Value> {
    let mut adjacency = vec![Vec::new(); shapes.len()];
    for (i, p) in pairs.iter().enumerate() {
        if p.worst_case_error_bound_m <= 3. {
            adjacency[p.a as usize].push((p.b as usize, i));
            adjacency[p.b as usize].push((p.a as usize, i));
        }
    }
    let mut scenarios = Vec::new();
    let mut csv = BufWriter::new(File::create(work.join("proposal_groups.csv"))?);
    writeln!(csv, "normalized_error,shape_id,representative")?;
    let mut poses = BufWriter::new(File::create(work.join("proposal_placements_2pct.jsonl"))?);
    for threshold in [0.005, 0.01, 0.02, 0.03, 0.05] {
        let mut assigned = vec![None; shapes.len()];
        let mut chosen_pair = vec![None; shapes.len()];
        let mut order: Vec<_> = (0..shapes.len()).collect();
        let degrees: Vec<_> = adjacency
            .iter()
            .map(|v| {
                v.iter()
                    .filter(|(_, p)| pairs[*p].metrics.max_m <= threshold)
                    .count()
            })
            .collect();
        order.sort_by(|&a, &b| {
            degrees[b]
                .cmp(&degrees[a])
                .then(shapes[a].triangles.len().cmp(&shapes[b].triangles.len()))
                .then(a.cmp(&b))
        });
        let mut groups = 0;
        for representative in order {
            if assigned[representative].is_some() {
                continue;
            }
            groups += 1;
            assigned[representative] = Some(representative);
            for &(member, pair) in &adjacency[representative] {
                if pairs[pair].metrics.max_m <= threshold && assigned[member].is_none() {
                    assigned[member] = Some(representative);
                    chosen_pair[member] = Some(pair);
                }
            }
        }
        for (i, rep) in assigned.iter().enumerate() {
            let rep = rep.unwrap();
            writeln!(csv, "{threshold},{i},{rep}")?;
            if threshold == 0.02 {
                for member in &shapes[i].members {
                    let (mut transform, mut error) = (optimization::affine(0., [0.; 3]), 0.);
                    if let Some(index) = chosen_pair[i] {
                        let pair = &pairs[index];
                        let a = pair.metrics.yaw_b_to_a;
                        let t = pair.metrics.translation_b_to_a;
                        transform = if rep == pair.a as usize {
                            optimization::affine(-a, geometry::rotate(geometry::mul(t, -1.), -a))
                        } else {
                            optimization::affine(a, t)
                        };
                        error = pair.metrics.max_m * member.scale_m.into_iter().fold(0., f64::max);
                    }
                    let world =
                        optimization::compose(member.canonical_unit_to_fbx_world_cm, transform);
                    serde_json::to_writer(
                        &mut poses,
                        &json!({"representative_shape_id":rep,"source":member.source,"geometry_id":member.geometry_id,"model_id":member.model_id,"representative_unit_mesh_to_fbx_world_cm":world,"error_bound_m":error,"review_only":true}),
                    )?;
                    writeln!(poses)?;
                }
            }
        }
        scenarios.push(json!({"maximum_normalized_error":threshold,"maximum_physical_error_m":3,"proposed_unique_scaled_meshes":groups,"reference_selection":"highest direct-match degree; no similarity chains","review_only":true}));
    }
    csv.flush()?;
    poses.flush()?;
    Ok(json!(scenarios))
}
fn run(args: Args) -> Result<()> {
    fs::create_dir_all(args.work.join("cache"))?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(args.work.join("run.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("Another run is already using this work directory")?;
    let log = Logger {
        start: Instant::now(),
        file: std::sync::Mutex::new(BufWriter::new(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(args.work.join("scan.log"))?,
        )),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    ctrlc::set_handler(move || {
        signal.store(true, Ordering::Relaxed);
    })?;
    let budget = Budget {
        start: Instant::now(),
        duration: Duration::from_secs_f64(args.seconds),
        stop,
    };
    rayon::ThreadPoolBuilder::new()
        .num_threads(args.workers)
        .build_global()?;
    let summary_bytes = fs::read(args.scan.join("summary.json"))?;
    let summary: ScanSummary = serde_json::from_slice(&summary_bytes)?;
    ensure!(
        summary.status == "complete" && summary.errors.is_empty(),
        "Input box measurement run is incomplete"
    );
    let expected: HashSet<_> = summary
        .files
        .iter()
        .map(|e| Path::new(&summary.root).join(&e.source).canonicalize())
        .collect::<std::io::Result<_>>()?;
    let mut actual = HashSet::new();
    find_fbx(Path::new(&summary.root), &mut actual)?;
    ensure!(
        expected == actual,
        "FBX inventory changed; regenerate source measurements"
    );
    let report_hashes: Vec<_> = summary
        .files
        .iter()
        .map(|e| fs::read(args.scan.join(&e.result)).map(|bytes| hash(&bytes)))
        .collect::<std::io::Result<_>>()?;
    let config = json!({"version":VERSION,"measurement_summary_sha256":hash(&summary_bytes),"report_hashes":report_hashes,"neighbors":args.neighbors,"samples":args.samples,"primitive_error_limit_m":3,"positive_xyz_scale_normalization":true,"primitive_normalized_error_limit":0.05,"footprint_snapping_limit":0.02,"modular_boxes":true,"file_limit":args.file_limit,
        "features":["log_footprint_perimeter","log_footprint_area","log_surface_area","compactness","holes","components","soft_vertex_count","soft_face_count","six_angle_bins","two_relative_edge_quantiles"],
        "dimensions_used_for_candidate_filtering":false,"dimensions_used_only_for_scaling_and_error_conversion":true,"approximate_matches_review_only":true});
    let config_path = args.work.join("config.json");
    if config_path.exists() {
        let old: Value = serde_json::from_slice(&fs::read(&config_path)?)?;
        ensure!(
            old == config,
            "Analysis settings changed; choose another --work directory"
        );
    } else {
        atomic_json(&config_path, &config)?;
    }
    log.log(format!("START/RESUME: Rust; {} workers; at most {} neighbours/object; time budget {:.1}h; NO bounding dimensions",args.workers,args.neighbors,args.seconds/3600.));
    let mut shapes: Vec<Shape> = vec![];
    let mut lookup: HashMap<String, usize> = HashMap::new();
    let mut primitives = Vec::new();
    let mut unresolved = Vec::new();
    let mut maps = 0;
    let mut files_done = 0;
    let mut partial = false;
    let n = args
        .file_limit
        .unwrap_or(summary.files.len())
        .min(summary.files.len());
    for (i, entry) in summary.files.iter().take(n).enumerate() {
        if !budget.active() {
            partial = true;
            break;
        }
        let report: Report = serde_json::from_slice(&fs::read(args.scan.join(&entry.result))?)?;
        let metadata = fs::metadata(&report.source)?;
        let ns = metadata.modified()?.duration_since(UNIX_EPOCH)?.as_nanos();
        ensure!(
            metadata.len() == report.source_size_bytes && ns == report.source_mtime_ns as u128,
            "Source FBX changed: {}",
            report.source
        );
        let cache_path = args.work.join("cache").join(format!("{i:03}.bin"));
        log.log(format!(
            "FILE {}/{}; remaining {}; {}",
            i + 1,
            n,
            n - i - 1,
            entry.source
        ));
        let cache = if cache_path.exists() {
            let c: FileCache = bincode::deserialize_from(BufReader::new(File::open(&cache_path)?))?;
            ensure!(
                c.version == VERSION && c.report_hash == report_hashes[i],
                "Stale geometry cache"
            );
            log.log("Cached extraction reused");
            c
        } else {
            match extract(
                &report,
                &entry.source,
                report_hashes[i].clone(),
                &args,
                &budget,
                &log,
            )? {
                Some(c) => {
                    atomic_binary(&cache_path, &c)?;
                    c
                }
                None => {
                    partial = true;
                    break;
                }
            }
        };
        primitives.extend(cache.primitives);
        maps += cache.maps;
        unresolved.extend(cache.unresolved);
        for m in cache.meshes {
            if let Some(&id) = lookup.get(&m.key) {
                shapes[id].members.push(m.placement);
            } else {
                lookup.insert(m.key.clone(), shapes.len());
                shapes.push(Shape {
                    key: m.key,
                    triangles: m.triangles,
                    features: m.features,
                    points: m.points,
                    members: vec![m.placement],
                });
            }
        }
        files_done += 1;
        log.log(format!(
            "CATALOG: primitives {}; scale-equivalent unique meshes {}; unresolved {}",
            primitives.len(),
            shapes.len(),
            unresolved.len()
        ));
    }
    // Old pair IDs belong to the FULL stable catalogue. If a resumed extraction
    // runs out of budget early, keep those reports/checkpoints untouched.
    if partial {
        atomic_json(
            &args.work.join("summary.json"),
            &json!({"status":"partial_extraction","files_processed":files_done,
            "files_total":summary.files.len(),"cube_placements_loaded":primitives.len(),"unique_meshes_loaded":shapes.len(),
            "elapsed_seconds":budget.start.elapsed().as_secs_f64(),"cached_files_and_old_pair_checkpoint_preserved":true}),
        )?;
        log.log("STOPPED during extraction: saved file caches and old pair checkpoints are preserved. Rerun to resume.");
        return Ok(());
    }
    write_catalog(&args.work, &shapes, &primitives, &unresolved)?;
    let mut checkpoint = Checkpoint::default();
    let mut candidate_count = 0;
    if !partial && budget.active() {
        let candidate_path = args.work.join("candidate_pairs.bin");
        let candidates: Vec<[u32; 2]> = if candidate_path.exists() {
            bincode::deserialize_from(BufReader::new(File::open(candidate_path)?))?
        } else {
            log.log("Building two GLOBAL descriptor indexes: full features + features without vertex/face counts");
            let f: Vec<_> = shapes.iter().map(|s| s.features).collect();
            let mut p = search::candidates(&f, args.neighbors);
            p.retain(|&[a, b]| {
                (shapes[a as usize].features[4] - shapes[b as usize].features[4]).abs() < 1e-8
                    && (shapes[a as usize].features[5] - shapes[b as usize].features[5]).abs()
                        < 1e-8
            });
            atomic_binary(&candidate_path, &p)?;
            p
        };
        candidate_count = candidates.len();
        let checkpoint_path = args.work.join("checkpoint.json");
        if checkpoint_path.exists() {
            checkpoint = serde_json::from_slice(&fs::read(&checkpoint_path)?)?;
        }
        ensure!(
            checkpoint.next_pair <= candidates.len(),
            "Invalid pair checkpoint"
        );
        let near_path = args.work.join("near_pairs.jsonl");
        let mut near = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&near_path)?;
        ensure!(
            near.metadata()?.len() >= checkpoint.match_file_bytes,
            "Truncated match file"
        );
        near.set_len(checkpoint.match_file_bytes)?;
        near.seek(SeekFrom::End(0))?;
        log.log(format!(
            "COMPARE: {} global candidates; already checked {}; remaining {}",
            candidate_count,
            checkpoint.next_pair,
            candidate_count - checkpoint.next_pair
        ));
        let first = checkpoint.next_pair;
        let compare_start = Instant::now();
        let mut last = Instant::now();
        while checkpoint.next_pair < candidates.len() {
            if !budget.active()
                || args
                    .max_pairs
                    .is_some_and(|n| checkpoint.next_pair - first >= n)
            {
                partial = true;
                break;
            }
            let available = args
                .max_pairs
                .map_or(32, |n| (n - (checkpoint.next_pair - first)).min(32));
            let end = (checkpoint.next_pair + available).min(candidates.len());
            let batch = &candidates[checkpoint.next_pair..end];
            let result: Vec<Option<Pair>> = batch
                .par_iter()
                .map(|&[a, b]| {
                    let (sa, sb) = (&shapes[a as usize], &shapes[b as usize]);
                    optimization::compare(
                        &sa.points,
                        &sa.triangles,
                        &sb.points,
                        &sb.triangles,
                        &|| budget.active(),
                    )
                    .map(|metrics| {
                        let scale = sa
                            .members
                            .iter()
                            .chain(&sb.members)
                            .flat_map(|m| m.scale_m)
                            .fold(0., f64::max);
                        let bound = metrics.max_m * scale;
                        Pair {
                            a,
                            b,
                            metrics,
                            worst_case_error_bound_m: bound,
                        }
                    })
                })
                .collect();
            let mut completed = 0;
            for pair in result {
                let Some(pair) = pair else { break };
                if pair.metrics.p95_m <= 0.10 {
                    serde_json::to_writer(&mut near, &pair)?;
                    writeln!(near)?;
                }
                completed += 1;
            }
            near.flush()?;
            near.sync_all()?;
            checkpoint.next_pair += completed;
            checkpoint.match_file_bytes = near.metadata()?.len();
            atomic_json(&checkpoint_path, &checkpoint)?;
            if last.elapsed() > Duration::from_secs(5) || checkpoint.next_pair == candidate_count {
                let rate = (checkpoint.next_pair - first) as f64
                    / compare_start.elapsed().as_secs_f64().max(0.001);
                log.log(format!(
                    "Pairs {}/{}; remaining {}; {:.1} pairs/s; ETA {:.2}h; budget left {:.2}h",
                    checkpoint.next_pair,
                    candidate_count,
                    candidate_count - checkpoint.next_pair,
                    rate,
                    (candidate_count - checkpoint.next_pair) as f64 / rate.max(0.001) / 3600.,
                    (args.seconds - budget.start.elapsed().as_secs_f64()).max(0.) / 3600.
                ));
                last = Instant::now();
            }
            if completed < batch.len() {
                partial = true;
                break;
            }
        }
    } else {
        partial = true;
    }
    let near = load_pairs(&args.work.join("near_pairs.jsonl"))?;
    let scenarios = proposals(&shapes, &near, &args.work)?;
    let mesh_placements: usize = shapes.iter().map(|s| s.members.len()).sum();
    let status = if partial {
        "partial_budget_or_validation_limit"
    } else if n < summary.files.len() {
        "complete_validation_subset"
    } else {
        "complete_bounded_candidate_search"
    };
    let mut output = json!({"status":status,"files_processed":files_done,"files_total":summary.files.len(),"elapsed_seconds":budget.start.elapsed().as_secs_f64(),
        "primitive_buildings":primitives.len(),"primitive_surface_warnings":primitives.iter().filter(|p|p.surface_warning).count(),"map_underlays":maps,"unresolved_or_unmeasured":unresolved.len(),
        "remaining_mesh_placements":mesh_placements,"scale_equivalent_unique_meshes":shapes.len(),"candidate_pairs":candidate_count,"pairs_checked":checkpoint.next_pair,"review_pairs":near.len(),
        "dimensions_used_for_candidate_filtering":false,"dimensions_used_only_for_scaling_and_error_conversion":true,"approximate_groups":scenarios,"approximate_groups_are_review_only":true,
        "limitations":["Limited nearest neighbours can miss matches","Surface distances are sampled; alignment can have local minima","Independent positive XYZ scaling; quarter turns and translation, no shear or reflection","Counts include duplicate placements across tile coordinate origins","No source assets were modified"]});
    let mut kinds: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut used = HashSet::new();
    let mut instances = 0;
    for p in &primitives {
        if let Some(fit) = &p.primitive_fit {
            *kinds.entry(fit.kind.clone()).or_default() += 1;
            for c in &fit.components {
                used.insert(c.template.clone());
                instances += 1;
            }
        }
    }
    output["primitive_buildings_by_type"] = json!(kinds);
    output["primitive_mesh_instances"] = json!(instances);
    output["unique_primitive_templates_used"] = json!(used.len());
    output["scaled_reuse_enabled"] = json!(true);
    output["quarter_turns_only_no_shear"] = json!(true);
    output["represented_source_objects"] =
        json!(primitives.len() + mesh_placements + unresolved.len() + maps);
    output["limitations"] = json!([
        "Finite surface sampling; approximate fits need visual review",
        "Feature neighbours are bounded, some matches may be missed",
        "Positive per-axis scaling only; quarter turns plus translation avoid shear",
        "Source tile origins are preserved, not georeferenced into a common origin",
        "No source geometry or Unreal asset was modified"
    ]);
    atomic_json(&args.work.join("summary.json"), &output)?;
    log.log(format!(
        "FINISHED: {status}; primitives {}; scale-equivalent unique meshes {}; checked {}/{}; output {}",
        primitives.len(),
        shapes.len(),
        checkpoint.next_pair,
        candidate_count,
        args.work.display()
    ));
    Ok(())
}
fn main() {
    if let Err(error) = Args::parse().and_then(run) {
        eprintln!("ERROR: {error:#}");
        std::process::exit(1)
    }
}
