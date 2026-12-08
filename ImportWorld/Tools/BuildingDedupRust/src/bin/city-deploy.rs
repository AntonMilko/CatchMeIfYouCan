//! One-command Rust orchestration: export, import through native UE, reload/verify/render.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn read(path: &Path) -> Result<Value> {
    Ok(serde_json::from_reader(std::io::BufReader::new(
        File::open(path)?,
    ))?)
}
fn run() -> Result<()> {
    let project = building_dedup::paths::project_root();
    let world = building_dedup::paths::world_root();
    let mut area = "4000".to_owned();
    let mut center = "0,0".to_owned();
    let mut cell = "256".to_owned();
    let mut out = world.join("Results/CityImport/SPB_4km");
    let mut editor =
        PathBuf::from(r"C:\Program Files\Epic Games\UE_5.8\Engine\Binaries\Win64\UnrealEditor.exe");
    let mut export_only = false;
    let mut full = false;
    let mut plan = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--help" {
            println!(
                "city-deploy [--area-m 4000] [--center-m 0,0] [--cell-m 256] [--out DIR] [--editor EXE] [--full] [--export-only] [--plan]\n--plan checks paths without export or Unreal launch. The import replaces only generated Petersburg groups; a map backup is automatic."
            );
            return Ok(());
        }
        if a == "--export-only" {
            export_only = true;
            continue;
        }
        if a == "--full" {
            full = true;
            continue;
        }
        if a == "--plan" {
            plan = true;
            continue;
        }
        let v = args.next().context("Missing option value")?;
        match a.as_str() {
            "--area-m" => area = v,
            "--center-m" => center = v,
            "--cell-m" => cell = v,
            "--out" => out = v.into(),
            "--editor" => editor = v.into(),
            _ => bail!("Unknown option {a}"),
        }
    }
    if full && out == world.join("Results/CityImport/SPB_4km") {
        out = world.join("Results/CityImport/SPB_Full_import");
    }
    if plan {
        let script = world.join("Tools/CityImport/import_and_preview.py");
        let exporter = std::env::current_exe()?.with_file_name("city-export.exe");
        ensure!(
            script.is_file()
                && exporter.is_file()
                && project.join("CatchMeIfYouCan.uproject").is_file(),
            "Incomplete ImportWorld/project layout"
        );
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"world_root":world,"project":project,"output":out,"editor_script":script,"exporter":exporter,"analysis":world.join("Results/BuildingDedupRust/saint_petersburg_3m_v2"),"source_root":world.join("ArtSource"),"export_started":false,"unreal_started":false})
            )?
        );
        return Ok(());
    }
    fs::create_dir_all(&out)?;
    let out = std::path::absolute(out)?;
    fs::create_dir_all(world.join("Results/CityImport"))?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(world.join("Results/CityImport/deploy.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock).context("Another city deployment is running")?;
    let started = Instant::now();
    let exporter = std::env::current_exe()?.with_file_name("city-export.exe");
    ensure!(exporter.exists(), "Build city-export first");
    println!(
        "[1/3] Exporting {area}m square, center {center}; output {}",
        out.display()
    );
    let mut export_command = Command::new(exporter);
    export_command
        .current_dir(&project)
        .args([
            "--area-m",
            &area,
            "--center-m",
            &center,
            "--cell-m",
            &cell,
            "--out",
        ])
        .arg(&out);
    if full {
        export_command.arg("--full");
        println!(
            "FULL CITY: all 18 source tiles; buildings beyond existing landscape will also be imported."
        );
    }
    let status = export_command.status()?;
    ensure!(status.success(), "Rust export failed: {status}");
    let summary = read(&out.join("summary.json"))?;
    println!(
        "[export complete] {} buildings, {} meshes, {} instances, {} groups",
        summary["selected_source_buildings"],
        summary["mesh_assets"],
        summary["instances"],
        summary["batch_actors"]
    );
    if export_only {
        return Ok(());
    }
    ensure!(
        editor.exists(),
        "Unreal Editor executable missing: {}",
        editor.display()
    );
    for file in ["verification.json", "import_report.json"] {
        let p = out.join(file);
        if p.exists() {
            fs::remove_file(p)?;
        }
    }
    let log = out.join("unreal.log");
    let stdout = File::create(out.join("unreal_stdout.log"))?;
    let mut command = Command::new(if full {
        editor.with_file_name("UnrealEditor-Cmd.exe")
    } else {
        editor
    });
    command
        .current_dir(&project)
        .arg(project.join("CatchMeIfYouCan.uproject"))
        .arg("/Game/ThirdPerson/Maps/Saint-Petersburg")
        .arg("-EnablePlugins=PythonScriptPlugin,EditorScriptingUtilities,ProceduralMeshComponent")
        .args(["-Unattended", "-NoSplash", "-NoSound"])
        .arg(format!("-abslog={}", log.display()))
        .env("CITY_IMPORT_OUTPUT", &out)
        .env("CITY_IMPORT_MANIFEST", out.join("manifest.json"))
        .env_remove("CITY_PRESERVE_SNAPSHOT")
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stdout));
    let script = world.join("Tools/CityImport/import_and_preview.py");
    if full {
        command
            .args(["-NullRHI", "-run=pythonscript"])
            .arg(format!("-script={}", script.display()))
            .env("CITY_IMPORT_NO_RENDER", "1");
    } else {
        command
            .arg("-RenderOffscreen")
            .arg(format!("-ExecutePythonScript={}", script.display()))
            .env_remove("CITY_IMPORT_NO_RENDER");
    }
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    println!("[2/3] Importing into Petersburg; log {}", log.display());
    let mut child = command.spawn()?;
    let mut heartbeat = Instant::now();
    let mut log_offset = 0;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if heartbeat.elapsed() >= Duration::from_secs(5) {
            use std::io::{Read, Seek, SeekFrom};
            if let Ok(mut file) = File::open(&log) {
                file.seek(SeekFrom::Start(log_offset))?;
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                log_offset += bytes.len() as u64;
                for line in String::from_utf8_lossy(&bytes).lines() {
                    if let Some(i) = line.find("CITY_PROGRESS") {
                        println!("{}", &line[i..]);
                    }
                }
            }
            println!(
                "[Unreal] {}s elapsed; log {} KiB",
                started.elapsed().as_secs(),
                fs::metadata(&log).map(|m| m.len() / 1024).unwrap_or(0)
            );
            heartbeat = Instant::now();
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    ensure!(
        status.success(),
        "Unreal exited with {status}; inspect {}",
        log.display()
    );
    println!("[3/3] Checking saved-map verification");
    let imported = read(&out.join("import_report.json"))
        .context("Import did not produce a report; inspect unreal.log")?;
    let verified = read(&out.join("verification.json"))
        .context("Verification did not finish; inspect unreal.log")?;
    ensure!(
        imported["success"] == true,
        "Import failed: {}",
        imported["error"]
    );
    ensure!(
        verified["success"] == true
            && (verified["preview_saved"] == true || verified["preview_skipped"] == true),
        "Verification failed: {}",
        verified["error"]
    );
    ensure!(
        verified["serialized_instances"] == summary["instances"],
        "Instance count mismatch"
    );
    fs::write(
        out.join("deployment.json"),
        serde_json::to_vec_pretty(
            &json!({"success":true,"elapsed_seconds":started.elapsed().as_secs_f64(),"statistics":summary,"verification":verified,"backup":imported["backup"],"map":"/Game/ThirdPerson/Maps/Saint-Petersburg"}),
        )?,
    )?;
    println!(
        "DONE in {:.1}s. Report: {}",
        started.elapsed().as_secs_f64(),
        out.join("deployment.json").display()
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("DEPLOY FAILED: {e:#}");
        std::process::exit(1);
    }
}
