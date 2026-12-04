# Data Api (Otto1890 holdings)

Wealth-style **API Project** using canvas nodes — not a hardcoded Otto1890 Flow operation enum.

**Business / MCP briefing:** [business-brief.md](./business-brief.md) · [Otto1890-Data-Api-MCP-AI.pptx](./Otto1890-Data-Api-MCP-AI.pptx) (rebuild: `python scripts/build-data-api-mcp-pptx.py`)

## Flow shape

Each endpoint workflow:

`apiEndpoint` → **`accessFilter`** → **`mssqlStoredProc`** → **`popiaScrub`** → **`apiRespond`**

| Node | Role |
|---|---|
| `accessFilter` (`mode: principalBranches`) | Resolve caller, load allowed branches, fail closed, attach `principal` / `branches` |
| `mssqlStoredProc` | Call a real SQL proc; optional **TVP** via `tableParameters` (e.g. `ai.BranchList`) |
| `popiaScrub` | Drop denied / non-allowlisted keys before respond (editable in UI) |

## Configure

1. Create an API project (any slug) with optional `kind: "dataApi"` + settings seed (domains, POPIA lists, principalPaths, …).
2. Bind an MSSQL credential (database e.g. `Otto1890_DataApi`).
3. Add endpoints with the three steps above (or run the seed helper).
4. Serve via `/apis/{your-slug}/…` + Swagger; MCP via Mapping access type `mcp` (+ allowlists).

## Export as standalone C# Web API

Studio **Export as C#** (or `GET /api/api-projects/{id}/export/csharp`) downloads a **runnable** ASP.NET Core 10 Web API that mirrors Data-Api-shaped endpoint graphs (`accessFilter` → `mssqlStoredProc` → optional `popiaScrub`).

The zip is a full host, not a stub:

- Routes under `/apis/{slug}/…` (same as Flow public API)
- HS256 JWT (`DataApi:JwtSecret` = Flow project `auth.jwtSecret`) + optional Dev token mint
- Pilot allow-list, branch ACL, stored-proc + TVP, POPIA scrub (folded keys)
- Swagger, `EXPORT_REPORT.md`, launchSettings

**Not** exported: SQL passwords / live JWT secret values (set via user-secrets), MCP hosting, or non–Data-Api graphs.

Seed helper:

```powershell
$env:BOTFLOW_BASE = "http://127.0.0.1:8788"
$env:BOTFLOW_TOKEN = "<session jwt>"
$env:DATA_API_CREDENTIAL_ID = "<mssql credential id>"
node scripts/ensure-data-api.mjs
```

Endpoint map: [`scripts/data-api-endpoint-map.json`](../../scripts/data-api-endpoint-map.json) — uses `procedure` + `parameters` + `tableParameters`, not a Rust `operation` name.

## Add or change an op

1. **SQL** — add/alter a proc in `sql/data_api/004_procedures.sql` (use `@Branches ai.BranchList` when scoping by branch).
2. **Canvas** — `accessFilter` → `mssqlStoredProc` (set procedure + scalar params + TVP rows from `$json.branches`) → `popiaScrub` (edit deny/allow lists) → `apiRespond`.
3. Or add a row to the endpoint map and re-run `ensure-data-api.mjs`.

## TVP notes

`mssqlStoredProc.tableParameters` example:

```json
{
  "Branches": {
    "typeName": "ai.BranchList",
    "columns": ["BranchCode"],
    "rows": "={{ $json.branches }}"
  }
}
```

Tiberius has no native TVP RPC bind; the node declares a real UDT table variable, inserts rows, then `EXEC … @Branches=@Branches`.

## SQL (DBA)

```powershell
cd sql/data_api
.\apply_all.ps1
```

## Settings / POPIA

- `accessFilter`: `principalPaths` + MSSQL credential — resolves caller and loads **branches from user access** (EmployeeLookup). No pilot allow-list on the node (canvas cannot override who may call).
- `popiaScrub`: `deniedSubstrings` / `allowedKeys` on the node (seeded from `scripts/data-api-settings-seed.json`).
- Optional named pilot gate: API project `dataApi.pilotPrincipals` only (admin). Prefer Flow **User Access** (roles + project mapping); leave pilots empty when access is granted that way.
