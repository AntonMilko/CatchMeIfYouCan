param(
    [ValidateRange(0.01, 12)] [double]$Hours = 6,
    [ValidateRange(1, 32)] [int]$Workers = 4
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$targetPath = Join-Path $projectRoot 'Saved\BuildingDedupRustBuild'
$binaryPath = Join-Path $targetPath 'release\city-optimize.exe'
$scanPath = Join-Path $projectRoot 'Saved\BoxScanner\20261203_200347_688090'
$workPath = Join-Path $projectRoot 'Saved\BuildingDedupRust\saint_petersburg_3m_v2'
try {
    $Host.UI.RawUI.WindowTitle = 'Saint-Petersburg - Rust V2 primitives and scaled shape reuse'
    $buildInputs = @(Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot 'src') -Filter '*.rs' -File -Recurse)
    $buildInputs += Get-Item -LiteralPath (Join-Path $PSScriptRoot 'Cargo.toml'), (Join-Path $PSScriptRoot 'Cargo.lock')
    $needsBuild = -not (Test-Path -LiteralPath $binaryPath -PathType Leaf)
    if (-not $needsBuild) {
        $binaryTime = (Get-Item -LiteralPath $binaryPath).LastWriteTimeUtc
        $needsBuild = @($buildInputs | Where-Object { $_.LastWriteTimeUtc -gt $binaryTime }).Count -gt 0
    }
    if ($needsBuild) {
        $cargoPath = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
        if (-not (Test-Path -LiteralPath $cargoPath -PathType Leaf)) { $cargoPath = (Get-Command cargo -ErrorAction Stop).Source }
        $env:Path = (Split-Path $cargoPath -Parent) + ';' + $env:Path
        $env:CARGO_TARGET_DIR = $targetPath
        & $cargoPath build --release --locked --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml') --bin city-optimize
        if ($LASTEXITCODE -ne 0) { throw 'Rust V2 release build failed' }
    }
    $budgetSeconds = [math]::Floor($Hours * 3600)
    & $binaryPath --scan $scanPath --work $workPath --neighbors 20 --samples 64 --workers $Workers --seconds $budgetSeconds
    Write-Host "`nExit code: $LASTEXITCODE"
    Write-Host "Results and checkpoints: $workPath"
} catch { Write-Host $_ -ForegroundColor Red }
Read-Host "`nFinished. Press ENTER to close this window"
