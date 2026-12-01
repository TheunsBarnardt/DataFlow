# Stage Otto1890 Flow Server release package (no MSI / WiX).
# Output: dist/server/botflow-server.exe + server.env.example

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root "Cargo.toml"))) {
    $root = (Get-Location).Path
}

$env:CARGO_HTTP_CHECK_REVOKE = "false"

& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Building botflow-server (release)..."
Push-Location $root
try {
    cargo build --release -p botflow-app
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
finally {
    Pop-Location
}

$exe = Join-Path $root "target\release\botflow-server.exe"
if (-not (Test-Path $exe)) {
    Write-Error "Missing $exe after cargo build"
    exit 1
}

$envExample = Join-Path $root "packaging\server\server.env.example"
if (-not (Test-Path $envExample)) {
    Write-Error "Missing $envExample"
    exit 1
}

$outDir = Join-Path $root "dist\server"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

Copy-Item -Path $exe -Destination (Join-Path $outDir "botflow-server.exe") -Force
Copy-Item -Path $envExample -Destination (Join-Path $outDir "server.env.example") -Force

& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Server package: $outDir"
exit 0
