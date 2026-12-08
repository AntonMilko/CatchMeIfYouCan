//! Migrate persisted path strings without reserializing geometry or floating point values.
use anyhow::{Context, Result, ensure};
use building_dedup::{analysis, paths};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Rule {
    #[serde(rename = "Old")]
    old: String,
    #[serde(rename = "New")]
    new: String,
}
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn rules(input: &[Rule]) -> Result<Vec<(String, String)>> {
    let mut result = Vec::new();
    for r in input {
        for (a, b) in [
            (r.old.replace('\\', "/"), r.new.replace('\\', "/")),
            (r.old.replace('/', "\\"), r.new.replace('/', "\\")),
        ] {
            let a = serde_json::to_string(&a)?;
            let b = serde_json::to_string(&b)?;
            result.push((a[1..a.len() - 1].to_owned(), b[1..b.len() - 1].to_owned()));
        }
    }
    result.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
    result.dedup();
    Ok(result)
}
fn replace_paths(text: &str, rules: &[(String, String)]) -> String {
    let mut out = text.to_owned();
    for (old, new) in rules {
        if !out.contains(old) {
            continue;
        }
        // Match a complete path or directory prefix, never ArtSourceOther etc.
        let mut next = String::new();
        let mut start = 0;
        for (at, _) in out.match_indices(old) {
            let end = at + old.len();
            let tail = &out[end..];
            if tail.starts_with('"') || tail.starts_with('/') || tail.starts_with("\\\\") {
                next.push_str(&out[start..at]);
                next.push_str(new);
                start = end;
            }
        }
        next.push_str(&out[start..]);
        out = next;
    }
    out
}
fn replace_hashes(bytes: &[u8], hashes: &HashMap<String, String>) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i + 66 <= out.len() {
        if out[i] == b'"'
            && out[i + 65] == b'"'
            && out[i + 1..i + 65].iter().all(u8::is_ascii_hexdigit)
        {
            if let Some(new) = hashes.get(std::str::from_utf8(&out[i + 1..i + 65]).unwrap()) {
                out[i + 1..i + 65].copy_from_slice(new.as_bytes());
            }
            i += 66;
        } else {
            i += 1;
        }
    }
    out
}
fn files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if e.file_type()?.is_symlink() {
            println!("SKIP LINK {}", p.display());
            continue;
        }
        if p.file_name().is_some_and(|n| n == "Relocation") {
            continue;
        }
        if p.is_dir() {
            files(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}
fn write_with_backup(path: &Path, bytes: &[u8], root: &Path, audit: &Path) -> Result<()> {
    let backup = audit.join("Originals").join(path.strip_prefix(root)?);
    if !backup.exists() {
        fs::create_dir_all(backup.parent().unwrap())?;
        fs::copy(path, &backup)?;
    }
    let tmp = path.with_extension("relocating.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}
fn main() -> Result<()> {
    let mut root = paths::world_root().join("Results");
    let mut apply = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--apply" => apply = true,
            "--results" => root = it.next().context("Missing --results")?.into(),
            "--help" => {
                println!(
                    "world-relocate [--results DIR] [--apply]\nDefault is a read-only plan. Uses Results/Relocation/paths.json. Backs up changed JSON and cache headers; leaves sources and historical logs untouched."
                );
                return Ok(());
            }
            _ => anyhow::bail!("Unknown option {a}"),
        }
    }
    let root = analysis::canonical(&root)?;
    let audit = root.join("Relocation");
    let mapping: Vec<Rule> = serde_json::from_reader(File::open(audit.join("paths.json"))?)?;
    let rules = rules(&mapping)?;
    let mut all = Vec::new();
    files(&root, &mut all)?;
    all.sort();
    let jsons: Vec<_> = all
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json" || e == "jsonl"))
        .collect();
    let mut originals = HashMap::<PathBuf, String>::new();
    let mut hashes = HashMap::<String, String>::new();
    let mut changes = 0;
    if audit.join("hashes.json").is_file() {
        hashes = serde_json::from_reader(File::open(audit.join("hashes.json"))?)?;
    }
    // Recover mappings even if an earlier relocation stopped between atomic writes.
    if audit.join("Originals").is_dir() {
        let mut backups = Vec::new();
        files(&audit.join("Originals"), &mut backups)?;
        for backup in backups {
            let current = root.join(backup.strip_prefix(audit.join("Originals"))?);
            if current.is_file() {
                let old = hash(&fs::read(&backup)?);
                let new = hash(&fs::read(&current)?);
                if old != new {
                    hashes.insert(old.clone(), new);
                    originals.insert(current, old);
                }
            }
        }
    }
    for path in &jsons {
        let before = fs::read(path)?;
        let after = replace_paths(
            std::str::from_utf8(&before)
                .with_context(|| format!("Invalid UTF-8 {}", path.display()))?,
            &rules,
        )
        .into_bytes();
        if before != after {
            changes += 1;
            let original = hash(&before);
            originals.insert((*path).clone(), original.clone());
            hashes.insert(original, hash(&after));
            if apply {
                write_with_backup(path, &after, &root, &audit)?;
            }
            println!("PATHS {}", path.strip_prefix(&root)?.display());
        }
    }
    if !apply {
        println!("PLAN: {changes} JSON/JSONL files contain old paths. No files changed.");
        return Ok(());
    }
    // Dependencies are report -> config/summary. Preserve original-to-final hash mappings.
    for _ in 0..8 {
        let mut modified = 0;
        for path in &jsons {
            let before = fs::read(path)?;
            let after = replace_hashes(&before, &hashes);
            if before != after {
                modified += 1;
                let old = originals
                    .entry((*path).clone())
                    .or_insert_with(|| hash(&before))
                    .clone();
                hashes.insert(old, hash(&after));
                write_with_backup(path, &after, &root, &audit)?;
            }
        }
        if modified == 0 {
            break;
        }
        ensure!(modified < jsons.len() + 1, "Invalid hash dependencies");
    }
    let mut cache_changes = 0;
    for path in &all {
        if path.extension().is_none_or(|e| e != "bin")
            || path
                .parent()
                .is_none_or(|p| p.file_name().is_none_or(|n| n != "cache"))
        {
            continue;
        }
        let mut f = OpenOptions::new().read(true).write(true).open(path)?;
        let mut head = [0u8; 76];
        f.read_exact(&mut head)?;
        ensure!(
            [1, 2].contains(&u32::from_le_bytes(head[..4].try_into()?))
                && u64::from_le_bytes(head[4..12].try_into()?) == 64,
            "Unknown cache format {}",
            path.display()
        );
        let old = std::str::from_utf8(&head[12..76])?;
        if let Some(new) = hashes.get(old) {
            let backup = audit
                .join("CacheHeaders")
                .join(path.strip_prefix(&root)?)
                .with_extension("header");
            if !backup.exists() {
                fs::create_dir_all(backup.parent().unwrap())?;
                fs::write(backup, &head)?;
            }
            f.seek(SeekFrom::Start(12))?;
            f.write_all(new.as_bytes())?;
            f.sync_all()?;
            cache_changes += 1;
        }
    }
    analysis::atomic_json(&audit.join("hashes.json"), &hashes)?;
    let report = json!({"path_files_changed":changes,"cache_headers_updated":cache_changes,"hash_mappings":hashes.len(),"geometry_numbers_reserialized":false,"source_assets_modified":false});
    analysis::atomic_json(&audit.join("migration.json"), &report)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escaped_paths_and_boundaries() {
        let r = rules(&[Rule {
            old: r"D:\repo\ArtSource".into(),
            new: r"D:\repo\ImportWorld\ArtSource".into(),
        }])
        .unwrap();
        let before = r#"{"path":"D:\\repo\\ArtSource\\a.fbx","other":"D:\\repo\\ArtSourceOther","number":1.234567890123456789}"#;
        let after = replace_paths(before, &r);
        assert!(after.contains(r"D:\\repo\\ImportWorld\\ArtSource\\a.fbx"));
        assert!(after.contains(r"D:\\repo\\ArtSourceOther"));
        assert!(after.contains("1.234567890123456789"));
        assert_eq!(replace_paths(&after, &r), after);
    }
    #[test]
    fn hash_tokens_only() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let map = HashMap::from([(a.clone(), b.clone())]);
        assert_eq!(
            replace_hashes(format!("\"{a}\" 123").as_bytes(), &map),
            format!("\"{b}\" 123").as_bytes()
        );
    }
}
