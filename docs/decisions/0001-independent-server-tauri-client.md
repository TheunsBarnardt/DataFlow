# ADR 0001: Independent server + desktop client

## Status
Accepted

## Context
Otto1890 Flow needs a self-hostable automation engine. Operators run the API/runtime on a server; users manage workflows from a desktop app.

## Decision
- Ship `botflow-server` as a headless Axum process (API + SSE + engine).
- Ship a **Dioxus** studio (`botflow-desktop`) as the primary UI, with **desktop** (default) and **web** (`--features web`) targets sharing the same RSX UI.
- Desktop embeds a loopback engine; web talks to a separate `botflow-server` (used for Cursor browser debugging).
- This branch contains the Rust workspace only.

## Consequences
CORS and auth must support remote UI origins (desktop webview + `dx serve --web` on :8080). Production can still ship desktop-only; the web target is first-class for local debug and optional hosted studio.
