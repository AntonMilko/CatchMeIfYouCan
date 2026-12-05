//! Native Rust FBX fixtures. Tests do not need Blender, Python or network access.
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Node {
    name: &'static str,
    props: Vec<Vec<u8>>,
    children: Vec<Node>,
}
fn text(s: &str) -> Vec<u8> {
    let mut v = vec![b'S'];
    v.extend((s.len() as u32).to_le_bytes());
    v.extend(s.as_bytes());
    v
}
fn integer(n: i64) -> Vec<u8> {
    let mut v = vec![b'L'];
    v.extend(n.to_le_bytes());
    v
}
fn array(kind: u8, bytes: Vec<u8>, count: usize) -> Vec<u8> {
    use flate2::{Compression, write::ZlibEncoder};
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&bytes).unwrap();
    let compressed = encoder.finish().unwrap();
    let mut v = vec![kind];
    v.extend((count as u32).to_le_bytes());
    v.extend(1u32.to_le_bytes());
    v.extend((compressed.len() as u32).to_le_bytes());
    v.extend(compressed);
    v
}
fn serialize(node: &Node, offset: usize, wide: bool) -> Vec<u8> {
    let header = if wide { 25 } else { 13 };
    let props: Vec<u8> = node.props.iter().flatten().copied().collect();
    let mut children = Vec::new();
    for child in &node.children {
        let position = offset + header + node.name.len() + props.len() + children.len();
        children.extend(serialize(child, position, wide));
    }
    if !node.children.is_empty() {
        children.extend(vec![0; header]);
    }
    let end = offset + header + node.name.len() + props.len() + children.len();
    let mut out = Vec::new();
    for n in [end, node.props.len(), props.len()] {
        if wide {
            out.extend((n as u64).to_le_bytes())
        } else {
            out.extend((n as u32).to_le_bytes())
        }
    }
    out.push(node.name.len() as u8);
    out.extend(node.name.as_bytes());
    out.extend(props);
    out.extend(children);
    out
}
fn fixture(path: &Path, perturb: f64, wide: bool) {
    let outline = [
        [-100., -50.],
        [100., -50.],
        [100., 0.],
        [-50., 0.],
        [-50., 50.],
        [-100., 50.],
    ];
    let mut vertices: Vec<[f64; 3]> = [0., 100.]
        .iter()
        .flat_map(|&z| outline.iter().map(move |p| [p[0], p[1], z]))
        .collect();
    vertices[8][0] -= perturb;
    let mut faces = vec![
        (0..6).rev().collect::<Vec<i32>>(),
        (6..12).collect::<Vec<i32>>(),
    ];
    for i in 0..6 {
        faces.push(vec![i, (i + 1) % 6, (i + 1) % 6 + 6, i + 6]);
    }
    let flat: Vec<i32> = faces
        .iter()
        .flat_map(|f| {
            f.iter()
                .enumerate()
                .map(|(i, &v)| if i == f.len() - 1 { -v - 1 } else { v })
        })
        .collect();
    let nodes = Node {
        name: "Objects",
        props: vec![],
        children: vec![Node {
            name: "Geometry",
            props: vec![integer(10), text("test\0\u{1}Geometry"), text("Mesh")],
            children: vec![
                Node {
                    name: "Vertices",
                    props: vec![array(
                        b'd',
                        vertices
                            .iter()
                            .flatten()
                            .flat_map(|f| f.to_le_bytes())
                            .collect(),
                        vertices.len() * 3,
                    )],
                    children: vec![],
                },
                Node {
                    name: "PolygonVertexIndex",
                    props: vec![array(
                        b'i',
                        flat.iter().flat_map(|i| i.to_le_bytes()).collect(),
                        flat.len(),
                    )],
                    children: vec![],
                },
            ],
        }],
    };
    let mut data = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    data.extend(if wide { 7500u32 } else { 7400u32 }.to_le_bytes());
    data.extend(serialize(&nodes, 27, wide));
    data.extend(vec![0; if wide { 25 } else { 13 }]);
    fs::write(path, data).unwrap();
}
#[test]
fn native_fbx_cache_checkpoint_and_resume() {
    let temp = std::env::temp_dir();
    let root = temp.join(format!(
        "building-dedup-rust-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let assets = root.join("assets");
    let scan = root.join("scan");
    let work = root.join("work");
    fs::create_dir_all(&assets).unwrap();
    fs::create_dir_all(&scan).unwrap();
    let mut entries = Vec::new();
    for i in 0..4 {
        let path = assets.join(format!("{i}.fbx"));
        fixture(&path, if i == 3 { 0. } else { i as f64 * 0.2 }, i % 2 == 1);
        let metadata = fs::metadata(&path).unwrap();
        let report = json!({"source":path,"source_size_bytes":metadata.len(),"source_mtime_ns":metadata.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64,
            "settings":{"UnitScaleFactor":[1.]},"measurements":[{"geometry_id":10,"model_id":20,"name":"fixture","source_vertex_count":12,"quadrilateral_envelope":false,"max_deviation_m":0.5,
            "center_fbx_world_cm":[0.,0.,50.],"axes_fbx_world_columns":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],"model_world_matrix_source_units":[[1.,0.,0.,0.],[0.,1.,0.,0.],[0.,0.,1.,0.],[0.,0.,0.,1.]],
            "approx_face_coverage":[1.,1.,1.,1.,1.,1.],"nonmanifold_edges":0,"connected_components":1,"degenerate_faces":0}],"unmeasured":[]});
        fs::write(
            scan.join(format!("{i}.json")),
            serde_json::to_vec(&report).unwrap(),
        )
        .unwrap();
        entries.push(json!({"source":format!("{i}.fbx"),"result":format!("{i}.json")}));
    }
    fs::write(
        scan.join("summary.json"),
        serde_json::to_vec(&json!({"status":"complete","root":assets,"files":entries,"errors":[]}))
            .unwrap(),
    )
    .unwrap();
    let binary = env!("CARGO_BIN_EXE_building-dedup");
    let launch = |limit: &str| {
        Command::new(binary)
            .arg("--scan")
            .arg(&scan)
            .arg("--work")
            .arg(&work)
            .args([
                "--neighbors",
                "2",
                "--samples",
                "16",
                "--workers",
                "2",
                "--seconds",
                "30",
                "--max-pairs",
                limit,
            ])
            .output()
            .unwrap()
    };
    let first = launch("1");
    assert!(
        first.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    let a: serde_json::Value =
        serde_json::from_slice(&fs::read(work.join("summary.json")).unwrap()).unwrap();
    assert_eq!(a["pairs_checked"], 1);
    assert_eq!(a["numerical_exact_unique_meshes"], 3);
    assert_eq!(a["remaining_mesh_placements"], 4);
    // Simulate an interrupted append after the committed checkpoint.
    OpenOptions::new()
        .append(true)
        .open(work.join("near_pairs.jsonl"))
        .unwrap()
        .write_all(b"{unfinished-crash-tail")
        .unwrap();
    let second = launch("100");
    assert!(
        second.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&second.stdout),
        String::from_utf8_lossy(&second.stderr)
    );
    let b: serde_json::Value =
        serde_json::from_slice(&fs::read(work.join("summary.json")).unwrap()).unwrap();
    assert_eq!(b["pairs_checked"], 3);
    assert_eq!(b["status"], "complete_bounded_candidate_search");
    assert_eq!(b["remaining_mesh_placements"], 4);
    assert_eq!(b["physical_bounding_dimensions_used"], false);
    assert!(String::from_utf8_lossy(&second.stdout).contains("Cached extraction reused"));
    let interrupted = Command::new(binary)
        .arg("--scan")
        .arg(&scan)
        .arg("--work")
        .arg(&work)
        .args([
            "--neighbors",
            "2",
            "--samples",
            "16",
            "--workers",
            "2",
            "--seconds",
            "0.000001",
        ])
        .output()
        .unwrap();
    assert!(
        interrupted.status.success(),
        "{}",
        String::from_utf8_lossy(&interrupted.stderr)
    );
    let partial: serde_json::Value =
        serde_json::from_slice(&fs::read(work.join("summary.json")).unwrap()).unwrap();
    assert_eq!(partial["status"], "partial_extraction");
    let restored = launch("100");
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let c: serde_json::Value =
        serde_json::from_slice(&fs::read(work.join("summary.json")).unwrap()).unwrap();
    assert_eq!(c["pairs_checked"], 3);
    assert_eq!(c["status"], "complete_bounded_candidate_search");
    // Verify the precise owned temporary directory before recursive cleanup.
    assert_eq!(
        root.parent().unwrap().canonicalize().unwrap(),
        temp.canonicalize().unwrap()
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("building-dedup-rust-test-")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn optimizer_modular_instances_preserve_shape_and_trs() {
    let temp = std::env::temp_dir();
    let root = temp.join(format!(
        "building-optimizer-rust-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let assets = root.join("assets");
    let scan = root.join("scan");
    let work = root.join("work");
    fs::create_dir_all(&assets).unwrap();
    fs::create_dir_all(&scan).unwrap();
    let mut entries = Vec::new();
    for i in 0..2 {
        let path = assets.join(format!("{i}.fbx"));
        fixture(&path, 0., i == 1);
        let metadata = fs::metadata(&path).unwrap();
        let report = json!({"source":path,"source_size_bytes":metadata.len(),"source_mtime_ns":metadata.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64,"settings":{"UnitScaleFactor":[1.]},"measurements":[{"geometry_id":10,"model_id":20,"name":"L-shaped building with 12 vertices","source_vertex_count":12,"quadrilateral_envelope":false,"max_deviation_m":0.5,"center_fbx_world_cm":[0.,0.,50.],"axes_fbx_world_columns":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],"model_world_matrix_source_units":[[1.,0.,0.,0.],[0.,1.,0.,0.],[0.,0.,1.,0.],[0.,0.,0.,1.]],"approx_face_coverage":[1.,1.,1.,1.,1.,1.],"nonmanifold_edges":0,"connected_components":1,"degenerate_faces":0}],"unmeasured":[]});
        fs::write(
            scan.join(format!("{i}.json")),
            serde_json::to_vec(&report).unwrap(),
        )
        .unwrap();
        entries.push(json!({"source":format!("{i}.fbx"),"result":format!("{i}.json")}));
    }
    fs::write(
        scan.join("summary.json"),
        serde_json::to_vec(&json!({"status":"complete","root":assets,"files":entries,"errors":[]}))
            .unwrap(),
    )
    .unwrap();
    let binary = env!("CARGO_BIN_EXE_city-optimize");
    for _ in 0..2 {
        let result = Command::new(binary)
            .arg("--scan")
            .arg(&scan)
            .arg("--work")
            .arg(&work)
            .args(["--workers", "2", "--samples", "16", "--seconds", "30"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        let summary: serde_json::Value =
            serde_json::from_slice(&fs::read(work.join("summary.json")).unwrap()).unwrap();
        assert_eq!(summary["represented_source_objects"], 2);
        assert_eq!(summary["primitive_buildings"], 2);
        assert_eq!(summary["primitive_mesh_instances"], 4);
        assert_eq!(summary["unique_primitive_templates_used"], 1);
        assert_eq!(summary["remaining_mesh_placements"], 0);
    }
    let rows: Vec<serde_json::Value> =
        String::from_utf8(fs::read(work.join("primitive_instances.jsonl")).unwrap())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
    let mut area = 0.;
    for row in rows {
        let m: Vec<Vec<f64>> =
            serde_json::from_value(row["unit_template_to_fbx_world_cm"].clone()).unwrap();
        for a in 0..3 {
            for b in a + 1..3 {
                assert!(
                    (0..3).map(|r| m[r][a] * m[r][b]).sum::<f64>().abs() < 1e-7,
                    "Shear introduced"
                );
            }
        }
        let x = [m[0][0], m[1][0], m[2][0]];
        let y = [m[0][1], m[1][1], m[2][1]];
        area += building_dedup::geometry::length(building_dedup::geometry::cross(x, y));
    }
    assert!(
        (area - 25000.).abs() < 0.01,
        "Footprint area changed: {area}"
    );
    assert_eq!(
        root.parent().unwrap().canonicalize().unwrap(),
        temp.canonicalize().unwrap()
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("building-optimizer-rust-test-")
    );
    fs::remove_dir_all(root).unwrap();
}
