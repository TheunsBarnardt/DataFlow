# Production readiness (M13)

## Binaries
- `botflow` (`botflow-desktop`) — desktop app: native window + embedded engine
- `botflow-server` (`botflow-app`) — headless API / engine only
- `botflow-worker` — RabbitMQ consumer (requires `RABBITMQ_URL`)

## Deploy dependencies (not bundled)
- **MongoDB** — `MONGODB_URI` (workflows, runs, credentials)
- **RabbitMQ** — `RABBITMQ_URL` (optional for server/desktop in-process runs; **required** for `botflow-worker`). Install the broker on the host or point at an existing AMQP endpoint. Otto1890 Flow embeds only the AMQP **client** (`lapin`); there is no docker-compose RabbitMQ in this repo.
- Job queue name: `botflow.jobs` (durable). Worker **acks** only after the run is persisted to Mongo.

See also [performance.md](./performance.md) for Debug vs release baselines.

## Health
`GET /api/v1/health` (and `/api/health`) on the local engine port — includes `rabbitmq.configured`

## Metrics / tracing
Set `RUST_LOG=info,botflow=debug`. Export via `OTEL` can be added; audit events land in Mongo `audit_events`.

## Backup / restore
Backup MongoDB (`mongodump` / Atlas snapshots). Workflow JSON export from UI for portable definitions. Credentials require `CREDENTIALS_KEY` to decrypt.

## Limits
- `MAX_CONCURRENT_NODES` (default 8)
- HTTP SSRF guard (`HTTP_ALLOW_PRIVATE=false` in prod)
- LLM allowlist `LLM_MODEL_ALLOWLIST`

## Windows MSI installers

Prereqs: Rust toolchain, [dioxus-cli](https://dioxuslabs.com/) (`dx`), [WiX Toolset v3](https://wixtoolset.org/docs/wix3/) (`candle` / `light`) for the server MSI.

```powershell
# Both MSIs → dist\msi\
.\scripts\build-msi.ps1

# Or separately:
.\scripts\build-msi-desktop.ps1
.\scripts\build-msi-server.ps1
```

From VS Code / Cursor: Run and Debug → **Build Production MSI — Desktop / Server / All**, or Terminal → Run Task → `msi: desktop` / `msi: server` / `msi: all`.

| MSI | Contents | Notes |
|-----|----------|-------|
| Desktop (`dx bundle` → MSI) | `botflow.exe` + WebView2 bootstrap | Embedded loopback engine on launch |
| Server (`packaging/server-wix`) | `botflow-server.exe` | Registers Windows Service **`BotFlowServer`** (display name Otto1890 Flow Server; auto-start, LocalSystem) |

### Server service config
1. Install the Server MSI (elevated).
2. Copy `%ProgramData%\BotFlow\server.env.example` → `%ProgramData%\BotFlow\server.env` and edit (`MONGODB_URI`, JWT, etc.).
3. `botflow-server` loads `server.env` on startup for any variables not already set in the process environment.
4. Start/restart: `sc start BotFlowServer` (or Services MMC). Console/debug: `botflow-server.exe --console`.
5. Health: `GET http://127.0.0.1:8788/api/v1/health` (or the `HOST`/`PORT` you configured).

MongoDB and RabbitMQ are **not** bundled; install locally or point env URLs at managed services.

## Headless engine (no MSI)
```powershell
cargo build --release -p botflow-app
$env:MONGODB_URI="mongodb://127.0.0.1:27017/botflow"
$env:RABBITMQ_URL="amqp://guest:guest@127.0.0.1:5672/%2f"  # optional for server; required for worker
$env:PORT="8788"
.\target\release\botflow-server.exe
```

## Stack
| Binary | Start | Notes |
|--------|-------|-------|
| Desktop | `dx serve --desktop` (dev) / `cargo run -p botflow-desktop` | Native app + loopback engine |
| Headless | `cargo run -p botflow-app` | API (default 8788); schedule uses RabbitMQ when `RABBITMQ_URL` set |
| Worker | `cargo run -p botflow-worker` | Consumes `botflow.jobs`; requires `RABBITMQ_URL` |
