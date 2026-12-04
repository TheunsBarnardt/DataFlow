# Otto1890 Flow

Rust engine + **Dioxus studio** (desktop + web; dioxus-flow canvas, shadcn-style UI).

## Run

### Desktop

```powershell
$env:CARGO_HTTP_CHECK_REVOKE='false'
$env:BOTFLOW_AUTH_DISABLED='1'
$env:MONGODB_URI='mongodb://127.0.0.1:27017/botflow'
cd crates\desktop
dx serve --desktop -p botflow-desktop
```

Or: `.\scripts\run-desktop.ps1` (installs `dx` if missing). **Auto-restarts the app on every save** by default. For RSX-only hot reload: `$env:BOTFLOW_HOT_RELOAD='1'`. For experimental Rust hot-patching: `$env:BOTFLOW_HOT_PATCH='1'` (needs MSVC lib paths on Windows). Press `r` in the `dx` TUI for a manual rebuild.

### Web (Cursor browser debug)

Starts the headless engine on `:8788` and the Dioxus web UI on `:8080` so you can inspect/fix errors in Cursor’s browser:

```powershell
.\scripts\run-web.ps1
```

Then open `http://127.0.0.1:8080`. Or use the VS Code/Cursor task **run: web (dx serve + engine)** / launch config **Run Web Studio (Cursor browser)**.

Headless API server only:

```powershell
.\scripts\run-rust-server.ps1
```

## Production deploy packages (Windows)

```powershell
.\scripts\build-deploy.ps1
```

Artifacts land in `dist\desktop\`, `dist\server\`, and `dist\worker\` (no MSI / WiX). See [docs/architecture/production.md](docs/architecture/production.md). In the IDE: Run and Debug → **Build Production — All**.

## Docs

- [docs/architecture/ui.md](docs/architecture/ui.md)
- [docs/architecture/production.md](docs/architecture/production.md)
