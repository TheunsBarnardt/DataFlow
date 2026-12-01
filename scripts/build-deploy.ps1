# Build Otto1890 Flow production deploy packages (Desktop / Server / Worker).
# Usage:
#   .\scripts\build-deploy.ps1
#   .\scripts\build-deploy.ps1 -DesktopOnly
#   .\scripts\build-deploy.ps1 -ServerOnly
#   .\scripts\build-deploy.ps1 -WorkerOnly

param(
    [switch]$DesktopOnly,
    [switch]$ServerOnly,
    [switch]$WorkerOnly
)

$ErrorActionPreference = "Stop"

$selected = @($DesktopOnly, $ServerOnly, $WorkerOnly) | Where-Object { $_ }
if ($selected.Count -gt 1) {
    Write-Error "Specify at most one of -DesktopOnly / -ServerOnly / -WorkerOnly"
    exit 1
}

$scripts = $PSScriptRoot
$env:CARGO_HTTP_CHECK_REVOKE = "false"

$doDesktop = -not $ServerOnly -and -not $WorkerOnly
$doServer = -not $DesktopOnly -and -not $WorkerOnly
$doWorker = -not $DesktopOnly -and -not $ServerOnly

if ($doDesktop) {
    Write-Host "=== Desktop package ==="
    & (Join-Path $scripts "build-deploy-desktop.ps1")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

if ($doServer) {
    Write-Host "=== Server package ==="
    & (Join-Path $scripts "build-deploy-server.ps1")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

if ($doWorker) {
    Write-Host "=== Worker package ==="
    & (Join-Path $scripts "build-deploy-worker.ps1")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "All requested packages finished. See dist\desktop\, dist\server\, dist\worker\"
exit 0
