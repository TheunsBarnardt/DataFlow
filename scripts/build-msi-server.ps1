# Build Otto1890 Flow Server release MSI (WiX v3) with Windows Service registration.
# Output: dist/msi/Otto1890FlowServer_<version>_x64.msi
# Requires: WiX Toolset v3 (candle.exe / light.exe) on PATH, or $env:WIX set.

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root "Cargo.toml"))) {
    $root = (Get-Location).Path
}

$env:CARGO_HTTP_CHECK_REVOKE = "false"

function Get-WorkspaceVersion {
    $toml = Get-Content -Raw -Path (Join-Path $root "Cargo.toml")
    $m = [regex]::Match(
        $toml,
        '(?ms)\[workspace\.package\][^\[]*?^version\s*=\s*"(\d+\.\d+\.\d+)"'
    )
    if (-not $m.Success) {
        Write-Error "Could not read [workspace.package] version from Cargo.toml"
        exit 1
    }
    return $m.Groups[1].Value
}

function Find-WixTool([string]$name) {
    $cmd = Get-Command $name -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    if ($env:WIX) {
        $candidate = Join-Path $env:WIX "bin\$name.exe"
        if (Test-Path $candidate) { return $candidate }
        $candidate = Join-Path $env:WIX "$name.exe"
        if (Test-Path $candidate) { return $candidate }
    }

    $pf = @(
        (Join-Path $env:LOCALAPPDATA "WiX Toolset v3.14\$name.exe"),
        (Join-Path $env:LOCALAPPDATA "WiX Toolset v3.14\bin\$name.exe"),
        "${env:ProgramFiles(x86)}\WiX Toolset v3.14\bin\$name.exe",
        "${env:ProgramFiles(x86)}\WiX Toolset v3.11\bin\$name.exe",
        "${env:ProgramFiles}\WiX Toolset v3.14\bin\$name.exe",
        "${env:ProgramFiles}\WiX Toolset v3.11\bin\$name.exe"
    )
    foreach ($p in $pf) {
        if ($p -and (Test-Path $p)) { return $p }
    }
    return $null
}

$candle = Find-WixTool "candle"
$light = Find-WixTool "light"
if (-not $candle -or -not $light) {
    Write-Error @"
WiX Toolset v3 not found (candle.exe / light.exe).
Install from https://wixtoolset.org/docs/wix3/ or set `$env:WIX to the WiX root
(e.g. C:\Program Files (x86)\WiX Toolset v3.14\).
"@
    exit 1
}

# Drop orphaned linker/WiX TEMP dirs from prior interrupted builds before we create more.
& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

$version = Get-WorkspaceVersion
Write-Host "Building botflow-server (release) version $version..."
Push-Location $root
try {
    cargo build --release -p botflow-app
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
finally {
    Pop-Location
}

$serverExe = Join-Path $root "target\release\botflow-server.exe"
if (-not (Test-Path $serverExe)) {
    Write-Error "Missing $serverExe after cargo build"
    exit 1
}

$wixDir = Join-Path $root "packaging\server-wix"
$wxs = Join-Path $wixDir "Product.wxs"
$envExample = Join-Path $wixDir "server.env.example"
$outDir = Join-Path $root "dist\msi"
$stageDir = Join-Path $root "target\wix-server"
New-Item -ItemType Directory -Force -Path $outDir, $stageDir | Out-Null

$msiName = "Otto1890FlowServer_${version}_x64.msi"
$msiPath = Join-Path $outDir $msiName
$wixobj = Join-Path $stageDir "Product.wixobj"

Write-Host "Compiling WiX ($candle)..."
& $candle `
    -nologo `
    -arch x64 `
    -dProductVersion="$version" `
    -dServerExePath="$serverExe" `
    -dEnvExamplePath="$envExample" `
    -out $wixobj `
    $wxs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "Linking MSI ($light)..."
& $light `
    -nologo `
    -out $msiPath `
    $wixobj
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# Drop WiX staging artifacts; MSI is already copied to dist\msi.
Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue

# Clean TEMP leftovers created by candle/light during this run.
& (Join-Path $PSScriptRoot "clean-build-cache.ps1") -Aggressive

Write-Host "Server MSI: $msiPath"
exit 0
