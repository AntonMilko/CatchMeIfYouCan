param(
    [string]$Root, [string]$OutputRoot,
    [string[]]$Folders, [string]$FolderList, [switch]$All,
    [ValidateRange(0.000001,240)] [double]$Hours = 12,
    [ValidateRange(1,32)] [int]$Workers = 4,
    [ValidateRange(1,100)] [int]$Neighbors = 20,
    [ValidateRange(16,512)] [int]$Samples = 64,
    [switch]$PlanOnly, [switch]$NoPause, [switch]$AllowSleep
)
# Separate final comparison. Requires prepared selected maps; never starts preparation.
$options = @{} + $PSBoundParameters
$options.CrossMap = $true
& (Join-Path $PSScriptRoot 'Run-CityAnalysis.ps1') @options
exit $LASTEXITCODE
