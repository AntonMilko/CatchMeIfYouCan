param(
    [string]$Root, [string]$OutputRoot,
    [string[]]$Folders, [string]$FolderList, [switch]$All,
    [ValidateRange(0.000001,240)] [double]$Hours = 12,
    [ValidateRange(1,32)] [int]$Workers = 4,
    [ValidateRange(1,100)] [int]$Neighbors = 20,
    [ValidateRange(16,512)] [int]$Samples = 64,
    [switch]$PlanOnly, [switch]$NoPause, [switch]$AllowSleep
)
# Prepare only the explicitly selected folders with the native Rust pipeline.
$options = @{} + $PSBoundParameters
$options.MeasurementsOnly = $true
& (Join-Path (Split-Path $PSScriptRoot -Parent) 'Run-CityAnalysis.ps1') @options
exit $LASTEXITCODE
