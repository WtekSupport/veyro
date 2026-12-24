# Regenerate src/generated/bindings.ts (no admin UAC — app manifest is requireAdministrator).
$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "C:\veyro-target" }
$exe = Join-Path $targetDir "debug\export-bindings.exe"
if (-not (Test-Path $exe)) {
  Push-Location (Join-Path $repoRoot "src-tauri")
  try {
    cargo build --no-default-features --bin export-bindings
  } finally {
    Pop-Location
  }
}
$env:__COMPAT_LAYER = "RunAsInvoker"
& $exe
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
