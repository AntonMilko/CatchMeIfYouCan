//! Count existing similarity proposals only for buildings kept by the full exporter.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};
#[derive(Deserialize, Hash, Eq, PartialEq)]
struct Source {
    source: String,
    geometry_id: i64,
    model_id: i64,
}
#[derive(Deserialize)]
struct Group {
    shape_id: usize,
    placements: Vec<Source>,
}
fn lines(path: &Path) -> Result<impl Iterator<Item = Result<String>>> {
    Ok(BufReader::new(File::open(path)?)
        .lines()
        .map(|x| x.map_err(Into::into)))
}
fn run() -> Result<()> {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let analysis = project.join("Saved/BuildingDedupRust/saint_petersburg_3m_v2");
    let exported = project.join("Saved/CityImport/SPB_Full_export");
    let mut kept = HashSet::new();
    let mut primitives = HashSet::new();
    for line in lines(&exported.join("instance_sources.jsonl"))? {
        let v: Value = serde_json::from_str(&line?)?;
        let mesh = v["mesh"].as_str().context("Mesh missing")?;
        if !mesh.starts_with("shape_") {
            primitives.insert(mesh.to_owned());
        }
        kept.insert(serde_json::from_value::<Source>(v)?);
    }
    let mut kept_shapes = HashSet::new();
    for line in lines(&analysis.join("exact_groups.jsonl"))? {
        let g: Group = serde_json::from_str(&line?)?;
        if g.placements.iter().any(|p| kept.contains(p)) {
            kept_shapes.insert(g.shape_id);
        }
    }
    let mut counts: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
    for line in lines(&analysis.join("proposal_groups.csv"))?.skip(1) {
        let line = line?;
        let v: Vec<_> = line.split(',').collect();
        ensure!(v.len() == 3, "Invalid proposal CSV");
        if kept_shapes.contains(&v[1].parse()?) {
            counts.entry(v[0].into()).or_default().insert(v[2].parse()?);
        }
    }
    let baseline: Value =
        serde_json::from_reader(BufReader::new(File::open(exported.join("summary.json"))?))?;
    ensure!(
        counts.get("0.02").context("2% scenario missing")?.len() + primitives.len()
            == baseline["mesh_assets"].as_u64().unwrap() as usize,
        "Counts disagree with actual full export"
    );
    let scenarios:Vec<_>=counts.into_iter().map(|(error,shapes)|json!({"normalized_error":error.parse::<f64>().unwrap(),"building_meshes":shapes.len(),"primitive_meshes":primitives.len(),"total_meshes":shapes.len()+primitives.len(),"physical_error_cap_m":3})).collect();
    let report = json!({"physical_buildings":kept.len(),"based_on":"full export after cross-tile physical duplicate removal","scenarios":scenarios,"note":"Existing bounded candidate search; no new shape comparisons. Approximate fits require visual review."});
    std::fs::write(
        exported.join("tolerance_comparison.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
