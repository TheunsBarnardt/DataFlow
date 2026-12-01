# OAuth / MCP connector spike

**Status:** Phase 6 — BotFlow exposes protected-resource metadata; run connectors against HTTPS `/mcp`.

## Metadata

- `GET /.well-known/oauth-protected-resource`
- `GET /.well-known/oauth-protected-resource/mcp`

Documents resource URL (`/mcp`), BotFlow as authorization server, Bearer header, and scopes (`api.invoke`, `execute`, `workflows.read`).

Auth remains **BotFlow JWT / API Integration** (not Azure AD yet).

## Goal

Prove an authenticated ping works with Claude and ChatGPT MCP connectors before Azure AD federates into BotFlow.

## Steps

1. Enable instance MCP (`settings.mcp.enabled`).
2. Create BotFlow user `AFRICA\<sam>` with `api.invoke` (plus `execute` / `workflows.read` for MCP tools).
3. Optionally set API project `dataApi.pilotPrincipals` to that user.
4. Obtain session JWT (Profile → Session JWT) or API Integration client credentials.
5. Point Claude / ChatGPT connector at `https://<host>/mcp` with Bearer token.
6. Confirm discovery hits `/.well-known/oauth-protected-resource`.
7. Call `ping` / `list_my_branches`.
8. Record: discovery URL support, protected-resource gaps, client registration needs.

## Result

| Client | Discovery OK | Auth OK | list_my_branches | Notes |
|---|---|---|---|---|
| Claude | | | | |
| ChatGPT | | | | |

Fill before multi-tenant enable. Azure AD remains post-pilot.
