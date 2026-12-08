param(
    [Parameter(Mandatory)] [string]$City,
    [ValidatePattern('^[A-Za-z0-9][A-Za-z0-9_-]*$')] [string]$MapName,
    [string]$SourceRoot,
    [string]$Library,
    [string]$Output,
    [string]$EngineDir = $env:IMPORTWORLD_UE_ROOT,
    [string]$Python = 'py',
    [ValidateRange(1,32)] [int]$Workers = 4,
    [switch]$PlanOnly,
    [switch]$WithTerrain,
    [switch]$TerrainOnly
)

$ErrorActionPreference = 'Stop'
if (($TerrainOnly -and $WithTerrain) -or ($PlanOnly -and ($WithTerrain -or $TerrainOnly))) {
    throw 'Choose one of -PlanOnly, -WithTerrain or -TerrainOnly.'
}
$world = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
if (!$SourceRoot) { $SourceRoot = Join-Path $world 'ArtSource' }
if (!$Library) { $Library = Join-Path $world 'AssetLibrary/city-meshes.bin.gz' }
if (!$MapName) { $MapName = $City -replace '\s', '' }
if ($MapName -notmatch '^[A-Za-z0-9][A-Za-z0-9_-]*$' -or $MapName -eq 'Saint-Petersburg') {
    throw 'Give this city an Unreal map name with Latin letters, digits, hyphens or underscores.'
}
if (!$Output) { $Output = Join-Path $world "Results/CityImport/Incremental/$MapName" }
$SourceRoot = (Resolve-Path -LiteralPath $SourceRoot).Path
$Library = (Resolve-Path -LiteralPath $Library).Path
$toolRoot = Join-Path $world 'Tools/BuildingDedupRust'
$target = Join-Path $world 'Build/Rust'
$analyzer = Join-Path $target 'release/city-analyze.exe'
$optimizer = Join-Path $target 'release/city-optimize.exe'
$exporter = Join-Path $target 'release/city-export.exe'
$ground = Join-Path $target 'release/city-ground.exe'
$binaries = @($analyzer, $optimizer, $exporter)
$buildBins = @('--bin', 'city-analyze', '--bin', 'city-optimize', '--bin', 'city-export')
if ($WithTerrain -or $TerrainOnly) {
    & $Python -c 'import numpy, PIL'
    if ($LASTEXITCODE -ne 0) { throw 'Install numpy and Pillow for the selected Python.' }
    $binaries += $ground
    $buildBins += @('--bin', 'city-ground')
}

# Keep planning, the Unreal import and the catalogue update in one transaction for this library.
$lock = [IO.File]::Open("$Library.workflow.lock", 'OpenOrCreate', 'ReadWrite', 'None')
try {
    $latest = Get-ChildItem -LiteralPath (Join-Path $toolRoot 'src') -Filter '*.rs' -File -Recurse |
        Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    $inputs = @($latest) + @(Get-Item -LiteralPath (Join-Path $toolRoot 'Cargo.toml'), (Join-Path $toolRoot 'Cargo.lock'))
    $build = $binaries | Where-Object {
        $file = Get-Item -LiteralPath $_ -ErrorAction SilentlyContinue
        !$file -or @($inputs | Where-Object LastWriteTimeUtc -gt $file.LastWriteTimeUtc).Count
    }
    if ($build) {
        $previousTarget = $env:CARGO_TARGET_DIR
        try {
            $env:CARGO_TARGET_DIR = $target
            & cargo build --release --locked --manifest-path (Join-Path $toolRoot 'Cargo.toml') @buildBins
            if ($LASTEXITCODE -ne 0) { throw 'Rust city tools failed to build.' }
        } finally {
            $env:CARGO_TARGET_DIR = $previousTarget
        }
    }

    $analysis = Join-Path $world 'Results/CityAnalysis'
    $options = @('--root', $SourceRoot, '--folder', $City, '--output', $analysis, '--workers', "$Workers")
    $planText = & $analyzer @options --plan
    if ($LASTEXITCODE -ne 0) { throw "Could not locate FBX sources for $City." }
    $plan = ($planText -join "`n") | ConvertFrom-Json
    if ($plan.maps.Count -ne 1 -or $plan.blend_without_fbx.Count) { throw "Expected one city with complete FBX sources for $City." }
    if (!$plan.maps[0].prepared) {
        & $analyzer @options
        if ($LASTEXITCODE -ne 0) { throw "FBX preparation did not complete for $City." }
    }

    $manifest = Join-Path $Output 'manifest.json'
    if (!$TerrainOnly) {
        $previousThreads = $env:RAYON_NUM_THREADS
        try {
            $env:RAYON_NUM_THREADS = "$Workers"
            & $exporter --prepared-city $plan.maps[0].directory --map-name $MapName --root $SourceRoot --out $Output --library $Library
            if ($LASTEXITCODE -ne 0) { throw "Could not match and export $City." }
        } finally {
            $env:RAYON_NUM_THREADS = $previousThreads
        }
        if ($PlanOnly) { return }

        & (Join-Path $PSScriptRoot 'Run-SharedCityImport.ps1') -Manifest $manifest -EngineDir $EngineDir
        & $exporter --publish-city $Output --library $Library
        if ($LASTEXITCODE -ne 0) { throw "Unreal imported $City, but the asset library could not be saved." }
    }

    if ($WithTerrain -or $TerrainOnly) {
        $reportFile = Join-Path $Output 'import-report.json'
        $map = "/Game/ThirdPerson/Maps/$MapName"
        if (!(Test-Path -LiteralPath $reportFile) -or !(Test-Path -LiteralPath $manifest)) {
            throw "Import the buildings of $MapName before creating its Landscape."
        }
        $report = Get-Content -LiteralPath $reportFile -Raw -Encoding UTF8 | ConvertFrom-Json
        if (!$report.success -or $report.map -ne $map -or $report.expected.city -ne $City -or
            $report.manifest_sha256 -ne (Get-FileHash -LiteralPath $manifest -Algorithm SHA256).Hash) {
            throw "The building manifest for $MapName has no matching successful import report."
        }
        $terrain = Join-Path $world 'Results/CityTerrain/Incremental'
        $measurements = Join-Path $plan.maps[0].directory 'measurements'
        & $Python (Join-Path $PSScriptRoot 'prepare_shared_terrain.py') $measurements $manifest $terrain --source-root $SourceRoot
        if ($LASTEXITCODE -ne 0) { throw "Could not prepare the Landscape of $MapName." }
        & (Join-Path $PSScriptRoot 'Run-SharedCityTerrain.ps1') -TerrainRoot (Join-Path $terrain $MapName) -EngineDir $EngineDir
    }
} finally {
    $lock.Dispose()
}
