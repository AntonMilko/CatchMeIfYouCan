//! Discover the portable tools/data directory independently of the working directory.
use std::path::{Path, PathBuf};

fn find_world(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|p| {
            p.join("Tools").is_dir() && p.join("ArtSource").is_dir()
        })
        .map(Path::to_path_buf)
}
/// Express a path relative to the directory containing its report, when on the same volume.
pub fn relative_to(path: &Path, base: &Path) -> PathBuf {
    let mut path_parts = path.components().peekable();
    let mut base_parts = base.components().peekable();
    if path_parts.peek() != base_parts.peek() {
        return path.to_path_buf();
    }
    while path_parts.peek().is_some() && path_parts.peek() == base_parts.peek() {
        path_parts.next();
        base_parts.next();
    }
    let mut relative = PathBuf::new();
    relative.extend(base_parts.map(|_| ".."));
    relative.extend(path_parts);
    if relative.as_os_str().is_empty() {
        relative.push(".");
    }
    relative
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
