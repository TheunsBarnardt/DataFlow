# Core node specs (MVP)

| Type | Trigger | Inputs | Outputs | Key parameters |
|------|---------|--------|---------|----------------|
| manual | yes | — | main | — |
| webhook | yes | — | main | `path` |
| schedule | yes | — | main | `triggerTimes[]` (mode → hour/minute/every X/custom cron); legacy `cron` / `intervalMinutes` still accepted — poller uses Mongo `schedules` (`crons`, `next_run_at`) |
| interval | yes | — | main | same cron compilation as schedule |
| httpRequest | no | main | main | `url`, `method`; auth via credential select/create (no inline secrets) |
| set | no | main | main | `values` / `json`, `keepOnlySet` |
| if | no | main | true, false | `field`, `operator`, `rightValue` / `value` |
| merge | no | main | main | — |
| wait | no | main | main | `amount` (ms) |
| executeWorkflow | no | main | main | `workflowId`, `wait` (default true) |
| mcpCall | no | main | main | `tool`, `arguments`, `serverUrl` / `credentialId` |
| code | no | main | main | Rhai `code` or `jsonOutput` |

## Integrations

| Type | Notes |
|------|-------|
| mssql | `query`, `server`/`MSSQL_SERVER`, `database`; Tiberius pooled TCP; MCP/API runs cannot override `query` from inputs |
| mssqlStoredProc | `procedure`, `parameters`, optional `tableParameters` (real SQL TVP / UDT); preferred for MCP/AI |
| accessFilter | `mode` (v1 `principalBranches`), credential, `principalPaths` — branches from user access; pilot allow-list is API project `dataApi.pilotPrincipals` only |
| popiaScrub | `deniedSubstrings`, `allowedKeys` — strip keys before respond |
| postgres | `query`, `connectionString`/`POSTGRES_URL`; MCP/API query-override blocked |
| postgresStoredProc | `procedure`, `parameters` object; preferred for MCP/AI |
| sendEmail | `credentialId` (smtp select/create), `to`, `subject`, `text`/`html`; env `SMTP_*` only as runtime fallback |
| readFile / writeFile | `path` under `BOTFLOW_FILE_ROOT` |
| ftp / ssh / ldap | `credentialId` select/create (connection secrets not on the node) |
| llm / aiTransform | `prompt`, `model`, `maxTokens`; allowlist via `LLM_MODEL_ALLOWLIST` |
| approval | `decision` or `APPROVAL_AUTO=1` |
| outlook | `credentialId` select/create; `operation`/`action` `listMessages`, `top`, `select`, `filter`, `unreadOnly` |
| microsoftGraph / excelOnline / sharepoint | `credentialId` select/create; Graph paths / workbook / sites+lists |
| formTrigger (On form submission) | n8n Form Trigger: fields UI, `/form` + `/form-test`, IP allowlist, ignore bots, basic auth, CSS/attribution, respond text/redirect; files → `binary.Media_Attachments` |
| form | n8n Form page / Form Ending (`text` / `redirect` / `showText` / `returnBinary`) after Form Trigger |
| convertToFile | n8n ops csv/html/rtf/ods/xls/xlsx/toJson/toText/toBinary/iCal + encoding/BOM → named binary bag |

## Event triggers

Hosted by `event_poller` (RSS, local file, Outlook, Teams, Redis, SSE probe) or HTTP ingress (`formTrigger`, `whatsappTrigger` on webhook paths). `activationTrigger` fires on activate; `errorTrigger` fires when a run fails. See `botflow_nodes_core::RUNTIME_READY_TYPES`.

## Runtime readiness

Activated (enabled) flows must only use `runtimeReady` types from the allowlist. Catalog types without specialized executors are refuse by `/activate`.

## Design vs runtime AI

- **Design-time:** Studio Agent may use LLM to build the graph.
- **Runtime:** Prefer deterministic nodes. Include `llm` / `aiTransform` only when the task needs generative AI.
