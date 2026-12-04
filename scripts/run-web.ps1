# Otto1890 Flow — web studio (Dioxus) against a local engine.
# Use this for Cursor browser debugging: UI on :8080, API on :8788.
$ErrorActionPreference = "Stop"
$env:CARGO_HTTP_CHECK_REVOKE = "false"

function Ensure-Dx {
    if (Get-Command dx -ErrorAction SilentlyContinue) { return }
    Write-Host "dioxus-cli (dx) not found. Installing..."
    cargo install dioxus-cli --locked
}

Ensure-Dx
rustup target add wasm32-unknown-unknown | Out-Null

$engineHost = if ($env:HOST) { $env:HOST } else { "127.0.0.1" }
$enginePort = if ($env:PORT) { $env:PORT } else { "8788" }
$apiBase = "http://${engineHost}:${enginePort}"
$webPort = if ($env:BOTFLOW_WEB_PORT) { $env:BOTFLOW_WEB_PORT } else { "8080" }

# CORS + auth for browser origin
if (-not $env:CORS_ORIGINS) {
    $env:CORS_ORIGINS = "http://127.0.0.1:$webPort,http://localhost:$webPort,http://127.0.0.1:8081,http://localhost:8081,$apiBase"
}
if (-not $env:MONGODB_URI) { $env:MONGODB_URI = "mongodb://127.0.0.1:27017/botflow" }
if (-not $env:BOTFLOW_AUTH_DISABLED) { $env:BOTFLOW_AUTH_DISABLED = "0" }
if (-not $env:BOTFLOW_ADMIN_USER) { $env:BOTFLOW_ADMIN_USER = "admin" }
if (-not $env:BOTFLOW_ADMIN_PASSWORD) { $env:BOTFLOW_ADMIN_PASSWORD = "admin" }
if (-not $env:CREDENTIALS_KEY) { $env:CREDENTIALS_KEY = "local-dev-credentials-key-botflow" }
if (-not $env:HTTP_ALLOW_PRIVATE) { $env:HTTP_ALLOW_PRIVATE = "true" }
if (-not $env:BOTFLOW_DEV_DEFAULTS) { $env:BOTFLOW_DEV_DEFAULTS = "1" }

Write-Host "Starting engine on $apiBase ..."
$engine = Start-Process -PassThru -NoNewWindow -FilePath "cargo" -ArgumentList @(
    "run", "-p", "botflow-app"
) -WorkingDirectory (Split-Path $PSScriptRoot -Parent)

# Wait for health
$healthy = $false
for ($i = 0; $i -lt 90; $i++) {
    try {
        $r = Invoke-WebRequest -Uri "$apiBase/api/v1/health" -UseBasicParsing -TimeoutSec 2
        if ($r.StatusCode -ge 200 -and $r.StatusCode -lt 300) {
            $healthy = $true
            break
        }
    } catch {
        Start-Sleep -Milliseconds 500
    }
}
if (-not $healthy) {
    Write-Warning "Engine health check did not succeed yet — continuing; web UI may retry."
}

$env:BOTFLOW_API_URL = $apiBase
Write-Host "Starting Dioxus web studio on http://127.0.0.1:$webPort (API $apiBase) ..."
Write-Host "Open that URL in Cursor's browser to inspect/fix UI errors."

try {
    Push-Location (Join-Path (Split-Path $PSScriptRoot -Parent) "crates\desktop")
    # Hot reload's "Your app is being rebuilt" overlay often sticks on Windows and
    # leaves the studio half-broken (flows won't open). Default to a stable serve.
    $hotReload = if ($env:BOTFLOW_WEB_HOT_RELOAD -eq '1') { 'true' } else { 'false' }
    $watch = if ($env:BOTFLOW_WEB_HOT_RELOAD -eq '1') { 'true' } else { 'false' }
    dx serve --web --no-default-features --features web -p botflow-desktop --port $webPort --addr 127.0.0.1 --open false --hot-reload $hotReload --watch $watch
} finally {
    Pop-Location
    if ($engine -and -not $env:BOTFLOW_WEB_KEEP_ENGINE) {
        Write-Host "Stopping engine (pid $($engine.Id))..."
        Stop-Process -Id $engine.Id -Force -ErrorAction SilentlyContinue
    }
}
