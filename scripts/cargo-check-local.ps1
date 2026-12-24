$ErrorActionPreference = "Stop"
$repoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Set-Location $repoRoot
& (Join-Path $PSScriptRoot "ensure-cmake.ps1")
$cmakeBin = Join-Path (Join-Path (Join-Path $repoRoot ".tools") "cmake") "bin"
if (Test-Path (Join-Path $cmakeBin "cmake.exe")) {
    $env:PATH = "$cmakeBin;$env:PATH"
}
. (Join-Path $PSScriptRoot "ensure-rust-path.ps1")
. (Join-Path $PSScriptRoot "ensure-libclang.ps1")
. (Join-Path $PSScriptRoot "ensure-cargo-target.ps1")
. (Join-Path $PSScriptRoot "resolve-local-features.ps1")
$features = Resolve-LocalFeatures -RepoRoot $repoRoot
$cargoJobs = Set-LlamaCppBuildParallelism -RepoRoot $repoRoot
Write-Host "CARGO_TARGET_DIR=$env:CARGO_TARGET_DIR"
Write-Host "features=$features | cargoJobs=$cargoJobs"
Enable-DiarizationBlasLink -RepoRoot $repoRoot -Features $features
Push-Location (Join-Path $repoRoot "src-tauri")
try {
    cargo check @((Get-CargoFeatureArgs -Features $features)) -j $cargoJobs
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
