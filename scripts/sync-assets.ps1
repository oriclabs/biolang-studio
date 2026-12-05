param(
    [string]$BiolangRepo = "..\biolang"
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$SourceRoot = Resolve-Path (Join-Path $RepoRoot $BiolangRepo)

$ExamplesDest = Join-Path $RepoRoot "assets\examples"
if (Test-Path $ExamplesDest) {
    Remove-Item -Recurse -Force $ExamplesDest
}
Copy-Item -Recurse (Join-Path $SourceRoot "examples") $ExamplesDest

$MetaSrc = Join-Path $SourceRoot "desktop\src\generated\builtin-metadata.json"
$MetaDest = Join-Path $RepoRoot "assets\builtin-metadata.json"
Copy-Item -Force $MetaSrc $MetaDest

Write-Host "Synced examples and builtin-metadata.json from $SourceRoot"
