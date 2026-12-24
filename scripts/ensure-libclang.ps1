# Ensures libclang.dll is available for bindgen (whisper-rs-sys / local Whisper builds).
# Sets $env:LIBCLANG_PATH in the current session when dot-sourced.

$ErrorActionPreference = "Stop"

$libclangVersion = "18.1.1"
$libclangWheelName = "libclang-$libclangVersion-py2.py3-none-win_amd64.whl"
$libclangWheelUrl = "https://files.pythonhosted.org/packages/0b/2d/3f480b1e1d31eb3d6de5e3ef641954e5c67430d5ac93b7fa7e07589576c7/$libclangWheelName"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$toolsDir = Join-Path $repoRoot ".tools"
$llvmBin = Join-Path (Join-Path $toolsDir "llvm") "bin"
$localDll = Join-Path $llvmBin "libclang.dll"

function Test-LibclangDir {
    param([string]$Dir)
    if ([string]::IsNullOrWhiteSpace($Dir) -or -not (Test-Path $Dir)) {
        return $false
    }
    return (Test-Path (Join-Path $Dir "libclang.dll")) -or (Test-Path (Join-Path $Dir "clang.dll"))
}

# 1. Respect existing LIBCLANG_PATH if valid.
if (Test-LibclangDir $env:LIBCLANG_PATH) {
    return
}

# 2. Check standard system locations.
$systemCandidates = @(
    "C:\Program Files\LLVM\bin",
    "C:\Program Files (x86)\LLVM\bin",
    "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Tools\Llvm\x64\bin",
    "C:\Program Files\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
)
foreach ($candidate in $systemCandidates) {
    if (Test-LibclangDir $candidate) {
        $env:LIBCLANG_PATH = $candidate
        Write-Host "Using system libclang: $candidate"
        return
    }
}

# 3. Use project-local portable copy under .tools/llvm/bin.
if (Test-LibclangDir $llvmBin) {
    $env:LIBCLANG_PATH = $llvmBin
    return
}

# 4. Download portable libclang.dll from PyPI wheel into .tools/llvm/bin.
Write-Host "Downloading portable libclang $libclangVersion into .tools\llvm\bin..."
New-Item -ItemType Directory -Force -Path $llvmBin | Out-Null
$wheelPath = Join-Path $toolsDir $libclangWheelName

try {
    if (-not (Test-Path $wheelPath)) {
        & curl.exe -fSL --retry 3 -o $wheelPath $libclangWheelUrl
        if ($LASTEXITCODE -ne 0) {
            throw "curl failed downloading libclang wheel (exit $LASTEXITCODE)"
        }
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($wheelPath)
    try {
        $entry = $zip.Entries | Where-Object { $_.Name -eq "libclang.dll" -or $_.Name -eq "clang.dll" } | Select-Object -First 1
        if (-not $entry) {
            $dlls = ($zip.Entries | Where-Object { $_.Name -like "*.dll" } | ForEach-Object { $_.FullName }) -join ", "
            throw "libclang.dll not found inside $libclangWheelName (dlls: $dlls)"
        }
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $localDll, $true)
    } finally {
        $zip.Dispose()
    }
} finally {
    if (Test-Path $wheelPath) {
        Remove-Item -Force $wheelPath -ErrorAction SilentlyContinue
    }
}

if (-not (Test-LibclangDir $llvmBin)) {
    throw "Failed to install portable libclang.dll into $llvmBin"
}

$env:LIBCLANG_PATH = $llvmBin
Write-Host "Installed portable libclang: $localDll"
