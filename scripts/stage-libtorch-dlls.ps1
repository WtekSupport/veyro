# Stage libtorch runtime DLLs (Silero TE / tch) next to veyro.exe and for Tauri bundle resources.

param(
    [Parameter(Mandatory = $true)]
    [string]$RepoRoot,

    [ValidateSet("debug", "release", "release-dist")]
    [string]$Profile = "release",

    [switch]$Required
)

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "ensure-cargo-target.ps1")

$targetRoot = $env:CARGO_TARGET_DIR
$profileDir = Join-Path $targetRoot $Profile
$buildRoot = Join-Path $profileDir "build"
$binariesDir = Join-Path (Join-Path $RepoRoot "src-tauri") "binaries"
$triple = "x86_64-pc-windows-msvc"

function Get-LibtorchLibDir {
    if ($env:LIBTORCH) {
        $fromEnv = Join-Path $env:LIBTORCH "lib"
        if (Test-Path $fromEnv) {
            return $fromEnv
        }
    }
    $portable = Join-Path $RepoRoot ".tools\libtorch\libtorch\lib"
    if (Test-Path $portable) {
        return $portable
    }
    if (-not (Test-Path $buildRoot)) {
        return $null
    }
    $torchBuild = Get-ChildItem $buildRoot -Directory -Filter "torch-sys-*" -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 1
    if (-not $torchBuild) {
        return $null
    }
    $libDir = Join-Path $torchBuild.FullName "out\libtorch\libtorch\lib"
    if (Test-Path $libDir) {
        return $libDir
    }
    return $null
}

if ($IsWindows -or $env:OS -like "*Windows*") {
    & (Join-Path $PSScriptRoot "ensure-intel-mkl-redist.ps1") -RepoRoot $RepoRoot
}

$libDir = Get-LibtorchLibDir
if (-not $libDir) {
    if ($Required) {
        Write-Error "libtorch lib folder not found under $buildRoot (build with silero-te feature first)."
    }
    return
}

New-Item -ItemType Directory -Force -Path $binariesDir | Out-Null
New-Item -ItemType Directory -Force -Path $profileDir | Out-Null

$stagedLibtorchPattern = '^(c10|torch|torch_cpu|torch_global_deps|fbgemm|asmjit|fbjni|uv|libiomp5md|libiompstubs5md|pytorch_jni|mkl)'
$mklDispatchDir = Join-Path $RepoRoot ".tools\mkl-dispatch"

$depsDir = Join-Path $profileDir "deps"
New-Item -ItemType Directory -Force -Path $depsDir | Out-Null

function Copy-FileIfChanged {
    param(
        [Parameter(Mandatory = $true)][IO.FileInfo]$Src,
        [Parameter(Mandatory = $true)][string]$DestPath
    )
    if (Test-Path -LiteralPath $DestPath) {
        $dst = Get-Item -LiteralPath $DestPath
        if ($dst.Length -eq $Src.Length -and $dst.LastWriteTimeUtc -eq $Src.LastWriteTimeUtc) {
            return $false
        }
    }
    Copy-Item -LiteralPath $Src.FullName -Destination $DestPath -Force
    return $true
}

$expectedBundleNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)

function Stage-LibtorchDll {
    param([Parameter(Mandatory = $true)][IO.FileInfo]$SrcFile)
    $name = $SrcFile.Name
    $base = [IO.Path]::GetFileNameWithoutExtension($name)
    $bundleName = "$base-$triple.dll"
    [void]$expectedBundleNames.Add($bundleName)

    $anyCopied = $false
    if (Copy-FileIfChanged -Src $SrcFile -DestPath (Join-Path $profileDir $name)) { $anyCopied = $true }
    if (Copy-FileIfChanged -Src $SrcFile -DestPath (Join-Path $depsDir $name)) { $anyCopied = $true }
    if (Copy-FileIfChanged -Src $SrcFile -DestPath (Join-Path $binariesDir $bundleName)) { $anyCopied = $true }
    return $anyCopied
}

$copied = 0
$total = 0
foreach ($dll in Get-ChildItem $libDir -Filter "*.dll" -File) {
    $total++
    if (Stage-LibtorchDll $dll) { $copied++ }
}

if (Test-Path $mklDispatchDir) {
    foreach ($dll in Get-ChildItem $mklDispatchDir -Filter "mkl*.dll" -File -ErrorAction SilentlyContinue) {
        $total++
        if (Stage-LibtorchDll $dll) { $copied++ }
    }
}

Get-ChildItem $binariesDir -Filter "*-$triple.dll" -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -match $stagedLibtorchPattern -and -not $expectedBundleNames.Contains($_.Name) } |
    Remove-Item -Force

if ($Required -and $total -eq 0) {
    Write-Error "No libtorch DLLs under $libDir"
}

if ($copied -gt 0 -and $env:VEYRO_DEV_VERBOSE -eq "1") {
    Write-Host "Staged $copied libtorch/MKL DLL(s) for $Profile"
}
