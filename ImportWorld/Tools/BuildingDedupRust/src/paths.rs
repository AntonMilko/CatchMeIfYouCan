//! Discover the portable tools/data directory independently of the working directory.
use std::path::{Path, PathBuf};

fn find_world(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|p| {
            p.join("Tools/BuildingDedupRust/Cargo.toml").is_file()
                && p.join("ArtSource").is_dir()
                && p.join("Results").is_dir()
        })
        .map(Path::to_path_buf)
}
pub fn world_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| find_world(&p))
        .or_else(|| find_world(Path::new(env!("CARGO_MANIFEST_DIR"))))
        .expect("ImportWorld layout missing: expected ArtSource, Tools and Results")
}
pub fn project_root() -> PathBuf {
    world_root()
        .ancestors()
        .find(|p| p.join("CatchMeIfYouCan.uproject").is_file())
        .expect("CatchMeIfYouCan.uproject not found above ImportWorld")
        .to_path_buf()
}
