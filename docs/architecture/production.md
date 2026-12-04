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

## Windows deploy packages

Prereqs: Rust toolchain only (no WiX / MSI).

```powershell
# All roles → dist\desktop\, dist\server\, dist\worker\
.\scripts\build-deploy.ps1

# Or separately:
.\scripts\build-deploy-desktop.ps1
.\scripts\build-deploy-server.ps1
.\scripts\build-deploy-worker.ps1
```

From VS Code / Cursor: Run and Debug → **Build Production — Desktop / Server / Worker / All**, or Terminal → Run Task → `deploy: desktop` / `deploy: server` / `deploy: worker` / `deploy: all`.

| Folder | Contents | Notes |
|--------|----------|-------|
| `dist\desktop\` | `botflow.exe` + `assets\` | Run from that folder (cwd-relative asset lookup). Embedded loopback engine on launch. |
| `dist\server\` | `botflow-server.exe` + `server.env.example` | Headless API. Copy example → `server.env` (or set process env). |
| `dist\worker\` | `botflow-worker.exe` + `worker.env.example` | RabbitMQ consumer. Requires `RABBITMQ_URL` + Mongo + `CREDENTIALS_KEY`. |

### Server config
1. Copy `dist\server\` to the host.
2. Copy `server.env.example` → `server.env` next to the exe (or to `%ProgramData%\BotFlow\server.env`) and edit (`MONGODB_URI`, JWT, etc.).
3. `botflow-server` loads `server.env` on startup for any variables not already set in the process environment.
4. Console: `.\botflow-server.exe --console`. Optional Windows Service (elevated):

```powershell
sc create BotFlowServer binPath= "C:\Path\To\botflow-server.exe" start= auto
sc start BotFlowServer
```

5. Health: `GET http://127.0.0.1:8788/api/v1/health` (or the `HOST`/`PORT` you configured).

### Worker config
1. Copy `dist\worker\` to the host.
2. Copy `worker.env.example` → process env (or load via your process manager) and edit.
3. Run `.\botflow-worker.exe`.

MongoDB and RabbitMQ are **not** bundled; install locally or point env URLs at managed services.

## Headless engine (dev / without staging)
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
| Web | `.\scripts\run-web.ps1` / `dx serve --web --no-default-features --features web -p botflow-desktop` | WASM studio + separate `botflow-server` (Cursor browser debug) |
| Headless | `cargo run -p botflow-app` | API (default 8788); schedule uses RabbitMQ when `RABBITMQ_URL` set |
| Worker | `cargo run -p botflow-worker` | Consumes `botflow.jobs`; requires `RABBITMQ_URL` |
