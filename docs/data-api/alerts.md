# Data Api — operational alerts (Phase 5)

Wire these against `ai.AuditLog` + Otto1890 Flow MCP invocation audit:

| Signal | Threshold (starter) | Action |
|---|---|---|
| Repeated denials | ≥20 `NOT_FOUND`/`PERMISSION_DENIED` per principal / 15 min | Review credential misuse |
| Bulk search | ≥50 `search_clients` / principal / 10 min | Rate-limit / investigate |
| Timeouts | ≥5 `BACKEND` / tool / 5 min | Check SQL pool / Data Api DB → DataMart |
| Audit failures | Any `AUDIT_FAILED` with fail-closed | Page on-call — requests blocked |
| Kill switch | Domain flag off unexpectedly | Confirm intentional |

Pilot: review audit logs daily for the first two weeks after enabling one tenant (API project `dataApi` domains / settings).
