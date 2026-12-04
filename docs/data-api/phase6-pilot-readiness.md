# Data Api — Phase 6 (pilot readiness)

Closes remaining gates after Phases 0–5 so a single-tenant pilot can run without widening DataMart/DM_Wealth.

## Delivered

| Item | Detail |
|---|---|
| Isolated DB | App DB is **Otto1890_DataApi** (or whatever `dataApi.database` names); DataMart/DM_Wealth read-only via three-part names |
| Pilot allowlist | API project `dataApi.pilotPrincipals` only (empty = rely on Flow User Access + branch ACL). Not on the `accessFilter` node — canvas cannot override. |
| POPIA scrubber | `deniedSubstrings` / optional `allowedKeys` on project or node (seeded) |
| ShareType | **Deferred** — not on DataMart; EmployeeLookup `Share Scheme` is blank/advisor-level. Live calls with `shareType` → `INVALID_ARGS`. Taxonomy: `securityTypeGroup`. Opt-in: project `shareTypeEnabled` |
| OAuth MCP spike | `GET /.well-known/oauth-protected-resource` (+ `/mcp`) documents Otto1890 Flow Bearer / API key auth for connectors |

## Pilot enable checklist

1. DBA: `sql/data_api/apply_all.ps1` → create `Otto1890_DataApi`, refresh valuations.
2. Set vaulted `ai_executor` password; set API project `dataApi.database` / credential (not env hardcoding).
3. Enable API project (`kind=dataApi` + credential on nodes) and set pilot principals / domains in `dataApi` settings.
4. Otto1890 Flow user(s) / API clients with `api.invoke` (and `execute` plus Mapping access type `mcp` if using MCP execute). Domain enablement is on the API project `dataApi.domains`; branch ACL is per call.
5. HTTPS `/mcp` + connector using Session JWT or API Integration client.
6. Walk [pilot-questions.md](./pilot-questions.md); confirm [alerts.md](./alerts.md) destinations.

## Still human / DBA

- [ ] Create `Otto1890_DataApi` (needs `CREATE DATABASE`)
- [ ] POPIA/FAIS formal sign-off on allowlist in `popia.rs` + `ai` views
- [ ] Record Claude/ChatGPT connector results in [phase0/03_oauth_mcp_spike.md](../../sql/data_api/phase0/03_oauth_mcp_spike.md)
- [ ] Azure AD federation (post-pilot)
