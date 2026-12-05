# Start this script in a separate console. Source files are never modified.
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$scannerPath = Join-Path $PSScriptRoot 'scan_boxes.py'
try {
    $pythonCommand = Get-Command python -ErrorAction Stop
    & $pythonCommand.Source -u $scannerPath --root (Join-Path $projectRoot 'ArtSource') --output (Join-Path $projectRoot 'Saved\BoxScanner')
    $scanExitCode = $LASTEXITCODE
    Write-Host "`nScanner exit code: $scanExitCode"
} catch {
    Write-Host $_ -ForegroundColor Red
}
# Always keep the window open on success and failure; no launch confirmation.
Read-Host '`nFinished. Press ENTER to close this window'
