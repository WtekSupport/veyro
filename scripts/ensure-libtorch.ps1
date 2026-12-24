# Ensures LibTorch 2.3.0 (CPU) for silero-te / torch-sys is complete and sets LIBTORCH.
# Fixes partial OUT_DIR extracts that skip re-download when the directory already exists.

param(
    [Parameter(Mandatory = $true)]
    [string]$RepoRoot
)

$ErrorActionPreference = "Stop"

$torchVersion = "2.3.0"
$toolsDir = Join-Path $RepoRoot ".tools"
$libtorchRoot = Join-Path $toolsDir "libtorch\libtorch"
$libDir = Join-Path $libtorchRoot "lib"

function Get-LibtorchApiHeaderPath {
    return Join-Path $libtorchRoot "include\torch\csrc\api\include\torch\torch.h"
}

function Test-LibtorchReady {
    if (-not (Test-Path (Get-LibtorchApiHeaderPath))) {
        return $false
    }
    if (-not (Test-Path $libDir)) {
        return $false
    }
    $torchLib = Join-Path $libDir "torch.lib"
    if (-not (Test-Path $torchLib)) {
        $torchLib = Join-Path $libDir "torch_cpu.lib"
    }
    return Test-Path $torchLib
}

function Get-LibtorchDownloadUrl {
    if ($IsWindows -or $env:OS -like "*Windows*") {
        return "https://download.pytorch.org/libtorch/cpu/libtorch-win-shared-with-deps-$torchVersion%2Bcpu.zip"
    }
    if ($IsMacOS) {
        if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64" -or $env:CARGO_CFG_TARGET_ARCH -eq "aarch64") {
            return $null
        }
        return "https://download.pytorch.org/libtorch/cpu/libtorch-macos-x86_64-$torchVersion.zip"
    }
    return "https://download.pytorch.org/libtorch/cpu/libtorch-cxx11-abi-shared-with-deps-$torchVersion%2Bcpu.zip"
}

function Install-PortableLibtorch {
    $url = Get-LibtorchDownloadUrl
    if (-not $url) {
        throw @"
LibTorch auto-download is not supported on this platform/architecture.
Install PyTorch / LibTorch manually and set LIBTORCH to the directory that contains include/ and lib/.
"@
    }

    New-Item -ItemType Directory -Force -Path $toolsDir | Out-Null
    $zipName = "libtorch-$torchVersion.zip"
    $zipPath = Join-Path $toolsDir $zipName
    $staging = Join-Path $toolsDir "libtorch-staging"

    if (-not (Test-Path $zipPath)) {
        Write-Host "Downloading LibTorch $torchVersion (CPU)..."
        Invoke-WebRequest -Uri $url -OutFile $zipPath -UseBasicParsing
    }

    if (Test-Path $staging) {
        Remove-Item -Recurse -Force $staging
    }
    New-Item -ItemType Directory -Force -Path $staging | Out-Null
    Write-Host "Extracting LibTorch (this can take a minute)..."
    Expand-Archive -Path $zipPath -DestinationPath $staging -Force

    $top = Get-ChildItem -Path $staging -Directory | Select-Object -First 1
    if (-not $top) {
        throw "LibTorch archive was empty."
    }
    $extracted = Join-Path $top.FullName "libtorch"
    if (-not (Test-Path (Join-Path $extracted "include\torch\csrc\api\include\torch\torch.h"))) {
        $extracted = $top.FullName
    }
    if (-not (Test-Path (Join-Path $extracted "include\torch\csrc\api\include\torch\torch.h"))) {
        throw "LibTorch archive did not contain the C++ API headers (torch/csrc/api/include/torch/torch.h)."
    }

    $parent = Join-Path $toolsDir "libtorch"
    if (Test-Path $parent) {
        Remove-Item -Recurse -Force $parent
    }
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
    Move-Item -Path $extracted -Destination $libtorchRoot
    Remove-Item -Recurse -Force $staging

    if (-not (Test-LibtorchReady)) {
        throw "Portable LibTorch install failed at $libtorchRoot"
    }
}

function Remove-IncompleteTorchSysExtracts {
    . (Join-Path $PSScriptRoot "ensure-cargo-target.ps1")
    $targetRoot = $env:CARGO_TARGET_DIR
    foreach ($profile in @("debug", "release", "release-dist")) {
        $buildRoot = Join-Path (Join-Path $targetRoot $profile) "build"
        if (-not (Test-Path $buildRoot)) {
            continue
        }
        Get-ChildItem $buildRoot -Directory -Filter "torch-sys-*" -ErrorAction SilentlyContinue | ForEach-Object {
            $outLibtorch = Join-Path $_.FullName "out\libtorch"
            if (-not (Test-Path $outLibtorch)) {
                return
            }
            $outHeader = Join-Path $outLibtorch "libtorch\include\torch\csrc\api\include\torch\torch.h"
            if (-not (Test-Path $outHeader)) {
                Write-Warning "Removing incomplete torch-sys LibTorch extract: $outLibtorch"
                Remove-Item -Recurse -Force $outLibtorch
            }
        }
    }
}

if ($env:LIBTORCH) {
    $custom = $env:LIBTORCH
    $customHeader = Join-Path $custom "include\torch\csrc\api\include\torch\torch.h"
    if (Test-Path $customHeader) {
        Write-Host "Using LIBTORCH from environment: $custom"
        Remove-IncompleteTorchSysExtracts
        exit 0
    }
    Write-Warning "LIBTORCH is set but $customHeader is missing; falling back to portable install."
}

if (-not (Test-LibtorchReady)) {
    Install-PortableLibtorch
}

$env:LIBTORCH = (Resolve-Path $libtorchRoot).Path
Write-Host "LibTorch ready: LIBTORCH=$($env:LIBTORCH)"
Remove-IncompleteTorchSysExtracts
