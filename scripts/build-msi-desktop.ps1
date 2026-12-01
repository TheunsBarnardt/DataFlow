# Build Otto1890 Flow Desktop release MSI via Dioxus (`dx bundle`).
# Output: dist/msi/Otto1890Flow_*.msi (Dioxus bundle name may vary)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root "Cargo.toml"))) {
    $root = (Get-Location).Path
}

$env:CARGO_HTTP_CHECK_REVOKE = "false"

function Ensure-Dx {
    if (Get-Command dx -ErrorAction SilentlyContinue) { return }
    Write-Host "Installing dioxus-cli (dx)..."
    cargo install dioxus-cli --locked
    if (-not (Get-Command dx -ErrorAction SilentlyContinue)) {
        Write-Error "dx not found on PATH after install. Restart the shell and retry."
        exit 1
    }
}

Ensure-Dx

# Drop orphaned linker/WiX TEMP dirs from prior interrupted builds before we create more.
& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

$desktop = Join-Path $root "crates\desktop"
Push-Location $desktop
try {
    Write-Host "Bundling Otto1890 Flow Desktop MSI (release)..."
    dx bundle --platform desktop --package-types msi -p botflow-desktop
}
finally {
    Pop-Location
}

$distMsi = Join-Path $root "dist\msi"
New-Item -ItemType Directory -Force -Path $distMsi | Out-Null

# Dioxus writes under target/.../bundle/msi (workspace or crate-local).
$candidates = @(
    (Join-Path $root "target\dx\botflow-desktop\release\windows\msi"),
    (Join-Path $root "target\release\bundle\msi"),
    (Join-Path $desktop "dist\bundle\msi"),
    (Join-Path $root "crates\desktop\dist\bundle\msi"),
    (Join-Path $root "target\dx\*\*\windows\msi")
)

$found = @()
foreach ($dir in $candidates) {
    if ($dir -match '\*') {
        $found += Get-ChildItem -Path (Split-Path $dir -Parent) -Filter "*.msi" -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.DirectoryName -match '\\msi$' }
    }
    elseif (Test-Path $dir) {
        $found += Get-ChildItem -Path $dir -Filter "*.msi" -ErrorAction SilentlyContinue
    }
}

if (-not $found) {
    # Last resort: search recent MSI under target
    $found = Get-ChildItem -Path (Join-Path $root "target") -Filter "*.msi" -Recurse -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 5
}

if (-not $found) {
    Write-Error "No MSI produced. Check dx bundle output under target/."
    exit 1
}

$copied = @()
foreach ($msi in ($found | Sort-Object FullName -Unique)) {
    $dest = Join-Path $distMsi $msi.Name
    Copy-Item -Path $msi.FullName -Destination $dest -Force
    $copied += $dest
    Write-Host "Desktop MSI: $dest"
}

# Clean TEMP leftovers created by dx/WiX during this run.
& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Done. $($copied.Count) desktop MSI file(s) in $distMsi"
exit 0
