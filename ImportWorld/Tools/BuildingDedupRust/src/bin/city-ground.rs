//! Extract only the original georeferenced raster surface meshes, read-only.
use anyhow::Result;
use building_dedup::fbx;
use serde_json::{Value, json};
use std::{fs::File, io::BufReader};
fn run() -> Result<()> {
    if std::env::args().any(|a| a == "--help") {
        println!(
            "city-ground\nExtract original raster ground from ImportWorld/ArtSource using Results/BoxScanner reports; write Results/CityTerrain/ground_surfaces.json."
        );
        return Ok(());
    }
    let root = building_dedup::paths::world_root();
    let scan = root.join("Results/BoxScanner/20261203_200347_688090");
    let summary: Value =
        serde_json::from_reader(BufReader::new(File::open(scan.join("summary.json"))?))?;
    let full: Value = serde_json::from_reader(BufReader::new(File::open(
        root.join("Results/CityImport/SPB_Full_import/summary.json"),
    )?))?;
    let mut grounds = Vec::new();
    for (i, e) in summary["files"].as_array().unwrap().iter().enumerate() {
        let report: Value = serde_json::from_reader(BufReader::new(File::open(
            scan.join(e["result"].as_str().unwrap()),
        )?))?;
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
            .unwrap();
        let geo = fbx::read(&root.join("ArtSource").join(e["source"].as_str().unwrap()))?;
        let g = &geo[&m["geometry_id"].as_i64().unwrap()];
        let matrix = &m["model_world_matrix_source_units"];
        let unit = report["settings"]["UnitScaleFactor"][0]
            .as_f64()
            .unwrap_or(1.);
        let offset = &full["registration"]["offsets_fbx_cm"][i];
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
        println!("ground {}/18: {} vertices", i + 1, vertices.len());
        grounds.push(json!({"source":e["source"],"vertices_ue_m":vertices}));
    }
    std::fs::create_dir_all(root.join("Results/CityTerrain"))?;
    serde_json::to_writer(
        File::create(root.join("Results/CityTerrain/ground_surfaces.json"))?,
        &grounds,
    )?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
