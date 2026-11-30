# Core node specs (MVP)

| Type | Trigger | Inputs | Outputs | Key parameters |
|------|---------|--------|---------|----------------|
| manual | yes | — | main | — |
| webhook | yes | — | main | `path` |
| schedule | yes | — | main | `triggerTimes[]` (mode → hour/minute/every X/custom cron); legacy `cron` / `intervalMinutes` still accepted — poller uses Mongo `schedules` (`crons`, `next_run_at`) |
| httpRequest | no | main | main | `url`, `method`, `headers`, `body` |
| set | no | main | main | `values` / `json`, `keepOnlySet` |
| if | no | main | true, false | `field`, `operator`, `rightValue` / `value` |
| merge | no | main | main | — |
| wait | no | main | main | `amount` (ms) |

## Integrations

| Type | Notes |
|------|-------|
| mssql | `query`, `server`/`MSSQL_SERVER`, `database`; Tiberius pooled TCP |
| postgres | `query`, `connectionString`/`POSTGRES_URL` |
| sendEmail | `to`, `subject`, `text`; prefer `credentialId` (smtp), else `SMTP_HOST`/`USER`/`PASSWORD`/`FROM` |
| readFile / writeFile | `path` under `BOTFLOW_FILE_ROOT` |
| llm | `prompt`, `model`, `maxTokens`; allowlist via `LLM_MODEL_ALLOWLIST` — use only when the task needs generative AI |
| approval | `decision` or `APPROVAL_AUTO=1` |
| outlook | `operation`/`action` `listMessages`, `top`, `select`, `filter`, `unreadOnly`; prefer `credentialId` with `accessToken`, else `MS_GRAPH_TOKEN` |
| microsoftGraph | `path` / `url`; same credential resolution as outlook |

## Runtime readiness

Activated (enabled) flows must only use `runtimeReady` types. PassThrough stubs and execute-noop event triggers (`outlookTrigger`, `mcpCall`, …) are refused by `/activate`. See `botflow_nodes_core::RUNTIME_READY_TYPES`.

## Design vs runtime AI

- **Design-time:** Studio Agent may use LLM to build the graph.
- **Runtime:** Prefer deterministic nodes. Include `llm` only for summarization / free-text classification / drafting.
