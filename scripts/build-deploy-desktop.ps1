# Stage Otto1890 Flow Desktop release package (no MSI / WiX).
# Output: dist/desktop/botflow.exe + assets/

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root "Cargo.toml"))) {
    $root = (Get-Location).Path
}

$env:CARGO_HTTP_CHECK_REVOKE = "false"

& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Building botflow-desktop (release)..."
Push-Location $root
try {
    cargo build --release -p botflow-desktop
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
finally {
    Pop-Location
}

$exe = Join-Path $root "target\release\botflow.exe"
if (-not (Test-Path $exe)) {
    Write-Error "Missing $exe after cargo build"
    exit 1
}

$assetsSrc = Join-Path $root "crates\desktop\assets"
if (-not (Test-Path $assetsSrc)) {
    Write-Error "Missing desktop assets at $assetsSrc"
    exit 1
}

$outDir = Join-Path $root "dist\desktop"
$assetsDest = Join-Path $outDir "assets"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
if (Test-Path $assetsDest) {
    Remove-Item -LiteralPath $assetsDest -Recurse -Force
}

Copy-Item -Path $exe -Destination (Join-Path $outDir "botflow.exe") -Force
Copy-Item -Path $assetsSrc -Destination $assetsDest -Recurse -Force

& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Desktop package: $outDir"
exit 0
