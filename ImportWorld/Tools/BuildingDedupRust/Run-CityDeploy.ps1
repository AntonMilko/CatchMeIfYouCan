param(
    [double]$AreaMetres=4000,
    [string]$CenterMetres='0,0',
    [double]$CellMetres=256,
    [string]$EngineDir,
    [switch]$BuildEditor,
    [switch]$ExportOnly,
    [switch]$Full,
    [switch]$PlanOnly,
    [switch]$NoPause
)
$ErrorActionPreference='Stop'
$worldDir=(Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$projectDir=Split-Path $worldDir -Parent
if (-not $EngineDir) { $EngineDir=$env:IMPORTWORLD_UE_ROOT }
if (-not $EngineDir) { $EngineDir=Join-Path $env:ProgramFiles 'Epic Games/UE_5.8' }
$env:CARGO_TARGET_DIR=Join-Path $worldDir 'Build/Rust'
$cargoExe=Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe'
$env:Path=(Split-Path $cargoExe)+';'+$env:Path
$resultCode=1
$transcriptStarted=$false
try {
    if ($Full -and -not $PlanOnly) {
        $transcriptDir=Join-Path $worldDir 'Results/CityImport/SPB_Full_import'
        New-Item -ItemType Directory -Path $transcriptDir -Force | Out-Null
        Start-Transcript -Path (Join-Path $transcriptDir 'console.log') -Append | Out-Null
        $transcriptStarted=$true
        Write-Host 'FULL CITY IMPORT: all source tiles; existing terrain is retained.' -ForegroundColor Cyan
    }
    Push-Location $PSScriptRoot
    try {
        & $cargoExe build --release --locked --bin city-export --bin city-deploy
        if ($LASTEXITCODE -ne 0) { throw 'Rust build failed' }
    } finally { Pop-Location }
    if ($BuildEditor -and -not $PlanOnly) {
        & (Join-Path $engineDir 'Engine/Build/BatchFiles/Build.bat') CatchMeIfYouCanEditor Win64 Development "-Project=$projectDir/CatchMeIfYouCan.uproject" -WaitMutex -NoHotReloadFromIDE -NoUBA
        if ($LASTEXITCODE -ne 0) { throw 'Unreal module build failed' }
    }
    $deployArgs=@('--area-m',$AreaMetres.ToString([cultureinfo]::InvariantCulture),'--center-m',$CenterMetres,'--cell-m',$CellMetres.ToString([cultureinfo]::InvariantCulture),'--editor',(Join-Path $engineDir 'Engine/Binaries/Win64/UnrealEditor.exe'))
    if ($ExportOnly) { $deployArgs+='--export-only' }
    if ($Full) { $deployArgs+='--full' }
    if ($PlanOnly) { $deployArgs+='--plan' }
    & (Join-Path $env:CARGO_TARGET_DIR 'release/city-deploy.exe') @deployArgs
    $resultCode=$LASTEXITCODE
} catch { Write-Host $_ -ForegroundColor Red }
finally {
    Write-Host "Finished with exit code $resultCode"
    if($transcriptStarted){Stop-Transcript | Out-Null}
    if (-not $NoPause) { Read-Host 'Finished. Press Enter to close' | Out-Null }
}
exit $resultCode
