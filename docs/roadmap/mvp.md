# MVP scope

## Nodes (must)
Manual Trigger, Webhook Trigger, HTTP Request, Set/Transform, IF/Branch, Merge

## Nodes (ready for durable activate)
Wait, Schedule (cron poller + `ScheduleDoc.next_run_at`), Outlook (`credentialId` / `MS_GRAPH_TOKEN`), Send Email (`credentialId` / SMTP env), LLM (runtime AI only when the task needs it)

## Demo workflows
- Manual Trigger → Set Data → (Parallel HTTP A + HTTP B) → Merge → IF → Output
- **Summarize mail (AI at runtime):** Schedule → Outlook list → LLM → Send Email
- **Filter/forward (no AI):** Schedule → Outlook → IF → HTTP / Send Email

## Activate (not “publish”)
- `WorkflowDoc.enabled` + optional `/api/workflows/{id}/activate`
- Activate refuses graphs with non-`runtimeReady` / PassThrough stub nodes
- Studio shows a runtime-AI badge (“Uses AI at runtime” vs “No AI at runtime”)

## First usable release
- Independent `botflow-server` + MongoDB
- Dioxus desktop studio manages local engine
- Create/validate/save/activate/import/export
- Core nodes, bounded parallelism, SSE, persisted runs
- Schedule poller fires due `ScheduleDoc` rows
- Timeout/retry/cancel visible; credentials redacted
- Studio Agent designs flows (design-time AI); runtime stays lean

## Comparison
Branch `typesctipt` = TypeScript stack. Branch `rust` = Rust crates + Dioxus studio.
