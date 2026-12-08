//! Real FBX fixtures and real native executables. No production city is scanned.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "city-analysis-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let base = std::env::temp_dir().canonicalize().unwrap();
        let target = self.0.canonicalize().unwrap();
        assert_eq!(target.parent().unwrap(), base);
        assert!(
            target
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("city-analysis-test-")
        );
        fs::remove_dir_all(&target).unwrap();
    }
}
struct Node {
    n: &'static str,
    p: Vec<Vec<u8>>,
    c: Vec<Node>,
}
fn text(s: &str) -> Vec<u8> {
    let mut v = vec![b'S'];
    v.extend((s.len() as u32).to_le_bytes());
    v.extend(s.as_bytes());
    v
}
fn int(n: i64) -> Vec<u8> {
    let mut v = vec![b'L'];
    v.extend(n.to_le_bytes());
    v
}
fn double(n: f64) -> Vec<u8> {
    let mut v = vec![b'D'];
    v.extend(n.to_le_bytes());
    v
}
fn array(kind: u8, raw: Vec<u8>, count: usize, compressed: bool) -> Vec<u8> {
    let data = if compressed {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&raw).unwrap();
        z.finish().unwrap()
    } else {
        raw
    };
    let mut v = vec![kind];
    v.extend((count as u32).to_le_bytes());
    v.extend((compressed as u32).to_le_bytes());
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(data);
    v
}
fn node(n: &'static str, p: Vec<Vec<u8>>, c: Vec<Node>) -> Node {
    Node { n, p, c }
}
fn property(n: &str, v: &[f64]) -> Node {
    let mut p = vec![text(n), text(""), text(""), text("")];
    p.extend(v.iter().copied().map(double));
    node("P", p, vec![])
}
fn encode(n: &Node, offset: usize, wide: bool) -> Vec<u8> {
    let h = if wide { 25 } else { 13 };
    let props: Vec<_> = n.p.iter().flatten().copied().collect();
    let mut children = Vec::new();
    for c in &n.c {
        children.extend(encode(
            c,
            offset + h + n.n.len() + props.len() + children.len(),
            wide,
        ));
    }
    if !n.c.is_empty() {
        children.extend(vec![0; h]);
    }
    let mut out = Vec::new();
    for v in [
        offset + h + n.n.len() + props.len() + children.len(),
        n.p.len(),
        props.len(),
    ] {
        if wide {
            out.extend((v as u64).to_le_bytes())
        } else {
            out.extend((v as u32).to_le_bytes())
        }
    }
    out.push(n.n.len() as u8);
    out.extend(n.n.as_bytes());
    out.extend(props);
    out.extend(children);
    out
}
fn fixture(path: &Path, deform: f64, wide: bool, angle: f64, scale: f64, bad_pivot: bool) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut vertices = vec![
        [0_f64, 0., 0.],
        [20., 0., 0.],
        [20., 10., 0.],
        [0., 10., 0.],
        [0., 0., 8.],
        [20., 0., 8.],
        [20., 10., 8.],
        [0., 10., 8.],
    ];
    if deform > 0. {
        vertices[6][0] += deform;
        vertices[6][2] += 4.;
    }
    let faces = [
        vec![3_i32, 2, 1, 0],
        vec![4, 5, 6, 7],
        vec![0, 1, 5, 4],
        vec![1, 2, 6, 5],
        vec![2, 3, 7, 6],
        vec![3, 0, 4, 7],
    ];
    let flat: Vec<_> = faces
        .iter()
        .flat_map(|f| {
            f.iter()
                .enumerate()
                .map(|(i, &v)| if i + 1 == f.len() { -v - 1 } else { v })
        })
        .collect();
    let mut model = vec![
        property("Lcl Translation", &[1000., 2000., 3.]),
        property("Lcl Rotation", &[0., 0., angle]),
        property("Lcl Scaling", &[scale; 3]),
    ];
    if bad_pivot {
        model.push(property("RotationPivot", &[1., 0., 0.]));
    }
    let roots = vec![
        node(
            "GlobalSettings",
            vec![],
            vec![node(
                "Properties70",
                vec![],
                vec![
                    property("UnitScaleFactor", &[100.]),
                    property("UpAxis", &[2.]),
                    property("UpAxisSign", &[1.]),
                ],
            )],
        ),
        node(
            "Objects",
            vec![],
            vec![
                node(
                    "Geometry",
                    vec![int(10), text("building\0\u{1}Geometry"), text("Mesh")],
                    vec![
                        node(
                            "Vertices",
                            vec![array(
                                b'd',
                                vertices
                                    .iter()
                                    .flatten()
                                    .flat_map(|x| x.to_le_bytes())
                                    .collect(),
                                vertices.len() * 3,
                                wide,
                            )],
                            vec![],
                        ),
                        node(
                            "PolygonVertexIndex",
                            vec![array(
                                b'i',
                                flat.iter().flat_map(|x| x.to_le_bytes()).collect(),
                                flat.len(),
                                true,
                            )],
                            vec![],
                        ),
                    ],
                ),
                node(
                    "Model",
                    vec![
                        int(9_007_199_254_740_993),
                        text("building\0\u{1}Model"),
                        text("Mesh"),
                    ],
                    vec![node("Properties70", vec![], model)],
                ),
            ],
        ),
        node(
            "Connections",
            vec![],
            vec![
                node(
                    "C",
                    vec![text("OO"), int(10), int(9_007_199_254_740_993)],
                    vec![],
                ),
                node(
                    "C",
                    vec![text("OO"), int(9_007_199_254_740_993), int(0)],
                    vec![],
                ),
            ],
        ),
    ];
    let mut data = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    data.extend((if wide { 7500_u32 } else { 7400_u32 }).to_le_bytes());
    for n in roots {
        data.extend(encode(&n, data.len(), wide));
    }
    data.extend(vec![0; if wide { 25 } else { 13 }]);
    fs::write(path, data).unwrap();
}
fn launch(root: &Path, out: &Path, extra: &[&str]) -> Output {
    let mut selected = vec!["--all"];
    selected.extend(extra);
    launch_selected(root, out, &selected)
}
fn launch_selected(root: &Path, out: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_city-analyze"))
        .args(["--root"])
        .arg(root)
        .arg("--output")
        .arg(out)
        .arg("--optimizer")
        .arg(env!("CARGO_BIN_EXE_city-optimize"))
        .args([
            "--seconds",
            "30",
            "--workers",
            "2",
            "--neighbors",
            "2",
            "--samples",
            "16",
            "--allow-sleep",
        ])
        .args(extra)
        .output()
        .unwrap()
}
fn json_file(p: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}
fn dir(out: &Path) -> PathBuf {
    PathBuf::from(
        json_file(out.join("latest-run.json"))["run_directory"]
            .as_str()
            .unwrap(),
    )
}
fn ok(o: &Output, c: i32) {
    assert_eq!(
        o.status.code(),
        Some(c),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
}
fn hashes(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(hashes(&p));
        } else {
            out.push((p.clone(), Sha256::digest(fs::read(&p).unwrap()).to_vec()));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn recursive_native_measurement_errors_resume_and_source_immutability() {
    let t = Temp::new();
    let root = t.0.join("исходники с пробелами");
    let output = t.0.join("результаты");
    fixture(
        &root.join("Город А/nested/box.fbx"),
        0.,
        false,
        0.,
        1.,
        false,
    );
    fixture(&root.join("Город Б/rotated.FBX"), 0., true, 37., 2., false);
    fixture(&root.join("Город Б/pivot.fbx"), 0., false, 0., 1., true);
    fs::write(root.join("Город Б/bad.fbx"), b"not an FBX").unwrap();
    fs::write(root.join("Город Б/uncovered.blend"), b"uncovered input").unwrap();
    let before = hashes(&root);
    let plan = launch(&root, &output, &["--plan"]);
    ok(&plan, 0);
    assert!(!output.exists());
    let p: Value = serde_json::from_slice(&plan.stdout).unwrap();
    assert_eq!(p["fbx_total"], 4);
    assert_eq!(p["cities"]["Город Б"], 3);
    let stopped = launch(
        &root,
        &output,
        &["--seconds", "0.000000001", "--measurements-only"],
    );
    ok(&stopped, 2);
    let run = dir(&output);
    assert_eq!(
        json_file(run.join("summary.json"))["status"],
        "partial_preparation"
    );
    let measured = launch(&root, &output, &["--measurements-only"]);
    ok(&measured, 3);
    let summary = json_file(run.join("measurements/summary.json"));
    assert_eq!(summary["files_processed"], 4);
    assert_eq!(summary["files"].as_array().unwrap().len(), 3);
    assert_eq!(summary["errors"].as_array().unwrap().len(), 1);
    assert_eq!(summary["blend_without_fbx"].as_array().unwrap().len(), 1);
    assert_eq!(summary["counts"]["measured"], 2);
    assert_eq!(summary["counts"]["unmeasured"], 1);
    let entry = summary["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["source"].as_str().unwrap().contains("box.fbx"))
        .unwrap();
    let report = json_file(
        run.join("measurements")
            .join(entry["result"].as_str().unwrap()),
    );
    let b = &report["measurements"][0];
    assert_eq!(b["model_id"].as_i64(), Some(9_007_199_254_740_993));
    let wanted = [101000., 200500., 700.];
    for (i, v) in wanted.into_iter().enumerate() {
        assert!((b["center_fbx_world_cm"][i].as_f64().unwrap() - v).abs() < 1e-7);
    }
    assert!(b["max_deviation_m"].as_f64().unwrap() < 1e-7);
    assert_eq!(b["replacement_approved"], false);
    let csv = fs::read_to_string(run.join("measurements/measurements.csv")).unwrap();
    assert_eq!(csv.lines().count(), 3);
    assert!(csv.contains("Город"));
    let complete = launch(&root, &output, &[]);
    ok(&complete, 3);
    let preparation = dir(&output);
    let prep = json_file(preparation.join("summary.json"));
    assert_eq!(prep["status"], "prepared_with_source_errors");
    assert_eq!(prep["matching_started"], false);
    assert!(
        !preparation
            .join("optimization/candidate_pairs.bin")
            .exists()
    );
    let complete = launch(&root, &output, &["--cross-map"]);
    ok(&complete, 3);
    let run = dir(&output);
    let final_summary = json_file(run.join("summary.json"));
    assert_eq!(final_summary["status"], "complete_with_source_errors");
    assert_eq!(final_summary["fbx_geometry_read"], false);
    assert_eq!(
        final_summary["optimization"]["source_file_errors"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(final_summary["optimization"]["unresolved_or_unmeasured"], 1);
    assert_eq!(
        json_file(preparation.join("measurement_stage.json"))["reused_files"],
        3
    );
    let resumed = launch(&root, &output, &["--cross-map"]);
    ok(&resumed, 3);
    assert_eq!(hashes(&root), before);
    assert!(
        json_file(run.join("progress.json"))["cities"]["Город А"]["measured_files"]
            .as_u64()
            .unwrap()
            > 0
    );
}
#[test]
fn global_cross_city_reuse_and_comparison_checkpoint() {
    let t = Temp::new();
    let root = t.0.join("input");
    let output = t.0.join("output");
    fixture(&root.join("A/a.fbx"), 7., false, 0., 1., false);
    fixture(&root.join("B/deep/duplicate.fbx"), 7., true, 37., 2., false);
    fixture(&root.join("A/b.fbx"), 8., true, 0., 1., false);
    fixture(&root.join("B/c.fbx"), 9., false, 0., 1., false);
    let missing = launch(&root, &output, &["--cross-map"]);
    ok(&missing, 1);
    assert!(!output.exists());
    ok(&launch(&root, &output, &[]), 0);
    let preparation = dir(&output);
    let prep = json_file(preparation.join("summary.json"));
    assert_eq!(prep["status"], "prepared");
    assert_eq!(prep["matching_started"], false);
    assert_eq!(prep["per_map_unique_meshes_sum"], 4);
    for m in prep["maps"].as_array().unwrap() {
        let d = Path::new(m["directory"].as_str().unwrap());
        assert!(!d.join("optimization/candidate_pairs.bin").exists());
        assert_eq!(
            json_file(d.join("optimization/summary.json"))["pairs_checked"],
            0
        );
    }
    let first = launch(&root, &output, &["--cross-map", "--max-pairs", "1"]);
    ok(&first, 2);
    let run = dir(&output);
    let a = json_file(run.join("optimization/summary.json"));
    assert_eq!(a["remaining_mesh_placements"], 4);
    assert_eq!(a["scale_equivalent_unique_meshes"], 3);
    assert_eq!(a["pairs_checked"], 1);
    assert!(a["candidate_pairs"].as_u64().unwrap() > 1);
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(run.join("optimization/near_pairs.jsonl"))
        .unwrap();
    f.write_all(b"{unfinished tail").unwrap();
    drop(f);
    let second = launch(&root, &output, &["--cross-map"]);
    ok(&second, 0);
    let b = json_file(run.join("optimization/summary.json"));
    assert_eq!(b["status"], "complete_bounded_candidate_search");
    assert_eq!(b["pairs_checked"], b["candidate_pairs"]);
    assert_eq!(
        json_file(run.join("summary.json"))["fbx_geometry_read"],
        false
    );
    assert!(
        fs::read_to_string(run.join("console.log"))
            .unwrap()
            .contains("Cached extraction reused")
    );
    // Adding a file uses a different run, preserving the completed results.
    fixture(&root.join("B/new.fbx"), 0., false, 0., 1., false);
    ok(&launch(&root, &output, &["--cross-map"]), 1);
    assert_eq!(dir(&output), run);
    let next = launch(&root, &output, &[]);
    ok(&next, 0);
    assert_ne!(dir(&output), run);
    assert_eq!(json_file(run.join("summary.json"))["status"], "complete");
}
#[test]
fn prepared_maps_and_cross_map_resume_after_moving_workspace() {
    let t = Temp::new();
    let original = t.0.join("original");
    let root = original.join("ArtSource");
    let output = original.join("Results");
    fixture(&root.join("A/a.fbx"), 7., false, 0., 1., false);
    fixture(&root.join("B/b.fbx"), 8., true, 0., 1., false);
    ok(&launch(&root, &output, &[]), 0);
    ok(&launch(&root, &output, &["--cross-map"]), 0);
    let run_name = dir(&output).file_name().unwrap().to_owned();

    let moved = t.0.join("moved");
    fs::rename(&original, &moved).unwrap();
    let root = moved.join("ArtSource");
    let output = moved.join("Results");
    let planned = launch(&root, &output, &["--cross-map", "--plan"]);
    ok(&planned, 0);
    let plan: Value = serde_json::from_slice(&planned.stdout).unwrap();
    assert!(
        plan["maps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["prepared"] == true)
    );
    ok(&launch(&root, &output, &["--cross-map"]), 0);
    assert_eq!(dir(&output), output.join(run_name));
    assert_eq!(
        json_file(dir(&output).join("summary.json"))["fbx_geometry_read"],
        false
    );
}

#[test]
fn explicit_selection_lists_nested_scopes_and_cross_map_subset() {
    let t = Temp::new();
    let root = t.0.join("input");
    let output = t.0.join("output");
    fixture(&root.join("City A/nested/a.fbx"), 7., false, 0., 1., false);
    fixture(&root.join("City A/excluded.fbx"), 0., false, 0., 1., false);
    fixture(&root.join("City B/b.fbx"), 7., true, 37., 2., false);
    // Deliberately invalid input must never be read for this selection.
    fs::create_dir_all(root.join("Excluded city")).unwrap();
    fs::write(root.join("Excluded city/bad.fbx"), b"not FBX").unwrap();
    ok(&launch_selected(&root, &output, &[]), 1);
    assert!(!output.exists());
    let plan = launch_selected(&root, &output, &["--plan"]);
    ok(&plan, 0);
    assert_eq!(
        serde_json::from_slice::<Value>(&plan.stdout).unwrap()["mode"],
        "selection_required"
    );
    assert!(!output.exists());
    let list = t.0.join("folders.txt");
    fs::write(
        &list,
        "\u{feff}# Selected only\n\nCity A/nested\n\"City B\"\nCity A/nested\n",
    )
    .unwrap();
    let args = ["--folder-list", list.to_str().unwrap()];
    ok(&launch_selected(&root, &output, &args), 0);
    let prep = json_file(dir(&output).join("summary.json"));
    assert_eq!(prep["fbx_files"], 2);
    assert_eq!(prep["cities"].as_object().unwrap().len(), 2);
    assert_eq!(prep["per_map_unique_meshes_sum"], 2);
    let mut cross = args.to_vec();
    cross.push("--cross-map");
    ok(&launch_selected(&root, &output, &cross), 0);
    let cross = json_file(dir(&output).join("summary.json"));
    assert_eq!(cross["optimization"]["remaining_mesh_placements"], 2);
    assert_eq!(cross["optimization"]["scale_equivalent_unique_meshes"], 1);
    assert_eq!(cross["fbx_geometry_read"], false);
    // Selecting both a city and its nested directory does not double count files.
    let plan = launch_selected(
        &root,
        &output,
        &["--folder", "City A", "--folder", "City A/nested", "--plan"],
    );
    ok(&plan, 0);
    let plan: Value = serde_json::from_slice(&plan.stdout).unwrap();
    assert_eq!(plan["fbx_total"], 2);
    assert_eq!(plan["source_folders"].as_array().unwrap().len(), 1);
    ok(&launch_selected(&root, &output, &["--folder", ".."]), 1);
    ok(
        &launch_selected(&root, &output, &["--all", "--folder", "City A"]),
        1,
    );
}
#[test]
fn source_tree_cannot_be_used_as_output() {
    let t = Temp::new();
    let root = t.0.join("input");
    fixture(&root.join("A/box.fbx"), 0., false, 0., 1., false);
    let r = launch(&root, &root.join("bad-output"), &[]);
    ok(&r, 1);
    assert!(!root.join("bad-output").exists());
}
