use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let p = self.0.canonicalize().unwrap();
        assert_eq!(
            p.parent().unwrap(),
            std::env::temp_dir().canonicalize().unwrap()
        );
        assert!(
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("world-relocation-test-")
        );
        fs::remove_dir_all(p).unwrap();
    }
}
#[test]
fn migration_preserves_geometry_cache_payload_and_resume_hashes() {
    let temp = Temp(std::env::temp_dir().join(format!(
            "world-relocation-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    let root = temp.0.join("Results");
    fs::create_dir_all(root.join("Relocation")).unwrap();
    fs::create_dir_all(root.join("run/cache")).unwrap();
    fs::write(root.join("Relocation/paths.json"),serde_json::to_vec(&json!([{"Old":r"D:\repo\ArtSource","New":r"D:\repo\ImportWorld\ArtSource"},{"Old":r"D:\repo\Saved\scan","New":r"D:\repo\ImportWorld\Results\scan"}])).unwrap()).unwrap();
    let report=br#"{"source":"D:\\repo\\ArtSource\\a.fbx","vertices":[1.234567890123456789,-0.00000000000000013],"name":"ArtSourceOther"}"#;
    let summary = br#"{"root":"D:\\repo\\ArtSource","output":"D:\\repo\\Saved\\scan","files":[]}"#;
    fs::write(root.join("report.json"), report).unwrap();
    fs::write(root.join("summary.json"), summary).unwrap();
    fs::write(
        root.join("run/config.json"),
        serde_json::to_vec(
            &json!({"report_hashes":[hash(report)],"measurement_summary_sha256":hash(summary)}),
        )
        .unwrap(),
    )
    .unwrap();
    let mut cache = 1u32.to_le_bytes().to_vec();
    cache.extend(64u64.to_le_bytes());
    cache.extend(hash(report).as_bytes());
    cache.extend([0, 255, 13, 10, 0, 73]);
    fs::write(root.join("run/cache/000.bin"), &cache).unwrap();
    let checkpoint = br#"{"next_pair":7,"match_file_bytes":12345}"#;
    fs::write(root.join("run/checkpoint.json"), checkpoint).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_world-relocate"))
        .arg("--results")
        .arg(&root)
        .arg("--apply")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let updated = fs::read(root.join("report.json")).unwrap();
    let text = String::from_utf8(updated.clone()).unwrap();
    assert!(text.contains("1.234567890123456789,-0.00000000000000013"));
    assert!(text.contains(r"D:\\repo\\ImportWorld\\ArtSource\\a.fbx"));
    let config: Value =
        serde_json::from_slice(&fs::read(root.join("run/config.json")).unwrap()).unwrap();
    assert_eq!(config["report_hashes"][0], hash(&updated));
    assert_eq!(
        config["measurement_summary_sha256"],
        hash(&fs::read(root.join("summary.json")).unwrap())
    );
    let updated_cache = fs::read(root.join("run/cache/000.bin")).unwrap();
    assert_eq!(&updated_cache[76..], &cache[76..]);
    assert_eq!(&updated_cache[12..76], hash(&updated).as_bytes());
    assert_eq!(
        fs::read(root.join("run/checkpoint.json")).unwrap(),
        checkpoint
    );
    assert_eq!(
        fs::read(root.join("Relocation/Originals/report.json")).unwrap(),
        report
    );
    let again = Command::new(env!("CARGO_BIN_EXE_world-relocate"))
        .arg("--results")
        .arg(&root)
        .output()
        .unwrap();
    assert!(again.status.success());
    assert!(String::from_utf8_lossy(&again.stdout).contains("PLAN: 0"));
}
