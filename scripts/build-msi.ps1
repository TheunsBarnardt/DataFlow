# Build Otto1890 Flow production MSI packages (Desktop and/or Server).
# Usage:
#   .\scripts\build-msi.ps1
#   .\scripts\build-msi.ps1 -DesktopOnly
#   .\scripts\build-msi.ps1 -ServerOnly

param(
    [switch]$DesktopOnly,
    [switch]$ServerOnly
)

$ErrorActionPreference = "Stop"

if ($DesktopOnly -and $ServerOnly) {
    Write-Error "Specify at most one of -DesktopOnly / -ServerOnly"
    exit 1
}

$scripts = $PSScriptRoot
$env:CARGO_HTTP_CHECK_REVOKE = "false"

$doDesktop = -not $ServerOnly
$doServer = -not $DesktopOnly

if ($doDesktop) {
    Write-Host "=== Desktop MSI ==="
    & (Join-Path $scripts "build-msi-desktop.ps1")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

if ($doServer) {
    Write-Host "=== Server MSI ==="
    & (Join-Path $scripts "build-msi-server.ps1")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "All requested MSI builds finished. See dist\msi\"
exit 0
