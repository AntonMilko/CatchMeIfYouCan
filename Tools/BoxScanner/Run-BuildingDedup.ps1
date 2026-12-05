# Re-running this launcher resumes the same checkpoint database.
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$scannerPath = Join-Path $PSScriptRoot 'scan_duplicates.py'
$scanPath = Join-Path $projectRoot 'Saved\BoxScanner\20261203_200347_688090'
$workPath = Join-Path $projectRoot 'Saved\BuildingDedup\saint_petersburg_3m_v1'
try {
    $Host.UI.RawUI.WindowTitle = 'Saint-Petersburg - Building deduplication (resumable)'
    $pythonCommand = Get-Command python -ErrorAction Stop
    & $pythonCommand.Source -u $scannerPath --scan $scanPath --work $workPath --cube-tolerance-m 3 --review-radius-m 3 --workers 4 --samples 96 --batch-size 32
    Write-Host "`nScanner exit code: $LASTEXITCODE"
    Write-Host "Results: $workPath"
} catch {
    Write-Host $_ -ForegroundColor Red
}
Read-Host "`nFinished. Press ENTER to close this window"
