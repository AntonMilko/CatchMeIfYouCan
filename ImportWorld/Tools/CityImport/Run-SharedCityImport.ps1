[CmdletBinding(DefaultParameterSetName='Batch')]
param(
    [Parameter(Mandatory, ParameterSetName='Batch')] [string]$ManifestRoot,
    [Parameter(Mandatory, ParameterSetName='Single')] [string]$Manifest,
    [string]$EngineDir = $env:IMPORTWORLD_UE_ROOT,
    [Parameter(ParameterSetName='Batch')] [string[]]$Maps
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
if (-not $EngineDir) { $EngineDir = Join-Path $env:ProgramFiles 'Epic Games/UE_5.8' }
$editor = Join-Path $EngineDir 'Engine/Binaries/Win64/UnrealEditor-Cmd.exe'
$driver = Join-Path $PSScriptRoot 'import_shared_city.py'
$projectFile = Join-Path $project 'CatchMeIfYouCan.uproject'
if ($Manifest) {
    $entryFile = Get-Item -LiteralPath $Manifest
    $entries = @([pscustomobject]@{ file = $entryFile; map = $null; expected = $null })
} else {
    $ManifestRoot = (Resolve-Path -LiteralPath $ManifestRoot).Path
    $index = Get-Content -LiteralPath (Join-Path $ManifestRoot 'cities.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $entries = @($index.cities | Sort-Object { $_.statistics.instances })
    if ($Maps) {
        $entries = @($entries | Where-Object { (Split-Path $_.map -Leaf) -in $Maps })
        if ($entries.Count -ne $Maps.Count) { throw 'Some selected maps are absent from cities.json' }
    }
    $entries = @($entries | ForEach-Object {
        $file = Get-Item -LiteralPath (Join-Path $ManifestRoot "$(Split-Path $_.map -Leaf)/manifest.json")
        [pscustomobject]@{ file = $file; map = $_.map; expected = $_.statistics.instances }
    })
}
if (Get-Process UnrealEditor,UnrealEditor-Cmd -ErrorAction SilentlyContinue) {
    throw 'Close Unreal Editor before importing shared city manifests'
}
if (-not (Test-Path -LiteralPath $editor -PathType Leaf)) { throw "Editor commandlet missing at $editor" }

foreach ($entry in $entries) {
    $manifestFile = $entry.file
    $folder = $manifestFile.DirectoryName
    $mapName = $manifestFile.Directory.Name
    $reportPath = Join-Path $folder 'import-report.json'
    $mapFile = Join-Path $project "Content/ThirdPerson/Maps/$mapName.umap"
    if ($entry.map -and (Test-Path -LiteralPath $reportPath) -and (Test-Path -LiteralPath $mapFile)) {
        $reportFile = Get-Item -LiteralPath $reportPath
        $report = Get-Content -LiteralPath $reportPath -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($report.success -and $report.map -eq $entry.map -and
            $reportFile.LastWriteTimeUtc -ge $manifestFile.LastWriteTimeUtc -and
            $reportFile.LastWriteTimeUtc -ge (Get-Item -LiteralPath $mapFile).LastWriteTimeUtc) {
            Write-Host "$mapName is already verified."
            continue
        }
    }
    $log = Join-Path $folder 'unreal-import.log'
    $env:CITY_IMPORT_MANIFEST = $manifestFile.FullName
    if ($entry.map) { Write-Host "Importing $mapName ($($entry.expected) instances). Log: $log" }
    else { Write-Host "Importing $($manifestFile.Name). Log: $log" }
    $arguments = '"{0}" -EnablePlugins=PythonScriptPlugin,EditorScriptingUtilities -ddc=InstalledNoZenLocalFallback -NoAsyncLoadingThread -SCCProvider=None -run=pythonscript -script="{1}" -NullRHI -Unattended -NoSplash -NoSound -abslog="{2}"' -f $projectFile,$driver,$log
    $started = [DateTime]::UtcNow
    $process = Start-Process -FilePath $editor -ArgumentList $arguments -WindowStyle Hidden -WorkingDirectory $project -PassThru
    while (-not $process.WaitForExit(10000)) {
        if (Test-Path -LiteralPath $log) {
            $progress = Get-Content -LiteralPath $log -Tail 30 | Select-String -SimpleMatch 'CITY_PROGRESS'
            if ($progress) { Write-Host ($progress | Select-Object -Last 1).Line }
        }
    }
    if (-not (Test-Path -LiteralPath $reportPath)) { throw "$mapName produced no verification report (editor exit $($process.ExitCode)). See $log" }
    $result = Get-Content -LiteralPath $reportPath -Raw -Encoding UTF8 | ConvertFrom-Json
    if (-not $result.success -or (Get-Item -LiteralPath $reportPath).LastWriteTimeUtc -lt $started -or
        ($entry.map -and ($result.map -ne $entry.map -or $result.verified.instances -ne $entry.expected))) {
        throw "$mapName failed verification. See $reportPath"
    }
    Write-Host "$($result.map) verified: $($result.verified.instances) instances."
}
