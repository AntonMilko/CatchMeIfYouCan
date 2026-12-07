param(
    [Parameter(Mandatory)] [string]$TerrainRoot,
    [string]$EngineDir = $env:IMPORTWORLD_UE_ROOT
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$TerrainRoot = (Resolve-Path -LiteralPath $TerrainRoot).Path
if (-not $EngineDir) { $EngineDir = Join-Path $env:ProgramFiles 'Epic Games/UE_5.8' }
$editor = Join-Path $EngineDir 'Engine/Binaries/Win64/UnrealEditor-Cmd.exe'
$driver = Join-Path $PSScriptRoot 'apply_shared_terrain.py'
$projectFile = Join-Path $project 'CatchMeIfYouCan.uproject'
$manifests = @(Get-ChildItem -LiteralPath $TerrainRoot -Filter terrain.json -File -Recurse)
if (!$manifests.Count) { throw "No terrain manifests under $TerrainRoot" }
if (Get-Process UnrealEditor,UnrealEditor-Cmd -ErrorAction SilentlyContinue) {
    throw 'Close Unreal Editor before importing terrain'
}

function Invoke-TerrainStage($pending, $mode, $log) {
    $env:CITY_TERRAIN_MANIFESTS = ConvertTo-Json -InputObject @($pending.FullName) -Compress
    $env:CITY_TERRAIN_MODE = $mode
    $arguments = '"{0}" -EnablePlugins=PythonScriptPlugin,EditorScriptingUtilities -ddc=InstalledNoZenLocalFallback -NoAsyncLoadingThread -SCCProvider=None -run=pythonscript -script="{1}" -NullRHI -Unattended -NoSplash -NoSound -abslog="{2}"' -f $projectFile,$driver,$log
    $started = [DateTime]::UtcNow
    $process = Start-Process -FilePath $editor -ArgumentList $arguments -WindowStyle Hidden -WorkingDirectory $project -PassThru
    while (-not $process.WaitForExit(10000)) {}
    foreach ($manifest in $pending) {
        $report = Join-Path $manifest.Directory.FullName 'terrain-report.json'
        if (!(Test-Path -LiteralPath $report) -or (Get-Item -LiteralPath $report).LastWriteTimeUtc -lt $started) {
            throw "No fresh report for $($manifest.Directory.Name). See $log"
        }
        $result = Get-Content -LiteralPath $report -Raw -Encoding UTF8 | ConvertFrom-Json
        if (!$result.success) { throw "$($manifest.Directory.Name) failed. See $report" }
        Write-Host "$($manifest.Directory.Name): $($result.verification.landscapes) Landscape tiles and $($result.verification.building_instances) building instances."
        $result
    }
}

$pending = @()
$moscow = $null
$verifyMoscow = $false
foreach ($manifest in $manifests | Sort-Object { $_.Directory.Name }) {
    $name = $manifest.Directory.Name
    $report = Join-Path $manifest.Directory.FullName 'terrain-report.json'
    if (Test-Path -LiteralPath $report) {
        $existing = Get-Content -LiteralPath $report -Raw -Encoding UTF8 | ConvertFrom-Json
        $map = Join-Path $project "Content/ThirdPerson/Maps/$name.umap"
        if ($existing.success -and (Test-Path -LiteralPath $map) -and
            (Get-Item -LiteralPath $report).LastWriteTimeUtc -ge $manifest.LastWriteTimeUtc -and
            (Get-Item -LiteralPath $report).LastWriteTimeUtc -ge (Get-Item -LiteralPath $map).LastWriteTimeUtc) {
            if ($name -eq 'Moscow' -and $existing.requires_package_verification) {
                $moscow = $manifest
                $verifyMoscow = $true
                continue
            }
            Write-Host "$name verified."
            continue
        }
    }
    if ($name -eq 'Moscow') { $moscow = $manifest } else { $pending += $manifest }
}

if ($pending.Count) {
    Write-Host "Applying terrain in $($pending.Directory.Name -join ', ')."
    [void](Invoke-TerrainStage $pending 'terrain' (Join-Path $TerrainRoot 'unreal-terrain-batch.log'))
}
if ($moscow) {
    if (!$verifyMoscow) {
        Write-Host 'Applying terrain in Moscow.'
        [void](Invoke-TerrainStage @($moscow) 'terrain' (Join-Path $moscow.Directory.FullName 'unreal-terrain.log'))
    }
    Write-Host 'Verifying the saved Moscow map.'
    [void](Invoke-TerrainStage @($moscow) 'verify-package' (Join-Path $moscow.Directory.FullName 'unreal-verify-package.log'))
}
