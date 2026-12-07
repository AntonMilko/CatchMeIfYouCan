use super::*;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use rayon::prelude::*;
use std::fs::OpenOptions;

const VERSION: u32 = 1;

#[derive(Deserialize, Serialize)]
pub(super) struct Catalog {
    version: u32,
    pub assets: BTreeMap<String, Asset>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Asset {
    pub key: String,
    pub triangles_cm: Vec<Tri>,
    pub fingerprint: [u8; 32],
    pub descriptor: Option<[f64; D]>,
}

pub(super) fn fingerprint(triangles: &[Tri]) -> [u8; 32] {
    // Triangle order and the starting vertex are irrelevant; preserve winding.
    let mut faces = Vec::with_capacity(triangles.len());
    for triangle in triangles {
        let points = triangle.map(|p| p.map(|v| if v == 0. { 0 } else { v.to_bits() }));
        let first = (0..3).min_by_key(|&i| points[i]).unwrap();
        faces.push([
            points[first],
            points[(first + 1) % 3],
            points[(first + 2) % 3],
        ]);
    }
    faces.sort_unstable();
    let mut hash = Sha256::new();
    for coordinate in faces.iter().flatten().flatten() {
        hash.update(coordinate.to_le_bytes());
    }
    hash.finalize().into()
}

pub(super) fn asset_file(project: &Path, package: &str) -> Result<std::path::PathBuf> {
    ensure!(
        package.starts_with(&format!("{ASSET_ROOT}/Shared/"))
            || package.starts_with(&format!("{ASSET_ROOT}/SPB_Test/SM_")),
        "Invalid city mesh package {package}"
    );
    ensure!(
        package[6..]
            .split('/')
            .all(|part| !part.is_empty()
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')),
        "Invalid city mesh package {package}"
    );
    Ok(project
        .join("Content")
        .join(&package[6..])
        .with_extension("uasset"))
}

pub(super) fn read(path: &Path) -> Result<Catalog> {
    let file =
        File::open(path).with_context(|| format!("Read asset library {}", path.display()))?;
    let mut zip = GzDecoder::new(BufReader::new(file));
    let catalog: Catalog = bincode::deserialize_from(&mut zip)?;
    ensure!(
        zip.read(&mut [0])? == 0,
        "Unexpected data after the asset library"
    );
    ensure!(
        catalog.version == VERSION,
        "Unsupported asset library version {}",
        catalog.version
    );
    Ok(catalog)
}

fn lock(path: &Path) -> Result<File> {
    fs::create_dir_all(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    fs2::FileExt::try_lock_exclusive(&file)
        .context("Another process is writing the asset library")?;
    Ok(file)
}

fn write(path: &Path, catalog: &Catalog) -> Result<()> {
    let temp = path.with_extension("tmp");
    let mut zip = GzEncoder::new(BufWriter::new(File::create(&temp)?), Compression::fast());
    bincode::serialize_into(&mut zip, catalog)?;
    let mut writer = zip.finish()?;
    writer.flush()?;
    writer.get_ref().sync_all()?;
    drop(writer);
    fs::rename(temp, path)?;
    Ok(())
}

#[derive(Deserialize)]
struct SeedManifest {
    meshes: Vec<MeshRecord>,
}

#[derive(Deserialize)]
struct MeshRecord {
    key: String,
    asset_package: Option<String>,
    triangles_cm: Option<Vec<Tri>>,
}

fn asset(key: String, triangles_cm: Vec<Tri>) -> Asset {
    let descriptor = super::incremental::normalized_mesh(&triangles_cm)
        .and_then(|normalized| normalized.descriptor());
    Asset {
        key,
        fingerprint: fingerprint(&triangles_cm),
        triangles_cm,
        descriptor,
    }
}

pub fn seed_library(path: &Path, seed: &Path, world: &Path) -> Result<()> {
    let project = world
        .parent()
        .context("ImportWorld is outside the project")?;
    let _lock = lock(path)?;
    ensure!(
        !path.exists(),
        "Asset library already exists at {}",
        path.display()
    );
    let index = read_json::<Value>(&seed.join("cities.json"))?;
    let mut manifests = vec![(
        world.join("Results/CityImport/SPB_Full_import/manifest.json"),
        true,
    )];
    for city in index["cities"]
        .as_array()
        .context("Missing imported cities")?
    {
        let map = city["map"]
            .as_str()
            .context("Missing city map")?
            .rsplit('/')
            .next()
            .unwrap();
        manifests.push((seed.join(map).join("manifest.json"), false));
    }
    let mut assets = BTreeMap::new();
    for (manifest, legacy) in manifests {
        let meshes: SeedManifest = serde_json::from_reader(BufReader::new(File::open(&manifest)?))?;
        for mesh in meshes.meshes {
            let package = if legacy {
                format!("{ASSET_ROOT}/SPB_Test/SM_{}", mesh.key.replace('-', "_"))
            } else {
                mesh.asset_package
                    .context("Missing imported Unreal package")?
            };
            if assets.contains_key(&package) {
                continue;
            }
            if !asset_file(project, &package)?.is_file() {
                ensure!(legacy, "Imported package missing: {package}");
                continue;
            }
            let triangles = mesh
                .triangles_cm
                .context("Seed manifest has no mesh geometry")?;
            ensure!(!triangles.is_empty(), "Empty imported geometry: {package}");
            assets.insert(package, (mesh.key, triangles));
        }
        println!(
            "{}: {} Unreal mesh packages read",
            manifest.parent().unwrap().display(),
            assets.len()
        );
    }
    let prepared: Vec<_> = assets
        .into_par_iter()
        .map(|(package, (key, triangles))| (package, asset(key, triangles)))
        .collect();
    let mut exact = HashSet::new();
    // Legacy package names sort before Shared, preserving the original package for exact aliases.
    let assets = prepared
        .into_iter()
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .filter(|(_, a)| exact.insert(a.fingerprint))
        .collect();
    let catalog = Catalog {
        version: VERSION,
        assets,
    };
    write(path, &catalog)?;
    println!(
        "Seeded {} unique Unreal meshes in {}",
        catalog.assets.len(),
        path.display()
    );
    Ok(())
}

pub fn publish_city(path: &Path, exported: &Path, world: &Path) -> Result<()> {
    let project = world
        .parent()
        .context("ImportWorld is outside the project")?;
    let manifest = exported.join("manifest.json");
    let report: Value = read_json(&exported.join("import-report.json"))?;
    let mut hash = Sha256::new();
    std::io::copy(&mut BufReader::new(File::open(&manifest)?), &mut hash)?;
    ensure!(
        report["success"] == true && report["manifest_sha256"] == format!("{:x}", hash.finalize()),
        "The current city manifest has no successful Unreal verification"
    );
    let meshes: SeedManifest = serde_json::from_reader(BufReader::new(File::open(manifest)?))?;
    let _lock = lock(path)?;
    let mut catalog = read(path)?;
    let mut added = 0;
    let mut exact: HashSet<_> = catalog
        .assets
        .values()
        .map(|asset| asset.fingerprint)
        .collect();
    for mesh in meshes.meshes {
        let package = mesh.asset_package.context("Missing Unreal package")?;
        ensure!(
            asset_file(project, &package)?.is_file(),
            "Unreal did not save {package}"
        );
        if let Some(triangles) = mesh.triangles_cm {
            if let Some(existing) = catalog.assets.get(&package) {
                ensure!(
                    existing.fingerprint == fingerprint(&triangles),
                    "Conflicting geometry at {package}"
                );
                continue;
            }
            let asset = asset(mesh.key, triangles);
            ensure!(
                exact.insert(asset.fingerprint),
                "Another mesh already represents {package}; plan the city again"
            );
            catalog.assets.insert(package, asset);
            added += 1;
        }
    }
    if added != 0 {
        write(path, &catalog)?;
    }
    println!(
        "Added {added} meshes; {} unique Unreal meshes in the library",
        catalog.assets.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_keeps_winding_and_ignores_triangle_order_and_start_vertex() {
        let a = [0., 0., 0.];
        let b = [1., 0., 0.];
        let c = [0., 1., 0.];
        let d = [0., 0., 1.];
        assert_eq!(
            fingerprint(&[[a, b, c], [a, d, b]]),
            fingerprint(&[[b, a, d], [c, a, b]])
        );
        assert_ne!(fingerprint(&[[a, b, c]]), fingerprint(&[[a, c, b]]));
    }
}
