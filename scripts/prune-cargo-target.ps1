# Drops stale Cargo artifacts under CARGO_TARGET_DIR before a build (keeps current fingerprints).
# Uses `cargo sweep` when installed; otherwise built-in incremental / duplicate build-dir cleanup.

function Get-DirectorySizeBytes {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        return 0L
    }
    $sum = (Get-ChildItem -LiteralPath $Path -Recurse -File -ErrorAction SilentlyContinue |
        Measure-Object -Property Length -Sum).Sum
    if ($null -eq $sum) { return 0L }
    return [int64]$sum
}

function Remove-DirectoryIfExists {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        return 0L
    }
    $before = Get-DirectorySizeBytes -Path $Path
    Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction SilentlyContinue
    return $before
}

function Remove-StaleCargoBuildOutDirs {
    param(
        [Parameter(Mandatory = $true)][string]$BuildRoot
    )
    if (-not (Test-Path -LiteralPath $BuildRoot)) {
        return 0L
    }
    $freed = 0L
    $groups = Get-ChildItem -LiteralPath $BuildRoot -Directory -ErrorAction SilentlyContinue |
        ForEach-Object {
            $name = $_.Name
            if ($name -match '^(.*)-[0-9a-f]{16}$') {
                [PSCustomObject]@{ Prefix = $Matches[1]; Dir = $_ }
            } else {
                [PSCustomObject]@{ Prefix = $name; Dir = $_ }
            }
        } |
        Group-Object -Property Prefix

    foreach ($group in $groups) {
        $sorted = @($group.Group | Sort-Object { $_.Dir.LastWriteTimeUtc } -Descending)
        foreach ($entry in $sorted | Select-Object -Skip 1) {
            $freed += Remove-DirectoryIfExists -Path $entry.Dir.FullName
        }
    }
    return $freed
}

function Invoke-VeyroCargoTargetPruneFallback {
    param(
        [Parameter(Mandatory = $true)][string]$TargetDir,
        [int]$KeepDevLogs = 5,
        [int]$UnusedDays = 1,
        [switch]$IncludeIncremental
    )

    $freed = 0L
    foreach ($profile in @("debug", "release", "release-dist")) {
        if ($IncludeIncremental) {
            $freed += Remove-DirectoryIfExists -Path (Join-Path $TargetDir "$profile\incremental")
        }
        $freed += Remove-StaleCargoBuildOutDirs -BuildRoot (Join-Path $TargetDir "$profile\build")
    }

    $cutoff = (Get-Date).AddDays(-$UnusedDays)
    foreach ($profile in @("debug", "release", "release-dist")) {
        $deps = Join-Path $TargetDir "$profile\deps"
        if (-not (Test-Path -LiteralPath $deps)) { continue }
        Get-ChildItem -LiteralPath $deps -File -ErrorAction SilentlyContinue |
            Where-Object { $_.LastWriteTimeUtc -lt $cutoff } |
            ForEach-Object {
                $freed += $_.Length
                Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue
            }
    }

    $logs = Get-ChildItem -LiteralPath $TargetDir -Filter "tauri-dev-*.log" -File -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending
    if ($logs.Count -gt $KeepDevLogs) {
        foreach ($old in $logs | Select-Object -Skip $KeepDevLogs) {
            $freed += $old.Length
            Remove-Item -LiteralPath $old.FullName -Force -ErrorAction SilentlyContinue
        }
    }

    return $freed
}

function Format-PruneSize {
    param([int64]$Bytes)
    if ($Bytes -ge 1GB) {
        return "{0:N2} GiB" -f ($Bytes / 1GB)
    }
    if ($Bytes -ge 1MB) {
        return "{0:N1} MiB" -f ($Bytes / 1MB)
    }
    if ($Bytes -ge 1KB) {
        return "{0:N0} KiB" -f ($Bytes / 1KB)
    }
    return "$Bytes B"
}

function Invoke-VeyroCargoTargetPrune {
    param(
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        # Dev: keep deps + incremental; only trim duplicate build/* hashes and old logs.
        [switch]$DevSession
    )

    if ($env:VEYRO_SKIP_TARGET_PRUNE -eq "1") {
        Write-Host "Cargo target prune skipped (VEYRO_SKIP_TARGET_PRUNE=1)"
        return
    }

    $targetDir = $env:CARGO_TARGET_DIR
    if (-not $targetDir) {
        return
    }
    if (-not (Test-Path -LiteralPath $targetDir)) {
        return
    }

    if ($DevSession -and $env:VEYRO_PRUNE_EVERY_BUILD -ne "1") {
        Write-Host "Cargo target: dev quick trim (duplicate build dirs, logs). Full sweep: set VEYRO_PRUNE_EVERY_BUILD=1 or use tauri:build."
        $freed = 0L
        foreach ($profile in @("debug", "release", "release-dist")) {
            $freed += Remove-StaleCargoBuildOutDirs -BuildRoot (Join-Path $targetDir "$profile\build")
        }
        $logs = Get-ChildItem -LiteralPath $targetDir -Filter "tauri-dev-*.log" -File -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending
        if ($logs.Count -gt 5) {
            foreach ($old in $logs | Select-Object -Skip 5) {
                $freed += $old.Length
                Remove-Item -LiteralPath $old.FullName -Force -ErrorAction SilentlyContinue
            }
        }
        if ($freed -gt 0) {
            Write-Host ("Cargo target dev trim: freed ~{0} at {1}" -f (Format-PruneSize $freed), $targetDir)
        }
        return
    }

    $days = 7
    if ($env:VEYRO_PRUNE_TARGET_DAYS -match '^\d+$') {
        $days = [int]$env:VEYRO_PRUNE_TARGET_DAYS
    }

    $before = Get-DirectorySizeBytes -Path $targetDir
    $manifest = Join-Path $RepoRoot "src-tauri\Cargo.toml"
    if (-not (Test-Path -LiteralPath $manifest)) {
        return
    }

    $sweepOk = $false
    Push-Location (Join-Path $RepoRoot "src-tauri")
    try {
        & cargo sweep --version *> $null
        if ($LASTEXITCODE -eq 0) {
            Write-Host "Pruning stale Cargo artifacts (cargo sweep -t $days, CARGO_TARGET_DIR=$targetDir)..."
            & cargo sweep -t $days
            if ($LASTEXITCODE -eq 0) {
                $sweepOk = $true
            } else {
                Write-Warning "cargo sweep exited with $LASTEXITCODE; running built-in prune."
            }
        }
    } catch {
        # cargo sweep subcommand not installed
    } finally {
        Pop-Location
    }

    $fallbackFreed = 0L
    if (-not $sweepOk) {
        Write-Host "Pruning stale Cargo artifacts (built-in: incremental, old build/* hashes, dev logs)..."
        $fallbackFreed = Invoke-VeyroCargoTargetPruneFallback -TargetDir $targetDir -UnusedDays $days -IncludeIncremental
    } else {
        # cargo sweep does not trim duplicate build-script OUT dirs or dev transcripts.
        $fallbackFreed += Remove-StaleCargoBuildOutDirs -BuildRoot (Join-Path $targetDir "debug\build")
        $fallbackFreed += Remove-StaleCargoBuildOutDirs -BuildRoot (Join-Path $targetDir "release\build")
        $fallbackFreed += Remove-StaleCargoBuildOutDirs -BuildRoot (Join-Path $targetDir "release-dist\build")
        $logs = Get-ChildItem -LiteralPath $targetDir -Filter "tauri-dev-*.log" -File -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending
        if ($logs.Count -gt 5) {
            foreach ($old in $logs | Select-Object -Skip 5) {
                $fallbackFreed += $old.Length
                Remove-Item -LiteralPath $old.FullName -Force -ErrorAction SilentlyContinue
            }
        }
    }

    $after = Get-DirectorySizeBytes -Path $targetDir
    $saved = [Math]::Max([int64]0, $before - $after)
    if ($saved -gt 0 -or $fallbackFreed -gt 0) {
        Write-Host ("Cargo target prune: freed ~{0} (now ~{1}) at {2}" -f (Format-PruneSize $saved), (Format-PruneSize $after), $targetDir)
    } else {
        Write-Host "Cargo target prune: nothing to remove at $targetDir"
    }

}
