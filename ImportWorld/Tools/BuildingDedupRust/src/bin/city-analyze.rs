//! One-window native, read-only preparation and separate cross-map analysis.
use anyhow::{Context, Result, bail, ensure};
use building_dedup::analysis::{self, Control, Inventory};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
struct Args {
    root: PathBuf,
    output: PathBuf,
    workers: usize,
    neighbors: usize,
    samples: usize,
    seconds: f64,
    measurements_only: bool,
    plan: bool,
    allow_sleep: bool,
    optimizer: Option<PathBuf>,
    max_pairs: Option<usize>,
    folders: Vec<String>,
    folder_list: Option<PathBuf>,
    all: bool,
    cross_map: bool,
}
impl Args {
    fn parse() -> Result<Self> {
        let project = building_dedup::paths::world_root();
        let mut a = Self {
            root: project.join("ArtSource"),
            output: project.join("Results/CityAnalysis"),
            workers: 4,
            neighbors: 20,
            samples: 64,
            seconds: 43200.,
            measurements_only: false,
            plan: false,
            allow_sleep: false,
            optimizer: None,
            max_pairs: None,
            folders: vec![],
            folder_list: None,
            all: false,
            cross_map: false,
        };
        let mut it = std::env::args().skip(1);
        while let Some(key) = it.next() {
            match key.as_str() {
                "--help" => {
                    println!(
                        "city-analyze --folder NAME [--folder NAME ...] | --folder-list FILE | --all [--root DIR] [--output DIR] [--workers 4] [--neighbors 20] [--samples 64] [--seconds 43200] [--measurements-only] [--cross-map] [--plan] [--allow-sleep] [--optimizer EXE] [--max-pairs N]\nExplicit folder selection is required. Paths are inside --root. Default: prepare each selected map (box diagnostics, primitives, exact local catalogue); NO final matching. --cross-map separately matches all selected PREPARED maps and never parses FBX geometry. Native Rust only. No export or Unreal launch. Default budget: 12 hours TOTAL. Same inputs/settings resume. --plan starts no analysis. Exit: 0 complete, 2 partial, 3 source errors, 1 fatal."
                    );
                    std::process::exit(0)
                }
                "--measurements-only" => a.measurements_only = true,
                "--plan" => a.plan = true,
                "--allow-sleep" => a.allow_sleep = true,
                "--all" => a.all = true,
                "--cross-map" => a.cross_map = true,
                _ => {
                    let value = it
                        .next()
                        .with_context(|| format!("Missing value for {key}"))?;
                    match key.as_str() {
                        "--root" => a.root = value.into(),
                        "--output" => a.output = value.into(),
                        "--workers" => a.workers = value.parse()?,
                        "--neighbors" => a.neighbors = value.parse()?,
                        "--samples" => a.samples = value.parse()?,
                        "--seconds" => a.seconds = value.parse()?,
                        "--optimizer" => a.optimizer = Some(value.into()),
                        "--max-pairs" => a.max_pairs = Some(value.parse()?),
                        "--folder" => a.folders.push(value),
                        "--folder-list" => a.folder_list = Some(value.into()),
                        _ => bail!("Unknown option {key}"),
                    }
                }
            }
        }
        ensure!(
            (1..=32).contains(&a.workers)
                && (1..=100).contains(&a.neighbors)
                && (16..=512).contains(&a.samples)
                && a.seconds.is_finite()
                && a.seconds > 0.
                && a.max_pairs != Some(0),
            "Invalid workers, samples, neighbours, budget or validation limit"
        );
        ensure!(
            !(a.cross_map && a.measurements_only),
            "--cross-map and --measurements-only are separate modes"
        );
        ensure!(
            !(a.all && (!a.folders.is_empty() || a.folder_list.is_some())),
            "--all cannot be combined with a folder list"
        );
        ensure!(
            a.folders.is_empty() || a.folder_list.is_none(),
            "Use --folder or --folder-list, not both"
        );
        Ok(a)
    }
}

#[cfg(windows)]
mod windows {
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
        fn GetStdHandle(id: u32) -> *mut std::ffi::c_void;
        fn GetConsoleMode(h: *mut std::ffi::c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: *mut std::ffi::c_void, mode: u32) -> i32;
    }
    pub struct Awake(u32);
    impl Awake {
        pub fn new(enabled: bool) -> Self {
            Self(if enabled {
                unsafe { SetThreadExecutionState(0x80000001) }
            } else {
                0
            })
        }
    }
    impl Drop for Awake {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    SetThreadExecutionState(self.0);
                }
            }
        }
    }
    pub fn ansi() -> bool {
        unsafe {
            let h = GetStdHandle((-11i32) as u32);
            let mut mode = 0;
            GetConsoleMode(h, &mut mode) != 0 && SetConsoleMode(h, mode | 4) != 0
        }
    }
}
#[cfg(not(windows))]
mod windows {
    pub struct Awake;
    impl Awake {
        pub fn new(_: bool) -> Self {
            Self
        }
    }
    pub fn ansi() -> bool {
        true
    }
}

fn elapsed(s: f64) -> String {
    let s = s.max(0.) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
fn number(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_u64)
        .map(|v| v.to_string())
        .unwrap_or_else(|| "?".into())
}
fn phase_label(p: &str) -> &str {
    match p {
        "inventory" => "инвентаризация",
        "read" => "чтение FBX",
        "measure" => "измерение коробок",
        "measured_file" => "файл измерен",
        "measurement_reports" => "запись таблиц измерений",
        "merge_prepared" => "сбор подготовленных данных",
        "prepared" => "карта подготовлена",
        "extract" => "примитивы и точные повторы",
        "extracted_file" => "файл разобран",
        "index" => "общий индекс похожих форм",
        "compare" => "сравнение похожих форм",
        "reports" => "итоговые группы и статистика",
        "optimization_finished" => "поиск завершён",
        "partial_extraction" => "сохранена незавершённая обработка",
        "stopping" => "остановка с сохранением прогресса",
        "finished" => "завершено",
        _ => p,
    }
}
struct Display {
    state: Value,
    path: PathBuf,
    log: File,
    last: Instant,
    ansi: bool,
    messages: VecDeque<String>,
    measure_seen: HashSet<String>,
    extract_seen: HashSet<String>,
    source_city: HashMap<String, String>,
    native_sources: Vec<String>,
    native_base: usize,
    native_total: usize,
    native_primitive_base: usize,
    native_unique_base: usize,
    start: Instant,
    seconds: f64,
}
impl Display {
    fn new(inv: &Inventory, dir: &Path, seconds: f64) -> Result<Self> {
        let cities: serde_json::Map<String, Value> = inv
            .cities
            .iter()
            .map(|(c, n)| {
                (
                    c.clone(),
                    json!({"fbx_total":n,"measured_files":0,"extracted_files":0,"file_errors":0}),
                )
            })
            .collect();
        Ok(Self {
            state: json!({"status":"running","phase":"inventory","cities":cities,"cities_total":inv.cities.len(),"files_total":inv.files.len(),"measurement_files_done":0,"extraction_files_done":0,"extraction_files_total":null,"pairs_done":null,"pairs_total":null,"measured_objects":0,"unmeasured_objects":0,"file_errors":0,"current_file":"","current_city":"","objects_done":null,"objects_total":null,"output":dir}),
            path: dir.join("progress.json"),
            log: OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("console.log"))?,
            last: Instant::now() - Duration::from_secs(20),
            ansi: io::stdout().is_terminal() && windows::ansi(),
            messages: VecDeque::new(),
            measure_seen: HashSet::new(),
            extract_seen: HashSet::new(),
            source_city: inv
                .files
                .iter()
                .map(|f| (f.relative.clone(), f.city.clone()))
                .collect(),
            native_sources: vec![],
            native_base: 0,
            native_total: inv.files.len(),
            native_primitive_base: 0,
            native_unique_base: 0,
            start: Instant::now(),
            seconds,
        })
    }
    fn message(&mut self, text: &str) -> Result<()> {
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        writeln!(
            self.log,
            "[{}] {}",
            elapsed(self.start.elapsed().as_secs_f64()),
            clean
        )?;
        self.log.flush()?;
        self.messages.push_back(clean);
        while self.messages.len() > 5 {
            self.messages.pop_front();
        }
        Ok(())
    }
    fn native_event(&mut self, mut e: Value) -> Result<()> {
        if let Some(done) = e["files_done"].as_u64() {
            for file in self.native_sources.iter().take(done as usize) {
                if self.extract_seen.insert(file.clone()) {
                    if let Some(city) = self.source_city.get(file) {
                        let n = self.state["cities"][city]["extracted_files"]
                            .as_u64()
                            .unwrap_or(0);
                        self.state["cities"][city]["extracted_files"] = json!(n + 1);
                    }
                }
            }
            e["files_done"] = json!(self.native_base + done as usize);
        }
        e["files_total"] = json!(self.native_total);
        for (key, base) in [
            ("primitives", self.native_primitive_base),
            ("unique_meshes", self.native_unique_base),
        ] {
            if let Some(n) = e[key].as_u64() {
                e[key] = json!(base + n as usize);
            }
        }
        self.event(e, false)
    }
    fn event(&mut self, e: Value, measurement: bool) -> Result<()> {
        let phase = e["phase"].as_str().unwrap_or("unknown");
        self.state["phase"] = json!(phase);
        if let Some(file) = e["file"].as_str() {
            if self.state["current_file"].as_str() != Some(file) {
                self.state["objects_done"] = Value::Null;
                self.state["objects_total"] = Value::Null;
                self.state["bytes_done"] = Value::Null;
                self.state["bytes_total"] = Value::Null;
            }
            self.state["current_file"] = json!(file);
            if let Some(city) = self.source_city.get(file) {
                self.state["current_city"] = json!(city);
            }
        }
        for key in [
            "objects_done",
            "objects_total",
            "bytes_done",
            "bytes_total",
            "pairs_done",
            "pairs_total",
            "pairs_per_second",
            "eta_seconds",
        ] {
            if let Some(v) = e.get(key) {
                self.state[key] = v.clone();
            }
        }
        if measurement {
            if let Some(v) = e.get("files_done") {
                self.state["measurement_files_done"] = v.clone();
            }
            if phase == "measured_file" {
                for (from, to) in [
                    ("measured", "measured_objects"),
                    ("unmeasured", "unmeasured_objects"),
                    ("file_errors", "file_errors"),
                    ("reused_files", "reused_measurement_files"),
                ] {
                    if let Some(v) = e.get(from) {
                        self.state[to] = v.clone();
                    }
                }
            }
        } else {
            if let Some(v) = e.get("files_done") {
                self.state["extraction_files_done"] = v.clone();
            }
            if let Some(v) = e.get("files_total") {
                self.state["extraction_files_total"] = v.clone();
            }
            if matches!(
                phase,
                "extracted_file" | "optimization_finished" | "prepared"
            ) {
                for key in ["primitives", "unique_meshes", "unresolved"] {
                    if let Some(v) = e.get(key) {
                        self.state[key] = v.clone();
                    }
                }
            }
        }
        if matches!(phase, "measured_file" | "extracted_file") {
            if let Some(file) = e["file"].as_str() {
                let seen = if measurement {
                    &mut self.measure_seen
                } else {
                    &mut self.extract_seen
                };
                if seen.insert(file.into()) {
                    if let Some(city) = self.source_city.get(file) {
                        let key = if measurement {
                            "measured_files"
                        } else {
                            "extracted_files"
                        };
                        let n = self.state["cities"][city][key].as_u64().unwrap_or(0);
                        self.state["cities"][city][key] = json!(n + 1);
                    }
                }
                self.message(&format!("{}: {file}", phase_label(phase)))?;
            }
        }
        if phase == "file_error" {
            if let Some(file) = e["file"].as_str() {
                if let Some(city) = self.source_city.get(file) {
                    let n = self.state["cities"][city]["file_errors"]
                        .as_u64()
                        .unwrap_or(0);
                    self.state["cities"][city]["file_errors"] = json!(n + 1);
                }
            }
            self.message(&format!(
                "ОШИБКА {}: {}",
                e["file"].as_str().unwrap_or("?"),
                e["error"].as_str().unwrap_or("?")
            ))?;
        }
        self.draw(false)
    }
    fn draw(&mut self, force: bool) -> Result<()> {
        if !force && self.last.elapsed() < Duration::from_secs(1) {
            return Ok(());
        }
        self.last = Instant::now();
        let took = self.start.elapsed().as_secs_f64();
        self.state["elapsed_seconds"] = json!(took);
        self.state["budget_remaining_seconds"] = json!((self.seconds - took).max(0.));
        analysis::atomic_json(&self.path, &self.state)?;
        let mut lines = vec![
            if self.state["mode"] == "cross_map" {
                "ОТДЕЛЬНОЕ СРАВНЕНИЕ МЕЖДУ КАРТАМИ — RUST".to_owned()
            } else {
                "ПОДГОТОВКА ВЫБРАННЫХ КАРТ — RUST — БЕЗ ЭКСПОРТА".to_owned()
            },
            format!(
                "Статус: {} | Этап: {} | Время {} | Бюджет осталось {}",
                self.state["status"].as_str().unwrap_or("?"),
                phase_label(self.state["phase"].as_str().unwrap_or("?")),
                elapsed(took),
                elapsed((self.seconds - took).max(0.))
            ),
            format!(
                "Обработано FBX {}/{} | Подготовлено для поиска {}/{} | Городов {}",
                number(&self.state, "measurement_files_done"),
                number(&self.state, "files_total"),
                number(&self.state, "extraction_files_done"),
                number(&self.state, "extraction_files_total"),
                number(&self.state, "cities_total")
            ),
            format!(
                "FBX осталось обработать: {}",
                self.state["files_total"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_sub(self.state["measurement_files_done"].as_u64().unwrap_or(0))
            ),
            if self.state["mode"] != "cross_map" {
                "Сравнение между картами: отдельный запуск Run-CrossMapComparison.cmd".into()
            } else {
                format!(
                    "Общие пары: {}/{} | Осталось {}",
                    number(&self.state, "pairs_done"),
                    number(&self.state, "pairs_total"),
                    match (
                        self.state["pairs_done"].as_u64(),
                        self.state["pairs_total"].as_u64()
                    ) {
                        (Some(a), Some(b)) => b.saturating_sub(a).to_string(),
                        _ => "рассчитывается".into(),
                    }
                )
            },
            format!(
                "Измерено объектов {} | Не измерено {} | Ошибок FBX {}",
                number(&self.state, "measured_objects"),
                number(&self.state, "unmeasured_objects"),
                number(&self.state, "file_errors")
            ),
            format!(
                "Примитивов {} | Уникальных форм {}",
                number(&self.state, "primitives"),
                number(&self.state, "unique_meshes")
            ),
            format!(
                "Текущий город: {} | Файл: {}",
                self.state["current_city"].as_str().unwrap_or(""),
                self.state["current_file"].as_str().unwrap_or("")
            ),
            format!(
                "В файле объектов: {}/{}",
                number(&self.state, "objects_done"),
                number(&self.state, "objects_total")
            ),
        ];
        if let (Some(a), Some(b)) = (
            self.state["bytes_done"].as_u64(),
            self.state["bytes_total"].as_u64(),
        ) {
            if self.state["phase"] == "read" {
                lines.push(format!(
                    "Чтение FBX: {:.1}%",
                    100. * a as f64 / (b.max(1) as f64)
                ));
            }
        }
        if self.state["phase"] == "compare" {
            if let Some(eta) = self.state["eta_seconds"].as_f64() {
                lines.push(format!("Оценка оставшегося сравнения: {}", elapsed(eta)));
            }
        }
        if let Some(cities) = self.state["cities"].as_object() {
            for (c, v) in cities {
                lines.push(format!(
                    "  {c}: FBX {} | измерено {} | разобрано {} | ошибок {}",
                    number(v, "fbx_total"),
                    number(v, "measured_files"),
                    number(v, "extracted_files"),
                    number(v, "file_errors")
                ));
            }
        }
        lines.push(format!(
            "Результаты: {}",
            self.state["output"].as_str().unwrap_or("")
        ));
        lines.push(
            "Ctrl+C: сохранить прогресс и остановиться; исходники остаются нетронутыми.".into(),
        );
        lines.extend(self.messages.iter().cloned());
        if self.ansi {
            print!("\x1b[2J\x1b[H{}\n", lines.join("\n"));
        } else {
            println!("{}", lines.join("\n"));
        }
        io::stdout().flush()?;
        Ok(())
    }
    fn finish(&mut self, status: &str) -> Result<()> {
        self.state["status"] = json!(status);
        self.state["phase"] = json!("finished");
        self.draw(true)
    }
}
fn algorithm_signature() -> Result<String> {
    analysis::digest(&(
        include_str!("../fbx.rs"),
        include_str!("../measurement.rs"),
        include_str!("../analysis.rs"),
        include_str!("../paths.rs"),
        include_str!("../geometry.rs"),
        include_str!("../optimization.rs"),
        include_str!("../search.rs"),
        include_str!("city-optimize.rs"),
        include_str!("../../Cargo.toml"),
        include_str!("../../Cargo.lock"),
    ))
}

fn optimize(
    exe: &Path,
    scan: &Path,
    work: &Path,
    args: &Args,
    control: &Control,
    display: &mut Display,
    prepare_only: bool,
    cached_only: bool,
) -> Result<Value> {
    fs::create_dir_all(work)?;
    let progress = work.join("progress.json");
    let stop_file = work.join("stop.request");
    if stop_file.exists() {
        fs::remove_file(&stop_file)?;
    }
    if progress.exists() {
        fs::remove_file(&progress)?;
    }
    let mut cmd = Command::new(exe);
    cmd.arg("--scan")
        .arg(scan)
        .arg("--work")
        .arg(work)
        .arg("--workers")
        .arg(args.workers.to_string())
        .arg("--neighbors")
        .arg(if prepare_only { 20 } else { args.neighbors }.to_string())
        .arg("--samples")
        .arg(args.samples.to_string())
        .arg("--seconds")
        .arg(control.remaining().max(0.000001).to_string())
        .arg("--progress-file")
        .arg(&progress)
        .arg("--stop-file")
        .arg(&stop_file)
        .arg("--allow-source-errors")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(n) = args.max_pairs {
        cmd.arg("--max-pairs").arg(n.to_string());
    }
    if prepare_only {
        cmd.arg("--prepare-only");
    }
    if cached_only {
        cmd.arg("--cached-only");
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Cannot start optimizer {}", exe.display()))?;
    let (tx, rx) = mpsc::channel();
    let mut readers = Vec::new();
    for stream in [
        Box::new(child.stdout.take().unwrap()) as Box<dyn io::Read + Send>,
        Box::new(child.stderr.take().unwrap()) as Box<dyn io::Read + Send>,
    ] {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }));
    }
    drop(tx);
    let mut previous = Vec::new();
    let mut stopping = false;
    // Always reap a child, including on a failed dashboard/log write.
    let result = (|| -> Result<_> {
        loop {
            for line in rx.try_iter() {
                display.message(&line)?;
            }
            if let Ok(bytes) = fs::read(&progress) {
                if bytes != previous {
                    if let Ok(e) = serde_json::from_slice(&bytes) {
                        display.native_event(e)?;
                        previous = bytes;
                    }
                }
            }
            if !control.active() && !stopping {
                fs::write(&stop_file, b"stop\n")?;
                display.state["phase"] = json!("stopping");
                display.message("Запрошена остановка; ожидаем сохранения контрольной точки.")?;
                stopping = true;
            }
            display.draw(false)?;
            if let Some(status) = child.try_wait()? {
                for r in readers.drain(..) {
                    let _ = r.join();
                }
                for line in rx.try_iter() {
                    display.message(&line)?;
                }
                if let Ok(bytes) = fs::read(&progress) {
                    if let Ok(e) = serde_json::from_slice(&bytes) {
                        display.native_event(e)?;
                    }
                }
                ensure!(
                    status.success(),
                    "Optimizer exited with {status}; see console.log"
                );
                return Ok(serde_json::from_reader(File::open(
                    work.join("summary.json"),
                )?)?);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })();
    if result.is_err() {
        let _ = fs::write(&stop_file, b"stop\n");
        let _ = child.kill();
        let _ = child.wait();
        for r in readers {
            let _ = r.join();
        }
    }
    result
}
fn selected_inventory(args: &Args) -> Result<Option<Inventory>> {
    let root = analysis::canonical(&args.root)?;
    let mut names = args.folders.clone();
    if let Some(file) = &args.folder_list {
        let text = fs::read_to_string(file)
            .with_context(|| format!("Cannot read folder list {}", file.display()))?;
        names.extend(
            text.trim_start_matches('\u{feff}')
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with('#'))
                .map(|s| s.trim_matches('"').to_owned()),
        );
    }
    if !args.all && names.is_empty() {
        if args.plan {
            let mut available = Vec::new();
            for e in fs::read_dir(&root)? {
                let e = e?;
                if e.file_type()?.is_dir() {
                    available.push(e.file_name().to_string_lossy().into_owned());
                }
            }
            available.sort();
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({"mode":"selection_required","available_folders":available,"root":root,"analysis_started":false})
                )?
            );
            return Ok(None);
        }
        bail!(
            "No folders selected. Fill CityAnalysis.folders.txt, pass --folder NAME / --folder-list FILE, or explicitly use --all"
        );
    }
    let mut scopes = if args.all {
        vec![root.clone()]
    } else {
        names
            .iter()
            .map(|name| {
                let p = Path::new(name);
                let p = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    root.join(p)
                };
                let p = analysis::canonical(&p)?;
                ensure!(p.is_dir(), "Selected path is not a folder: {}", p.display());
                ensure!(
                    p.starts_with(&root),
                    "Selected folder is outside --root: {}",
                    p.display()
                );
                Ok(p)
            })
            .collect::<Result<Vec<_>>>()?
    };
    scopes.sort_by_key(|p| (p.components().count(), p.clone()));
    let mut selected = Vec::<PathBuf>::new();
    for p in scopes {
        if !selected.iter().any(|parent| p.starts_with(parent)) {
            selected.push(p);
        }
    }
    Ok(Some(analysis::inventory_selected(&root, &selected)?))
}
fn preparation_directory(
    output: &Path,
    city: &str,
    inv: &Inventory,
    samples: usize,
    algorithm: &str,
) -> Result<(PathBuf, String)> {
    let signature = analysis::digest(
        &json!({"inventory":inv.portable_snapshot(),"samples":samples,"algorithm":algorithm,"schema":2}),
    )?;
    let slug: String = city
        .chars()
        .take(60)
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Ok((
        output.join("maps").join(slug).join(&signature[..20]),
        signature,
    ))
}
fn read_json(path: impl AsRef<Path>) -> Result<Value> {
    Ok(serde_json::from_reader(File::open(path)?)?)
}
fn ready(dir: &Path, signature: &str) -> bool {
    let check = (|| -> Result<bool> {
        let marker = read_json(dir.join("prepared.json"))?;
        if marker["signature"].as_str() != Some(signature) {
            return Ok(false);
        }
        let scan = read_json(dir.join("measurements/summary.json"))?;
        let opt = read_json(dir.join("optimization/summary.json"))?;
        if !scan["status"]
            .as_str()
            .is_some_and(|s| s.starts_with("complete"))
            || opt["status"] != "prepared"
        {
            return Ok(false);
        }
        for (i, e) in scan["files"]
            .as_array()
            .context("Missing reports")?
            .iter()
            .enumerate()
        {
            let name = e["result"].as_str().context("Missing result filename")?;
            if Path::new(name).components().count() != 1
                || !dir.join("measurements").join(name).is_file()
                || !dir
                    .join("optimization/cache")
                    .join(format!("{i:03}.bin"))
                    .is_file()
            {
                return Ok(false);
            }
        }
        Ok(true)
    })();
    check.unwrap_or(false)
}
fn sources(scan: &Path) -> Result<Vec<String>> {
    let s = read_json(scan.join("summary.json"))?;
    s["files"]
        .as_array()
        .context("Missing measured file list")?
        .iter()
        .map(|e| {
            e["source"]
                .as_str()
                .map(str::to_owned)
                .context("Missing source filename")
        })
        .collect()
}
fn run(args: Args) -> Result<i32> {
    let Some(inv) = selected_inventory(&args)? else {
        return Ok(0);
    };
    let output = analysis::output_path(&args.output)?;
    analysis::ensure_separate(&inv.root, &output)?;
    ensure!(
        !inv.files.is_empty(),
        "No FBX files in the selected folders"
    );
    let algorithm = algorithm_signature()?;
    let groups = analysis::city_inventories(&inv)?;
    let prepared: Vec<_> = groups
        .iter()
        .map(|(city, i)| {
            let (dir, sig) = preparation_directory(&output, city, i, args.samples, &algorithm)?;
            Ok((city.clone(), dir, sig))
        })
        .collect::<Result<_>>()?;
    let mode = if args.cross_map {
        "cross_map"
    } else if args.measurements_only {
        "measurements"
    } else {
        "prepare_maps"
    };
    let signature = analysis::digest(
        &json!({"inventory":inv.portable_snapshot(),"samples":args.samples,"neighbors":if args.cross_map{args.neighbors}else{20},"algorithm":algorithm,"mode":mode}),
    )?;
    let dir = output.join(format!("{}_{}", mode, &signature[..20]));
    let availability: Vec<_> = prepared
        .iter()
        .map(|(city, d, s)| json!({"city":city,"directory":d,"prepared":ready(d,s)}))
        .collect();
    if args.plan {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"mode":"plan_only_no_analysis","operation":mode,"root":inv.root,"source_folders":inv.source_folders,"cities":inv.cities,"fbx_total":inv.files.len(),"blend_without_fbx":inv.blend_without_fbx,"run_directory":dir,"total_budget_hours":args.seconds/3600.,"cross_city_comparison":args.cross_map,"maps":availability})
            )?
        );
        return Ok(0);
    }
    if args.cross_map {
        let missing: Vec<_> = prepared
            .iter()
            .filter(|(_, d, s)| !ready(d, s))
            .map(|(c, _, _)| c.clone())
            .collect();
        ensure!(
            missing.is_empty(),
            "These selected maps need preparation first: {}. Run Run-CityAnalysis, then Run-CrossMapComparison",
            missing.join(", ")
        );
    }
    fs::create_dir_all(&output)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(output.join("analysis.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("Another analysis is already using this output directory")?;
    let optimizer = args
        .optimizer
        .clone()
        .unwrap_or(std::env::current_exe()?.with_file_name(if cfg!(windows) {
            "city-optimize.exe"
        } else {
            "city-optimize"
        }));
    if !args.measurements_only {
        ensure!(
            optimizer.is_file(),
            "Optimizer missing: {}",
            optimizer.display()
        );
    }
    fs::create_dir_all(&dir)?;
    analysis::atomic_json(&dir.join("input_snapshot.json"), &inv.portable_snapshot())?;
    analysis::atomic_json(
        &output.join("latest-run.json"),
        &json!({"mode":mode,"run_directory":dir,"root":inv.root,"signature":signature,"progress":dir.join("progress.json"),"results":dir.join("summary.json")}),
    )?;
    let _awake = windows::Awake::new(!args.allow_sleep);
    let control = Control {
        start: Instant::now(),
        seconds: args.seconds,
        stop: analysis::signal()?,
    };
    let mut display = Display::new(&inv, &dir, args.seconds)?;
    display.state["mode"] = json!(mode);
    display.message(&format!(
        "Выбрано {} карт, {} FBX; режим: {mode}. Остальные папки не обрабатываются.",
        inv.cities.len(),
        inv.files.len()
    ))?;
    display.draw(true)?;
    let outcome = (|| -> Result<i32> {
        let mut summary = json!({"mode":mode,"root":inv.root,"source_folders":inv.source_folders,"cities":inv.cities,"fbx_files":inv.files.len(),"source_assets_modified":false,"unreal_started":false,"export_started":false,"cross_city_comparison":args.cross_map,"matching_started":args.cross_map,"maps":[]});
        if args.cross_map {
            let dirs: Vec<_> = prepared
                .iter()
                .map(|(c, d, _)| (c.clone(), d.clone()))
                .collect();
            display.state["measurement_files_done"] = json!(inv.files.len());
            let scan = dir.join("measurements");
            let optdir = dir.join("optimization");
            let merged = analysis::merge_prepared(
                &inv,
                &dirs,
                &scan,
                Some(&optdir.join("cache")),
                &mut |e| {
                    let _ = display.event(e, true);
                },
            )?;
            display.state["measured_objects"] = merged["counts"]["measured"].clone();
            display.state["unmeasured_objects"] = merged["counts"]["unmeasured"].clone();
            display.state["file_errors"] = json!(merged["errors"].as_array().unwrap().len());
            for (city, d, _) in &prepared {
                let s = read_json(d.join("measurements/summary.json"))?;
                display.state["cities"][city]["measured_files"] =
                    json!(s["files"].as_array().unwrap().len());
                display.state["cities"][city]["file_errors"] =
                    json!(s["errors"].as_array().unwrap().len());
            }
            display.native_sources = sources(&scan)?;
            display.native_total = display.native_sources.len();
            if !control.active() {
                summary["status"] = json!("partial_assembly");
                analysis::atomic_json(&dir.join("summary.json"), &summary)?;
                display.finish("partial — продолжение той же командой")?;
                return Ok(2);
            }
            let result = optimize(
                &optimizer,
                &scan,
                &optdir,
                &args,
                &control,
                &mut display,
                false,
                true,
            )?;
            let done = result["status"] == "complete_bounded_candidate_search";
            let errors = merged["errors"].as_array().unwrap().len()
                + inv.blend_without_fbx.len()
                + inv.skipped_links.len();
            summary["maps"] = json!(dirs);
            summary["measurement_summary"] = json!(scan.join("summary.json"));
            summary["fbx_geometry_read"] = json!(false);
            summary["optimization"] = result;
            summary["status"] = json!(if !done {
                "partial_optimization"
            } else if errors > 0 {
                "complete_with_source_errors"
            } else {
                "complete"
            });
            summary["elapsed_seconds"] = json!(control.start.elapsed().as_secs_f64());
            analysis::atomic_json(&dir.join("summary.json"), &summary)?;
            if done {
                analysis::atomic_json(&dir.join("last-complete-summary.json"), &summary)?;
            }
            display.finish(summary["status"].as_str().unwrap())?;
            return Ok(if !done {
                2
            } else if errors > 0 {
                3
            } else {
                0
            });
        }
        let (
            mut files_done,
            mut extracted_done,
            mut errors_done,
            mut measured_done,
            mut unknown_done,
            mut reused_done,
            mut primitives,
            mut unique,
        ) = (
            0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize,
        );
        let mut completed = Vec::<(String, PathBuf)>::new();
        let mut map_stats = Vec::new();
        let mut partial = false;
        for ((city, city_inv), (_, city_dir, city_sig)) in groups.iter().zip(&prepared) {
            if !control.active() {
                partial = true;
                break;
            }
            fs::create_dir_all(city_dir)?;
            let scan = city_dir.join("measurements");
            let healthy = ready(city_dir, city_sig)
                && read_json(scan.join("summary.json"))?["errors"]
                    .as_array()
                    .unwrap()
                    .is_empty();
            if healthy && !args.measurements_only {
                let s = read_json(scan.join("summary.json"))?;
                let opt = read_json(city_dir.join("optimization/summary.json"))?;
                let n = s["files"].as_array().unwrap().len();
                files_done += city_inv.files.len();
                extracted_done += n;
                reused_done += n;
                measured_done += s["counts"]["measured"].as_u64().unwrap_or(0) as usize;
                unknown_done += s["counts"]["unmeasured"].as_u64().unwrap_or(0) as usize;
                primitives += opt["primitive_buildings"].as_u64().unwrap_or(0) as usize;
                unique += opt["scale_equivalent_unique_meshes"].as_u64().unwrap_or(0) as usize;
                display.state["cities"][city]["measured_files"] = json!(city_inv.files.len());
                display.state["cities"][city]["extracted_files"] = json!(n);
                display.message(&format!("{city}: готовая подготовка использована повторно"))?;
            } else {
                let mut dashboard_error = None;
                let m = analysis::scan(city_inv, &scan, &control, args.workers, &mut |mut e| {
                    if let Some(n) = e["files_done"].as_u64() {
                        e["files_done"] = json!(files_done + n as usize);
                    }
                    e["files_total"] = json!(inv.files.len());
                    if e["phase"] == "measured_file" {
                        for (key, base) in [
                            ("measured", measured_done),
                            ("unmeasured", unknown_done),
                            ("file_errors", errors_done),
                        ] {
                            if let Some(n) = e[key].as_u64() {
                                e[key] = json!(base + n as usize);
                            }
                        }
                    }
                    if let Err(error) = display.event(e, true) {
                        dashboard_error = Some(error);
                        control
                            .stop
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                })?;
                if let Some(error) = dashboard_error {
                    return Err(error);
                }
                reused_done += m.reused;
                errors_done += m.file_errors;
                measured_done += m.measured;
                unknown_done += m.unmeasured;
                if !m.complete {
                    partial = true;
                    break;
                }
                files_done += city_inv.files.len();
                ensure!(
                    analysis::inventory_selected(&inv.root, &city_inv.source_folders)? == *city_inv,
                    "Selected sources changed while preparing {city}"
                );
                if !args.measurements_only {
                    if !control.active() {
                        partial = true;
                        break;
                    }
                    display.native_sources = sources(&scan)?;
                    display.native_base = extracted_done;
                    display.native_total = inv.files.len() - errors_done;
                    display.native_primitive_base = primitives;
                    display.native_unique_base = unique;
                    let opt = optimize(
                        &optimizer,
                        &scan,
                        &city_dir.join("optimization"),
                        &args,
                        &control,
                        &mut display,
                        true,
                        false,
                    )?;
                    if opt["status"] != "prepared" {
                        partial = true;
                        break;
                    }
                    extracted_done += display.native_sources.len();
                    primitives += opt["primitive_buildings"].as_u64().unwrap_or(0) as usize;
                    unique += opt["scale_equivalent_unique_meshes"].as_u64().unwrap_or(0) as usize;
                    analysis::atomic_json(
                        &city_dir.join("prepared.json"),
                        &json!({"signature":city_sig,"city":city,"input_snapshot":city_inv.portable_snapshot(),"samples":args.samples,"algorithm":algorithm,"matching_started":false}),
                    )?;
                }
            }
            completed.push((city.clone(), city_dir.clone()));
            map_stats.push(json!({"city":city,"directory":city_dir,"status":if args.measurements_only{"measurements_complete"}else{"prepared"}}));
            summary["maps"] = json!(map_stats);
            summary["status"] = json!("preparing");
            analysis::atomic_json(&dir.join("summary.json"), &summary)?;
            display.state["measurement_files_done"] = json!(files_done);
            display.state["extraction_files_done"] = json!(extracted_done);
            display.state["extraction_files_total"] = json!(inv.files.len() - errors_done);
            display.state["measured_objects"] = json!(measured_done);
            display.state["unmeasured_objects"] = json!(unknown_done);
            display.state["file_errors"] = json!(errors_done);
            display.state["primitives"] = json!(primitives);
            display.state["unique_meshes"] = json!(unique);
            display.draw(true)?;
        }
        analysis::atomic_json(
            &dir.join("measurement_stage.json"),
            &json!({"complete":!partial,"file_errors":errors_done,"reused_files":reused_done,"measured":measured_done,"unmeasured":unknown_done}),
        )?;
        summary["maps"] = json!(map_stats);
        summary["matching_started"] = json!(false);
        summary["global_comparison_launcher"] =
            json!(building_dedup::paths::world_root().join("Tools/Run-CrossMapComparison.cmd"));
        if partial {
            summary["status"] = json!("partial_preparation");
            analysis::atomic_json(&dir.join("summary.json"), &summary)?;
            display.finish("partial — запустите ту же команду для продолжения")?;
            return Ok(2);
        }
        let merged = analysis::merge_prepared(
            &inv,
            &completed,
            &dir.join("measurements"),
            None,
            &mut |e| {
                let _ = display.event(e, true);
            },
        )?;
        summary["measurement_summary"] = json!(dir.join("measurements/summary.json"));
        summary["per_map_unique_meshes_sum"] = json!(unique);
        summary["source_file_errors"] = json!(errors_done);
        let warnings = merged["errors"].as_array().unwrap().len()
            + inv.blend_without_fbx.len()
            + inv.skipped_links.len();
        summary["status"] = json!(if args.measurements_only {
            if warnings > 0 {
                "measurements_complete_with_source_errors"
            } else {
                "measurements_complete"
            }
        } else if warnings > 0 {
            "prepared_with_source_errors"
        } else {
            "prepared"
        });
        summary["elapsed_seconds"] = json!(control.start.elapsed().as_secs_f64());
        analysis::atomic_json(&dir.join("summary.json"), &summary)?;
        analysis::atomic_json(&dir.join("last-complete-summary.json"), &summary)?;
        display.finish(summary["status"].as_str().unwrap())?;
        Ok(if warnings > 0 { 3 } else { 0 })
    })();
    if let Err(e) = &outcome {
        let _ = display.message(&format!("ОШИБКА: {e:#}"));
        let _ = display.finish("failed — см. console.log");
        let _ = analysis::atomic_json(
            &dir.join("failure.json"),
            &json!({"error":format!("{e:#}"),"time_unix":SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs()}),
        );
    }
    outcome
}
fn main() {
    match Args::parse().and_then(run) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("ERROR: {e:#}");
            std::process::exit(1)
        }
    }
}
