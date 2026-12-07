//! Shared inventory, checkpoints and native measurement stage for city analysis.
use crate::{
    fbx, paths,
    measurement::{self, Report},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceFile {
    pub relative: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified_ns: u64,
    pub city: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Inventory {
    pub root: PathBuf,
    pub source_folders: Vec<PathBuf>,
    pub files: Vec<SourceFile>,
    pub cities: BTreeMap<String, usize>,
    pub blend_without_fbx: Vec<String>,
    pub skipped_links: Vec<String>,
}
impl Inventory {
    fn source_scopes(&self) -> Vec<PathBuf> {
        self.source_folders
            .iter()
            .map(|path| paths::relative_to(path, &self.root))
            .collect()
    }

    pub fn portable_snapshot(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.root = PathBuf::from(".");
        snapshot.source_folders = self.source_scopes();
        for file in &mut snapshot.files {
            file.path = PathBuf::from(&file.relative);
        }
        snapshot
    }
}
pub fn canonical(path: &Path) -> Result<PathBuf> {
    let p = fs::canonicalize(path)?;
    #[cfg(windows)]
    {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(rest));
        }
    }
    Ok(p)
}
pub fn output_path(path: &Path) -> Result<PathBuf> {
    let abs = std::path::absolute(path)?;
    let mut normalized = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            _ => normalized.push(c.as_os_str()),
        }
    }
    let mut base = normalized.clone();
    let mut tail = Vec::new();
    while !base.exists() {
        tail.push(base.file_name().context("Invalid output path")?.to_owned());
        ensure!(base.pop(), "Cannot resolve output path");
    }
    let mut out = canonical(&base)?;
    for c in tail.into_iter().rev() {
        out.push(c);
    }
    Ok(out)
}
pub fn ensure_separate(root: &Path, output: &Path) -> Result<()> {
    let r = root.to_string_lossy().replace('\\', "/").to_lowercase();
    let o = output.to_string_lossy().replace('\\', "/").to_lowercase();
    ensure!(
        r != o && !o.starts_with(&(r.clone() + "/")) && !r.starts_with(&(o + "/")),
        "Analysis output must be separate from the source tree"
    );
    Ok(())
}
pub fn inventory(root: &Path) -> Result<Inventory> {
    inventory_selected(root, &[root.to_path_buf()])
}
pub fn inventory_selected(root: &Path, selected: &[PathBuf]) -> Result<Inventory> {
    let root = canonical(root)?;
    ensure!(root.is_dir(), "Source root is not a directory");
    let mut out = Inventory {
        root: root.clone(),
        source_folders: selected
            .iter()
            .map(|p| canonical(p))
            .collect::<Result<_>>()?,
        files: vec![],
        cities: BTreeMap::new(),
        blend_without_fbx: vec![],
        skipped_links: vec![],
    };
    let mut blends = Vec::new();
    fn visit(dir: &Path, out: &mut Inventory, blends: &mut Vec<PathBuf>) -> Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            let typ = e.file_type()?;
            if typ.is_symlink() {
                out.skipped_links
                    .push(p.strip_prefix(&out.root)?.to_string_lossy().into_owned());
                continue;
            }
            if typ.is_dir() {
                visit(&p, out, blends)?;
            } else if typ.is_file() {
                let ext = p
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase();
                if ext == "fbx" {
                    let rel = p.strip_prefix(&out.root)?;
                    let city = if rel.components().count() > 1 {
                        rel.components()
                            .next()
                            .unwrap()
                            .as_os_str()
                            .to_string_lossy()
                            .into_owned()
                    } else {
                        "(root)".into()
                    };
                    let m = e.metadata()?;
                    out.files.push(SourceFile {
                        relative: rel.to_string_lossy().into_owned(),
                        path: p,
                        size: m.len(),
                        modified_ns: m
                            .modified()?
                            .duration_since(UNIX_EPOCH)?
                            .as_nanos()
                            .try_into()?,
                        city: city.clone(),
                    });
                    *out.cities.entry(city).or_default() += 1;
                } else if ext == "blend" {
                    blends.push(p);
                }
            }
        }
        Ok(())
    }
    out.source_folders.sort();
    out.source_folders.dedup();
    ensure!(!out.source_folders.is_empty(), "No source folders selected");
    for scope in out.source_folders.clone() {
        ensure!(
            scope.starts_with(&root),
            "Selected folder must be inside --root: {}",
            scope.display()
        );
        if scope.is_dir() {
            visit(&scope, &mut out, &mut blends)?;
        } else {
            ensure!(
                scope
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("fbx")),
                "Invalid source scope"
            );
            let rel = scope.strip_prefix(&root)?;
            let city = if rel.components().count() > 1 {
                rel.components()
                    .next()
                    .unwrap()
                    .as_os_str()
                    .to_string_lossy()
                    .into_owned()
            } else {
                "(root)".into()
            };
            let m = fs::metadata(&scope)?;
            out.files.push(SourceFile {
                relative: rel.to_string_lossy().into_owned(),
                path: scope,
                size: m.len(),
                modified_ns: m
                    .modified()?
                    .duration_since(UNIX_EPOCH)?
                    .as_nanos()
                    .try_into()?,
                city: city.clone(),
            });
            *out.cities.entry(city).or_default() += 1;
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.files.retain(|f| seen.insert(f.path.clone()));
    out.cities.clear();
    for f in &out.files {
        *out.cities.entry(f.city.clone()).or_default() += 1;
    }
    out.files.sort_by(|a, b| {
        a.relative
            .to_lowercase()
            .cmp(&b.relative.to_lowercase())
            .then(a.relative.cmp(&b.relative))
    });
    let fbxs: std::collections::HashSet<_> = out
        .files
        .iter()
        .map(|f| f.path.with_extension("").to_string_lossy().to_lowercase())
        .collect();
    for p in blends {
        if !fbxs.contains(&p.with_extension("").to_string_lossy().to_lowercase()) {
            out.blend_without_fbx
                .push(p.strip_prefix(&root)?.to_string_lossy().into_owned());
        }
    }
    out.blend_without_fbx.sort();
    out.skipped_links.sort();
    Ok(out)
}
pub fn city_inventories(inv: &Inventory) -> Result<Vec<(String, Inventory)>> {
    let mut result = Vec::new();
    for city in inv.cities.keys() {
        let mut scopes = Vec::new();
        for scope in &inv.source_folders {
            if scope == &inv.root {
                if city == "(root)" {
                    scopes.extend(
                        inv.files
                            .iter()
                            .filter(|f| &f.city == city)
                            .map(|f| f.path.clone()),
                    );
                } else {
                    scopes.push(inv.root.join(city));
                }
            } else if scope
                .strip_prefix(&inv.root)?
                .components()
                .next()
                .is_some_and(|p| p.as_os_str() == std::ffi::OsStr::new(city))
            {
                scopes.push(scope.clone());
            }
        }
        result.push((city.clone(), inventory_selected(&inv.root, &scopes)?));
    }
    Ok(result)
}
pub fn digest(value: &impl Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}
pub fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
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
fn atomic_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("copy.tmp");
    {
        let mut f = File::create(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(temp, path)?;
    Ok(())
}
/// Assemble reports/caches already prepared per map. No FBX geometry is read here.
pub fn merge_prepared(
    inv: &Inventory,
    prepared: &[(String, PathBuf)],
    out: &Path,
    cache: Option<&Path>,
    emit: &mut dyn FnMut(Value),
) -> Result<Value> {
    fs::create_dir_all(out)?;
    if let Some(c) = cache {
        fs::create_dir_all(c)?;
    }
    let mut known = std::collections::HashMap::new();
    let mut errors = std::collections::HashMap::new();
    for (_, dir) in prepared {
        let s: Value = serde_json::from_reader(File::open(dir.join("measurements/summary.json"))?)?;
        ensure!(
            s["status"]
                .as_str()
                .is_some_and(|s| s.starts_with("complete")),
            "Map measurements are incomplete: {}",
            dir.display()
        );
        for (i, e) in s["files"]
            .as_array()
            .context("Missing measured file list")?
            .iter()
            .enumerate()
        {
            let source = e["source"]
                .as_str()
                .context("Measured source missing")?
                .to_owned();
            let name = e["result"].as_str().context("Report filename missing")?;
            ensure!(
                Path::new(name).components().count() == 1 && !name.contains(['/', '\\']),
                "Invalid report filename"
            );
            ensure!(
                known
                    .insert(
                        source,
                        (
                            dir.join("measurements").join(name),
                            dir.join("optimization/cache").join(format!("{i:03}.bin"))
                        )
                    )
                    .is_none(),
                "Duplicate prepared source"
            );
        }
        for e in s["errors"].as_array().context("Missing error list")? {
            errors.insert(
                e["source"]
                    .as_str()
                    .context("Error source missing")?
                    .to_owned(),
                e.clone(),
            );
        }
    }
    let mut entries = Vec::new();
    let mut file_errors = Vec::new();
    let mut counts = BTreeMap::<String, usize>::new();
    let mut all = Vec::new();
    let mut quads = Vec::new();
    for (i, f) in inv.files.iter().enumerate() {
        if let Some((report, geometry)) = known.remove(&f.relative) {
            let bytes = fs::read(report)?;
            let r: Report = serde_json::from_slice(&bytes)?;
            ensure!(
                r.source == f.relative
                    && r.source_size_bytes == f.size
                    && r.source_mtime_ns == f.modified_ns,
                "Prepared measurement is stale: {}",
                f.relative
            );
            let name = format!("{}.json", &digest(&f.relative)?[..24]);
            atomic_bytes(&out.join(&name), &bytes)?;
            if let Some(c) = cache {
                ensure!(
                    geometry.is_file(),
                    "Prepared geometry cache missing: {}; run preparation again",
                    f.relative
                );
                atomic_bytes(
                    &c.join(format!("{:03}.bin", entries.len())),
                    &fs::read(geometry)?,
                )?;
            }
            for (k, v) in &r.counts {
                *counts.entry(k.clone()).or_default() += v;
            }
            all.extend(r.measurements.iter().map(|m| m.fit.max_deviation_m));
            quads.extend(
                r.measurements
                    .iter()
                    .filter(|m| m.fit.quadrilateral_envelope)
                    .map(|m| m.fit.max_deviation_m),
            );
            entries.push(json!({"source":f.relative,"result":name,"placement_count":r.placement_count,"counts":r.counts}));
        } else if let Some(e) = errors.remove(&f.relative) {
            file_errors.push(e);
        } else {
            anyhow::bail!("Selected source is not prepared: {}", f.relative);
        }
        emit(
            json!({"phase":"merge_prepared","file":f.relative,"files_done":i+1,"files_total":inv.files.len()}),
        );
    }
    ensure!(
        known.is_empty() && errors.is_empty(),
        "Prepared map selection differs from the requested selection"
    );
    let summary = json!({"schema_version":2,"measurement_version":1,"relative_paths":true,"root":paths::relative_to(&inv.root,out),"source_folders":inv.source_scopes(),"output":".","mode":"measurement_only_no_replacement_threshold","files_total":inv.files.len(),"files_processed":inv.files.len(),"files":entries,"errors":file_errors,"counts":counts,"blend_without_fbx":inv.blend_without_fbx,"skipped_links":inv.skipped_links,"status":if file_errors.is_empty()&&inv.blend_without_fbx.is_empty()&&inv.skipped_links.is_empty(){"complete"}else{"complete_with_errors_or_uncovered_sources"},"deviation_summary_all":measurement::deviation_summary(all),"deviation_summary_quadrilateral":measurement::deviation_summary(quads)});
    atomic_json(&out.join("summary.json"), &summary)?;
    write_csv(out, summary["files"].as_array().unwrap())?;
    Ok(summary)
}
pub struct Control {
    pub start: Instant,
    pub seconds: f64,
    pub stop: Arc<AtomicBool>,
}
impl Control {
    pub fn active(&self) -> bool {
        !self.stop.load(Ordering::Relaxed) && self.start.elapsed().as_secs_f64() < self.seconds
    }
    pub fn remaining(&self) -> f64 {
        (self.seconds - self.start.elapsed().as_secs_f64()).max(0.)
    }
}
pub fn signal() -> Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    ctrlc::set_handler(move || s.store(true, Ordering::Relaxed))?;
    Ok(stop)
}
pub fn checked_scene(
    path: &Path,
    active: &(dyn Fn() -> bool + Sync),
    emit: &mut dyn FnMut(Value),
) -> Result<fbx::Scene> {
    let mut last = Instant::now() - Duration::from_secs(10);
    fbx::read_scene(path, &mut |count, pos, total| {
        ensure!(active(), "ANALYSIS_INTERRUPTED");
        if last.elapsed().as_secs_f64() >= 1. {
            emit(
                json!({"phase":"read","file":path,"geometries_found":count,"bytes_done":pos,"bytes_total":total}),
            );
            last = Instant::now();
        }
        Ok(())
    })
}
fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.into()
    }
}
pub fn write_csv(out: &Path, files: &[Value]) -> Result<()> {
    let mut all = BufWriter::new(File::create(out.join("measurements.csv.tmp"))?);
    let mut quads = BufWriter::new(File::create(out.join("quadrilaterals.csv.tmp"))?);
    let header = "source,geometry_id,model_id,name,quadrilateral_envelope,width_m,depth_m,height_m,max_deviation_m,max_deviation_pct_shortest_dimension,max_face_plane_error_m,max_corner_displacement_m,rms_vertex_surface_distance_m,max_right_angle_error_deg,footprint_box_fill_ratio,boundary_edges,nonmanifold_edges,connected_components,degenerate_faces\n";
    for w in [&mut all, &mut quads] {
        w.write_all(b"\xef\xbb\xbf")?;
        w.write_all(header.as_bytes())?;
    }
    for entry in files {
        let r: Report = serde_json::from_slice(&fs::read(
            out.join(entry["result"].as_str().unwrap()),
        )?)?;
        for m in r.measurements {
            let b = &m.fit;
            let cells = vec![
                entry["source"].as_str().unwrap().to_owned(),
                m.geometry_id.to_string(),
                m.model_id.to_string(),
                m.name,
                b.quadrilateral_envelope.to_string(),
                b.size_m[0].to_string(),
                b.size_m[1].to_string(),
                b.size_m[2].to_string(),
                b.max_deviation_m.to_string(),
                b.max_deviation_pct_shortest_dimension.to_string(),
                b.max_face_plane_error_m.to_string(),
                b.max_corner_displacement_m.to_string(),
                b.rms_vertex_surface_distance_m.to_string(),
                b.max_right_angle_error_deg.to_string(),
                b.footprint_box_fill_ratio.to_string(),
                b.boundary_edges.to_string(),
                b.nonmanifold_edges.to_string(),
                b.connected_components.to_string(),
                b.degenerate_faces.to_string(),
            ];
            let line = cells
                .iter()
                .map(|s| csv_cell(s))
                .collect::<Vec<_>>()
                .join(",")
                + "\n";
            all.write_all(line.as_bytes())?;
            if b.quadrilateral_envelope {
                quads.write_all(line.as_bytes())?;
            }
        }
    }
    all.flush()?;
    all.get_ref().sync_all()?;
    quads.flush()?;
    quads.get_ref().sync_all()?;
    drop(all);
    drop(quads);
    fs::rename(
        out.join("measurements.csv.tmp"),
        out.join("measurements.csv"),
    )?;
    fs::rename(
        out.join("quadrilaterals.csv.tmp"),
        out.join("quadrilaterals.csv"),
    )?;
    Ok(())
}
pub struct ScanOutcome {
    pub complete: bool,
    pub file_errors: usize,
    pub reused: usize,
    pub unmeasured: usize,
    pub measured: usize,
}
pub fn scan(
    inv: &Inventory,
    out: &Path,
    control: &Control,
    workers: usize,
    emit: &mut dyn FnMut(Value),
) -> Result<ScanOutcome> {
    fs::create_dir_all(out)?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()?;
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let mut counts = BTreeMap::<String, usize>::new();
    let mut deviations = Vec::new();
    let mut quad_deviations = Vec::new();
    let mut reused = 0;
    let mut complete = true;
    let mut summary = json!({"schema_version":2,"measurement_version":1,"relative_paths":true,"root":paths::relative_to(&inv.root,out),"source_folders":inv.source_scopes(),"output":".","coordinate_space":"FBX world, centimetres. Axis conversion to Unreal is NOT applied.","mode":"measurement_only_no_replacement_threshold","files_total":inv.files.len(),"blend_without_fbx":inv.blend_without_fbx,"skipped_links":inv.skipped_links,"status":"running","files":[],"errors":[]});
    for (i, f) in inv.files.iter().enumerate() {
        if !control.active() {
            complete = false;
            break;
        }
        emit(
            json!({"phase":"read","file":f.relative,"files_done":i,"files_total":inv.files.len(),"objects_done":0,"objects_total":null,"bytes_done":0,"bytes_total":f.size,"city":f.city}),
        );
        let name = format!("{}.json", &digest(&f.relative)?[..24]);
        let path = out.join(&name);
        let cached = if path.exists() {
            serde_json::from_slice::<Report>(&fs::read(&path)?)
                .ok()
                .filter(|r| {
                    r.schema_version == 2
                        && r.measurement_version == 1
                        && r.source_size_bytes == f.size
                        && r.source_mtime_ns == f.modified_ns
                        && r.source == f.relative
                })
        } else {
            None
        };
        let was_cached = cached.is_some();
        let result = if let Some(r) = cached {
            reused += 1;
            Ok(r)
        } else {
            let active = || control.active();
            let scene = checked_scene(&f.path, &active, &mut |mut e| {
                e["file"] = json!(f.relative);
                e["city"] = json!(f.city);
                e["files_done"] = json!(i);
                e["files_total"] = json!(inv.files.len());
                emit(e);
            });
            scene.and_then(|scene| {
                measurement::scan_scene(&f.path, scene, &active, &pool, &mut |mut e| {
                    e["file"] = json!(f.relative);
                    e["city"] = json!(f.city);
                    e["files_done"] = json!(i);
                    e["files_total"] = json!(inv.files.len());
                    emit(e);
                })
            })
        };
        match result {
            Ok(mut r) => {
                let m = fs::metadata(&f.path)?;
                ensure!(
                    m.len() == f.size
                        && m.modified()?.duration_since(UNIX_EPOCH)?.as_nanos()
                            == f.modified_ns as u128,
                    "Source changed while measuring: {}",
                    f.relative
                );
                if !was_cached {
                    r.source.clone_from(&f.relative);
                    atomic_json(&path, &r)?;
                }
                for (k, v) in &r.counts {
                    *counts.entry(k.clone()).or_default() += v;
                }
                deviations.extend(r.measurements.iter().map(|m| m.fit.max_deviation_m));
                quad_deviations.extend(
                    r.measurements
                        .iter()
                        .filter(|m| m.fit.quadrilateral_envelope)
                        .map(|m| m.fit.max_deviation_m),
                );
                entries.push(json!({"source":f.relative,"result":name,"placement_count":r.placement_count,"counts":r.counts}));
            }
            Err(e) => {
                if !control.active() {
                    complete = false;
                    break;
                }
                errors.push(json!({"source":f.relative,"error":format!("{e:#}")}));
                emit(json!({"phase":"file_error","file":f.relative,"error":format!("{e:#}")}));
            }
        }
        summary["files"] = json!(entries);
        summary["errors"] = json!(errors);
        summary["files_processed"] = json!(i + 1);
        summary["counts"] = json!(counts);
        atomic_json(&out.join("summary.json"), &summary)?;
        emit(
            json!({"phase":"measured_file","file":f.relative,"city":f.city,"files_done":i+1,"files_total":inv.files.len(),"measured":counts.get("measured").copied().unwrap_or(0),"unmeasured":counts.get("unmeasured").copied().unwrap_or(0),"file_errors":errors.len(),"reused_files":reused}),
        );
    }
    summary["files"] = json!(entries);
    summary["errors"] = json!(errors);
    summary["files_processed"] = json!(entries.len() + errors.len());
    summary["counts"] = json!(counts);
    summary["deviation_summary_all"] = measurement::deviation_summary(deviations);
    summary["deviation_summary_quadrilateral"] = measurement::deviation_summary(quad_deviations);
    summary["status"] = json!(if !complete {
        "partial_budget_or_interrupt"
    } else if errors.is_empty() && inv.blend_without_fbx.is_empty() && inv.skipped_links.is_empty()
    {
        "complete"
    } else {
        "complete_with_errors_or_uncovered_sources"
    });
    atomic_json(&out.join("summary.json"), &summary)?;
    emit(
        json!({"phase":"measurement_reports","files_done":entries.len()+errors.len(),"files_total":inv.files.len(),"file_errors":errors.len()}),
    );
    write_csv(out, &entries)?;
    Ok(ScanOutcome {
        complete,
        file_errors: errors.len(),
        reused,
        unmeasured: counts.get("unmeasured").copied().unwrap_or(0),
        measured: counts.get("measured").copied().unwrap_or(0),
    })
}
