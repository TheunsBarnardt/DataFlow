# Stage Otto1890 Flow Worker release package (no MSI / WiX).
# Output: dist/worker/botflow-worker.exe + worker.env.example

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root "Cargo.toml"))) {
    $root = (Get-Location).Path
}

$env:CARGO_HTTP_CHECK_REVOKE = "false"

& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Building botflow-worker (release)..."
Push-Location $root
try {
    cargo build --release -p botflow-worker
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
finally {
    Pop-Location
}

$exe = Join-Path $root "target\release\botflow-worker.exe"
if (-not (Test-Path $exe)) {
    Write-Error "Missing $exe after cargo build"
    exit 1
}

$envExample = Join-Path $root "packaging\worker\worker.env.example"
if (-not (Test-Path $envExample)) {
    Write-Error "Missing $envExample"
    exit 1
}

$outDir = Join-Path $root "dist\worker"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

Copy-Item -Path $exe -Destination (Join-Path $outDir "botflow-worker.exe") -Force
Copy-Item -Path $envExample -Destination (Join-Path $outDir "worker.env.example") -Force

& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Worker package: $outDir"
exit 0
