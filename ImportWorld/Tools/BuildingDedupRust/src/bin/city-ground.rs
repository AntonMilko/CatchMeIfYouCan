//! Extract only the original georeferenced raster surface meshes, read-only.
use anyhow::{Context, Result, ensure};
use building_dedup::fbx;
use serde_json::{Value, json};
use std::{fs::File, path::PathBuf};
fn run() -> Result<()> {
    if std::env::args().any(|a| a == "--help") {
        println!(
            "city-ground [MEASUREMENTS_DIR CITY_STATISTICS_JSON OUTPUT_JSON [SOURCE_ROOT]]\nExtract original raster ground from ImportWorld/ArtSource by default."
        );
        return Ok(());
    }
    let root = building_dedup::paths::world_root();
    let args = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let default_source = root.join("ArtSource");
    let (scan, statistics, output, source_root) = match args.as_slice() {
        [] => (
            root.join("Results/BoxScanner/20261203_200347_688090"),
            root.join("Results/CityImport/SPB_Full_import/summary.json"),
            root.join("Results/CityTerrain/ground_surfaces.json"),
            &default_source,
        ),
        [scan, statistics, output] => (scan.clone(), statistics.clone(), output.clone(), &default_source),
        [scan, statistics, output, source] => (scan.clone(), statistics.clone(), output.clone(), source),
        _ => anyhow::bail!("Expected measurements, statistics and output paths, and optional source root"),
    };
    let summary: Value = serde_json::from_slice(&std::fs::read(scan.join("summary.json"))?)?;
    let full: Value = serde_json::from_slice(&std::fs::read(statistics)?)?;
    let files = summary["files"]
        .as_array()
        .context("Missing measurements")?;
    let sources = full["source_order"]
        .as_array()
        .context("Missing registration order")?;
    let offsets = full["registration"]["offsets_fbx_cm"]
        .as_array()
        .context("Missing registration offsets")?;
    ensure!(
        sources.len() == offsets.len(),
        "Registration offsets do not match sources"
    );
    let mut grounds = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        let e = files
            .iter()
            .find(|e| &e["source"] == source)
            .context("Missing source report")?;
        let report: Value = serde_json::from_slice(&std::fs::read(
            scan.join(e["result"].as_str().context("Missing report filename")?),
        )?)?;
        let m = report["measurements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| {
                m["name"]
                    .as_str()
                    .unwrap()
                    .to_uppercase()
                    .starts_with("EXPORT_OSM_MAPNIK")
            })
            .context("Missing FBX raster surface measurement")?;
        let geo = fbx::read_for_analysis(&source_root.join(e["source"].as_str().unwrap()))?;
        let g = &geo[&m["geometry_id"].as_i64().unwrap()];
        let matrix = &m["model_world_matrix_source_units"];
        let unit = report["settings"]["UnitScaleFactor"][0]
            .as_f64()
            .unwrap_or(1.);
        let offset = &offsets[i];
        let vertices: Vec<[f64; 3]> = g
            .vertices
            .iter()
            .map(|p| {
                let v: [f64; 3] = std::array::from_fn(|r| {
                    ((0..3)
                        .map(|c| matrix[r][c].as_f64().unwrap() * p[c])
                        .sum::<f64>()
                        + matrix[r][3].as_f64().unwrap())
                        * unit
                });
                [
                    (v[0] + offset[0].as_f64().unwrap()) / 100.,
                    (-v[2] - offset[2].as_f64().unwrap()) / 100.,
                    v[1] / 100.,
                ]
            })
            .collect();
        println!(
            "ground {}/{}: {} vertices",
            i + 1,
            sources.len(),
            vertices.len()
        );
        grounds.push(json!({"source":e["source"],"vertices_ue_m":vertices}));
    }
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    serde_json::to_writer(std::io::BufWriter::new(File::create(output)?), &grounds)?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
