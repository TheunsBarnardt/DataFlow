# Management UI

Otto1890 Flow studio is a **Dioxus 0.7** app (shadcn-style tokens, sidebar, panels, dioxus-flow canvas) with **desktop** and **web** targets.

| Layer | Implementation |
|-------|----------------|
| Desktop window | Dioxus desktop (`tao`/`wry`) — embeds the engine on loopback |
| Web | Dioxus web (WASM) — talks to `botflow-server` (default `http://127.0.0.1:8788`) |
| UI | **Dioxus** + Tailwind utilities |
| Canvas | `dioxus-flow` (vendored patch: tile `left`/`top`, no SVG `foreignObject`) |
| Engine | Rust Axum + MongoDB |

## Run

### Desktop

```powershell
$env:BOTFLOW_AUTH_DISABLED='1'
$env:MONGODB_URI='mongodb://127.0.0.1:27017/botflow'
cd crates\desktop
dx serve --desktop -p botflow-desktop
```

Or: `.\scripts\run-desktop.ps1` (auto-restarts on every save; set `BOTFLOW_HOT_RELOAD=1` for RSX hot reload, or `BOTFLOW_HOT_PATCH=1` for Rust hot-patch)

### Web (best for Cursor browser debugging)

```powershell
.\scripts\run-web.ps1
```

Opens the studio at `http://127.0.0.1:8080` against the engine on `:8788`. Override API base at compile time with `$env:BOTFLOW_API_URL`, or at runtime via `localStorage.botflow.apiBase` / `<meta name="botflow-api">`.
