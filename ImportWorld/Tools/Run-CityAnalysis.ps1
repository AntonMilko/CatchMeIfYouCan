param(
    [string]$Root,
    [string]$OutputRoot,
    [string[]]$Folders,
    [string]$FolderList,
    [switch]$All,
    [ValidateRange(0.000001, 240)] [double]$Hours = 12,
    [ValidateRange(1, 32)] [int]$Workers = 4,
    [ValidateRange(1, 100)] [int]$Neighbors = 20,
    [ValidateRange(16, 512)] [int]$Samples = 64,
    [switch]$MeasurementsOnly,
    [switch]$CrossMap,
    [switch]$PlanOnly,
    [switch]$AllowSleep,
    [switch]$NoPause
)

$ErrorActionPreference = 'Stop'
$worldRoot = Split-Path $PSScriptRoot -Parent
$packageRoot = Join-Path $PSScriptRoot 'BuildingDedupRust'
$targetPath = Join-Path $worldRoot 'Build/Rust'
$analyzer = Join-Path $targetPath 'release/city-analyze.exe'
$optimizer = Join-Path $targetPath 'release/city-optimize.exe'
if (-not $Root) { $Root = Join-Path $worldRoot 'ArtSource' }
if (-not $OutputRoot) { $OutputRoot = Join-Path $worldRoot 'Results/CityAnalysis' }
$resultCode = 1
try {
    $Host.UI.RawUI.WindowTitle = if ($CrossMap) { 'Cross-map comparison - Rust - no export' } else { 'Selected maps - Rust preparation - no export' }
    if ($All -and ($Folders.Count -or $FolderList)) { throw 'Use -All OR -Folders/-FolderList.' }
    if ($Folders.Count -and $FolderList) { throw 'Use -Folders OR -FolderList.' }
    if (-not $All -and -not $Folders.Count -and -not $FolderList) { $FolderList = Join-Path $PSScriptRoot 'CityAnalysis.folders.txt' }
    $inputs = @(Get-ChildItem -LiteralPath (Join-Path $packageRoot 'src') -Filter '*.rs' -File -Recurse)
    $inputs += Get-Item -LiteralPath (Join-Path $packageRoot 'Cargo.toml'), (Join-Path $packageRoot 'Cargo.lock')
    $needsBuild = $false
    foreach ($binary in @($analyzer, $optimizer)) {
        if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { $needsBuild = $true; break }
        $built = (Get-Item -LiteralPath $binary).LastWriteTimeUtc
        if (@($inputs | Where-Object LastWriteTimeUtc -gt $built).Count) { $needsBuild = $true; break }
    }
    if ($needsBuild) {
        Write-Host 'Building native Rust analysis tools...'
        $cargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe'
        if (-not (Test-Path -LiteralPath $cargo -PathType Leaf)) { $cargo = (Get-Command cargo -ErrorAction Stop).Source }
        $env:Path = (Split-Path $cargo -Parent) + ';' + $env:Path
        $env:CARGO_TARGET_DIR = $targetPath
        & $cargo build --release --locked --manifest-path (Join-Path $packageRoot 'Cargo.toml') --bin city-analyze --bin city-optimize
        if ($LASTEXITCODE -ne 0) { throw 'Rust release build failed; analysis was not started.' }
    }
    $seconds = ($Hours * 3600).ToString('R', [System.Globalization.CultureInfo]::InvariantCulture)
    $nativeArgs = @('--root', $Root, '--output', $OutputRoot, '--workers', "$Workers", '--neighbors', "$Neighbors", '--samples', "$Samples", '--seconds', $seconds)
    if ($All) { $nativeArgs += '--all' }
    foreach ($folder in $Folders) { $nativeArgs += @('--folder', $folder) }
    if ($FolderList) { $nativeArgs += @('--folder-list', $FolderList) }
    if ($MeasurementsOnly) { $nativeArgs += '--measurements-only' }
    if ($CrossMap) { $nativeArgs += '--cross-map' }
    if ($PlanOnly) { $nativeArgs += '--plan' }
    if ($AllowSleep) { $nativeArgs += '--allow-sleep' }
    & $analyzer @nativeArgs
    $resultCode = $LASTEXITCODE
    Write-Host "`nExit code: $resultCode"
    if (-not $PlanOnly) { Write-Host "Latest run and progress: $(Join-Path $OutputRoot 'latest-run.json')" }
    if ($resultCode -eq 2) { Write-Host 'Time budget reached or interrupted. Run the same command to resume.' -ForegroundColor Yellow }
    elseif ($resultCode -eq 3) { Write-Host 'Finished with source errors. See the saved summaries and console.log.' -ForegroundColor Yellow }
    elseif ($resultCode -ne 0) { Write-Host 'Analysis failed. See the error and saved log above.' -ForegroundColor Red }
} catch {
    Write-Host $_ -ForegroundColor Red
    $resultCode = 1
} finally {
    if (-not $NoPause) { [void](Read-Host "`nFinished. Press ENTER to close this window") }
}
exit $resultCode
