# Reclaim disk space from Otto1890 Flow / Rust build leftovers.
# - Stale Rust incremental session folders under target/debug|release/incremental
# - Duplicate hashed artifacts in target/*/deps (fingerprint churn)
# - Orphaned MSVC linker / rustc / WiX dirs left in %TEMP% after cancelled builds
#
# Usage:
#   .\scripts\clean-build-cache.ps1
#   .\scripts\clean-build-cache.ps1 -Aggressive   # also prune TEMP dirs idle >5 min
#   .\scripts\clean-build-cache.ps1 -Full         # also cargo clean (full rebuild next time)

param(
    [switch]$Full,
    [switch]$Aggressive
)

$ErrorActionPreference = "Continue"
$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root "Cargo.toml"))) {
    $root = (Get-Location).Path
}

function Get-DirSizeMB([string]$path) {
    if (-not (Test-Path $path)) { return 0 }
    $sum = (Get-ChildItem -LiteralPath $path -Recurse -File -ErrorAction SilentlyContinue |
        Measure-Object Length -Sum).Sum
    if ($null -eq $sum) { return 0 }
    return [math]::Round($sum / 1MB, 1)
}

$freed = 0.0
$tempIdleMinutes = if ($Aggressive) { 5 } else { 30 }
# Keep this many newest fingerprint copies per crate+ext (workspace may need >1).
$keepDepsPerStem = 2

# 1) Incremental caches (session folders that accumulate every cancelled/rebuild)
$incrementalDirs = @(
    (Join-Path $root "target\debug\incremental"),
    (Join-Path $root "target\release\incremental")
)
foreach ($dir in $incrementalDirs) {
    if (Test-Path $dir) {
        $mb = Get-DirSizeMB $dir
        Write-Host "Removing $dir ($mb MB)..."
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
        if (-not (Test-Path $dir)) { $freed += $mb }
    }
}

# 2) Orphan WiX staging (server MSI)
$wixStage = Join-Path $root "target\wix-server"
if (Test-Path $wixStage) {
    $mb = Get-DirSizeMB $wixStage
    Write-Host "Removing $wixStage ($mb MB)..."
    Remove-Item -LiteralPath $wixStage -Recurse -Force -ErrorAction SilentlyContinue
    if (-not (Test-Path $wixStage)) { $freed += $mb }
}

# 3) Stale duplicate deps fingerprints (e.g. 15x libmongodb-*.rlib after rustflags churn)
$depsDirs = @(
    (Join-Path $root "target\debug\deps"),
    (Join-Path $root "target\release\deps")
)
foreach ($deps in $depsDirs) {
    if (-not (Test-Path $deps)) { continue }

    $groups = @{}
    Get-ChildItem -LiteralPath $deps -File -ErrorAction SilentlyContinue | ForEach-Object {
        if ($_.Name -match '^(?<stem>.+)-(?<hash>[a-f0-9]{16})(?<ext>\.[^.]+)$') {
            $key = $Matches.stem + $Matches.ext
            if (-not $groups.ContainsKey($key)) { $groups[$key] = [System.Collections.Generic.List[object]]::new() }
            $groups[$key].Add($_)
        }
    }

    $removedBytes = 0L
    $removedCount = 0
    foreach ($key in $groups.Keys) {
        $files = $groups[$key] | Sort-Object LastWriteTime -Descending
        if ($files.Count -le $keepDepsPerStem) { continue }
        foreach ($old in ($files | Select-Object -Skip $keepDepsPerStem)) {
            $removedBytes += $old.Length
            $removedCount++
            Remove-Item -LiteralPath $old.FullName -Force -ErrorAction SilentlyContinue
        }
    }

    if ($removedCount -gt 0) {
        $mb = [math]::Round($removedBytes / 1MB, 1)
        Write-Host "Pruned $removedCount stale deps in $deps ($mb MB)..."
        $freed += $mb
    }
}

# 4) %TEMP% leftovers from interrupted rustc / link.exe / cargo / WiX
$tempRoot = $env:TEMP
if ($tempRoot -and (Test-Path $tempRoot)) {
    $candidates = Get-ChildItem -LiteralPath $tempRoot -Directory -ErrorAction SilentlyContinue |
        Where-Object {
            $_.Name -match '^[a-z0-9]{6,10}$' -or
            $_.Name -match '^[a-z0-9]{8}\.[a-z0-9]{3}$'
        }

    foreach ($dir in $candidates) {
        $sample = Get-ChildItem -LiteralPath $dir.FullName -File -ErrorAction SilentlyContinue |
            Select-Object -First 20
        $looksLikeBuild = $false
        foreach ($f in $sample) {
            if ($f.Extension -match '^\.(pdb|obj|o|rcgu|exe|lib|rlib|dll|exp|ilk|wixobj|cab|msi)$' -or
                $f.Name -match 'rustc|cargo|botflow|link\.exe|candle|light') {
                $looksLikeBuild = $true
                break
            }
        }
        if (-not $looksLikeBuild) {
            # Empty / near-empty rustc or WiX tempfile dirs
            $any = Get-ChildItem -LiteralPath $dir.FullName -Recurse -File -ErrorAction SilentlyContinue |
                Select-Object -First 1
            if ($null -eq $any -and $dir.LastWriteTime -lt (Get-Date).AddHours(-1)) {
                $looksLikeBuild = $true
            }
        }
        if (-not $looksLikeBuild) { continue }

        # Skip dirs still being written by an active build
        if ($dir.LastWriteTime -gt (Get-Date).AddMinutes(-$tempIdleMinutes)) { continue }

        $mb = Get-DirSizeMB $dir.FullName
        Write-Host "Removing TEMP $($dir.Name) ($mb MB)..."
        Remove-Item -LiteralPath $dir.FullName -Recurse -Force -ErrorAction SilentlyContinue
        if (-not (Test-Path $dir.FullName)) { $freed += $mb }
    }
}

if ($Full) {
    Write-Host "Running cargo clean..."
    Push-Location $root
    try {
        cargo clean
    }
    finally {
        Pop-Location
    }
}

Write-Host ("Freed about {0} MB (approx). C: free = {1:N0} MB" -f $freed, ((Get-PSDrive C).Free / 1MB))
exit 0
