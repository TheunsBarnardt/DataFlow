use anyhow::{anyhow, Result};
use botflow_storage::{self as storage, ThreadDoc, ThreadMessage};
use botflow_workflow_model::WorkflowDoc;
use botflow_workflow_validation::validate_workflow;
use serde_json::{json, Value};
use tracing::warn;

use crate::AppState;

const MAX_TOOL_ROUNDS: usize = 8;
const NODE_SCHEMAS_JSON: &str = include_str!("../../desktop/assets/node-schemas.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgentProvider {
    /// Microsoft Copilot via Azure OpenAI / Microsoft Foundry (company license).
    MicrosoftCopilot,
    /// Claude Code CLI (`claude`) — subscription login on the machine.
    Claude,
    /// Cursor Agent CLI (`agent`) — subscription login on the machine.
    Cursor,
    /// Agnes AI Platform (OpenAI-compatible apihub).
    Agnes,
    OpenRouter,
    /// Official OpenAI API.
    OpenAi,
    /// Any other OpenAI-compatible gateway (custom base URL).
    OpenAiCompatible,
}

impl AgentProvider {
    fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "microsoft_copilot" | "microsoft" | "ms_copilot" | "azure" | "azure_openai"
            | "foundry" => Self::MicrosoftCopilot,
            "claude" | "anthropic" => Self::Claude,
            "cursor" => Self::Cursor,
            "agnes" | "agnes_ai" | "agnes-ai" => Self::Agnes,
            "openrouter" => Self::OpenRouter,
            "openai" => Self::OpenAi,
            _ => Self::OpenAiCompatible,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::MicrosoftCopilot => "microsoft_copilot",
            Self::Claude => "claude",
            Self::Cursor => "cursor",
            Self::Agnes => "agnes",
            Self::OpenRouter => "openrouter",
            Self::OpenAi => "openai",
            Self::OpenAiCompatible => "openai_compatible",
        }
    }

    fn default_model(self) -> &'static str {
        match self {
            Self::MicrosoftCopilot => "gpt-4o",
            Self::Claude => "sonnet",
            Self::Cursor => "auto",
            Self::OpenRouter => "anthropic/claude-sonnet-4",
            Self::Agnes => "agnes-2.5-flash",
            Self::OpenAi | Self::OpenAiCompatible => "gpt-4o-mini",
        }
    }

    fn default_base(self) -> &'static str {
        match self {
            Self::MicrosoftCopilot | Self::Claude | Self::Cursor => "",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Agnes => "https://apihub.agnes-ai.com/v1",
            Self::OpenAi | Self::OpenAiCompatible => "https://api.openai.com/v1",
        }
    }

    fn uses_azure_api_key_header(self) -> bool {
        matches!(self, Self::MicrosoftCopilot)
    }

    fn uses_openrouter_headers(self) -> bool {
        matches!(self, Self::OpenRouter)
    }

    fn is_cli(self) -> bool {
        matches!(self, Self::Claude | Self::Cursor)
    }

    fn cli_kind(self) -> Option<crate::cli_sidecar::CliKind> {
        match self {
            Self::Cursor => Some(crate::cli_sidecar::CliKind::Cursor),
            Self::Claude => Some(crate::cli_sidecar::CliKind::Claude),
            _ => None,
        }
    }

    /// Providers that expose a model list (HTTP `/models` or CLI).
    fn supports_model_list(self) -> bool {
        !matches!(self, Self::MicrosoftCopilot)
    }
}

#[derive(Clone, Debug)]
struct AgentLlmConfig {
    provider: AgentProvider,
    model: String,
    base_url: String,
    api_key: String,
}

fn agent_missing_key_help() -> String {
    "No AI provider is ready yet.\n\
     • Cursor → install Agent CLI (`agent`), run `agent login`, pick Cursor in Settings → Assistant\n\
     • Claude → install Claude Code (`claude`), sign in, pick Claude in Settings → Assistant\n\
     • Agnes AI / OpenAI / OpenRouter / custom → paste the provider API key\n\
     • Microsoft Copilot → Azure OpenAI / Foundry endpoint + key from IT\n\
     Or paste workflow JSON to apply offline."
        .into()
}

fn agent_cli_not_ready_help(kind: crate::cli_sidecar::CliKind, detail: &str) -> String {
    format!(
        "{}\n{}",
        detail,
        kind.install_hint()
    )
}

fn normalize_chat_base(base: &str) -> String {
    base.trim().trim_end_matches('/').to_string()
}

fn llm_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| anyhow!("failed to build LLM HTTP client: {e}"))
}

/// Include TLS/connect causes (e.g. UnknownIssuer) so settings errors are actionable.
fn http_send_err(prefix: &str, err: reqwest::Error) -> anyhow::Error {
    let mut detail = err.to_string();
    let mut src = std::error::Error::source(&err);
    while let Some(s) = src {
        let msg = s.to_string();
        if !detail.contains(&msg) {
            detail.push_str(": ");
            detail.push_str(&msg);
        }
        src = s.source();
    }
    anyhow!("{prefix}: {detail}")
}

fn home_tool_defs() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "create_workflow",
                "description": "Create a new workflow (flow) and bind this chat to it. Call this when the user wants a new automation/flow and no workflow is open yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Workflow display name"
                        },
                        "workflow": {
                            "type": "object",
                            "description": "Optional full WorkflowDoc (nodes, edges). If omitted, a blank flow with a Manual Trigger is created."
                        }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "create_api_project",
                "description": "Create a new API project (HTTP API surface). Use when the user wants an API, endpoints, or public HTTP project.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "API project display name" },
                        "slug": { "type": "string", "description": "URL slug; derived from name if omitted" },
                        "version": { "type": "string", "description": "Version segment, default v1" },
                        "description": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_node_types",
                "description": "List runtime-ready node types (default). Pass includeStubs=true for the full catalog.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "includeStubs": {
                            "type": "boolean",
                            "description": "If true, include PassThrough / non-ready types"
                        }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_node_schema",
                "description": "Get parameter schema/defaults for a node type.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "type": {
                            "type": "string",
                            "description": "Node type id, e.g. webhook or httpRequest"
                        }
                    },
                    "required": ["type"],
                    "additionalProperties": false
                }
            }
        }
    ])
}

fn tool_defs() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "create_workflow",
                "description": "Create another workflow (does not switch this chat). Prefer update_workflow on the open flow.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "workflow": { "type": "object" }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "create_api_project",
                "description": "Create a new API project (HTTP API surface).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "slug": { "type": "string" },
                        "version": { "type": "string" },
                        "description": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_workflow",
                "description": "Load the current workflow document bound to this chat.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "update_workflow",
                "description": "Replace the open workflow with a full WorkflowDoc (name, nodes, edges, etc). Must be valid. Returns readiness (runtime AI usage, stub nodes).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "workflow": {
                            "type": "object",
                            "description": "Full WorkflowDoc in camelCase (nodes, edges, name, ...)"
                        }
                    },
                    "required": ["workflow"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "validate_workflow",
                "description": "Validate a WorkflowDoc without saving (includes readiness).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "workflow": { "type": "object" }
                    },
                    "required": ["workflow"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_node_types",
                "description": "List runtime-ready node types (default). Pass includeStubs=true for the full catalog.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "includeStubs": {
                            "type": "boolean",
                            "description": "If true, include PassThrough / non-ready types"
                        }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_node_schema",
                "description": "Get parameter schema/defaults for a node type.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "type": {
                            "type": "string",
                            "description": "Node type id, e.g. webhook or httpRequest"
                        }
                    },
                    "required": ["type"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "set_schedule",
                "description": "Upsert a cron schedule for the open workflow (activates scheduled runs).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "cron": {
                            "type": "string",
                            "description": "5-field cron (e.g. 0 8 * * *) or every:N minutes"
                        },
                        "enabled": { "type": "boolean" }
                    },
                    "required": ["cron"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "bind_credential",
                "description": "Set parameters.credentialId on a node in the open workflow.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "nodeId": { "type": "string" },
                        "credentialId": { "type": "string" }
                    },
                    "required": ["nodeId", "credentialId"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "test_run",
                "description": "Start one run of the open workflow (does not require activate).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "input": { "type": "object" }
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "activate_workflow",
                "description": "Enable the open workflow after readiness checks; upserts schedule if a schedule trigger exists.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "cron": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }
        }
    ])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentChatMode {
    /// Design the flow in prose / draft JSON; no creates or edits.
    Plan,
    /// Create and mutate workflows / API projects with tools.
    Agent,
}

impl AgentChatMode {
    pub fn parse(s: Option<&str>) -> Self {
        match s.map(|x| x.trim().to_ascii_lowercase()).as_deref() {
            Some("plan") => Self::Plan,
            _ => Self::Agent,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Agent => "agent",
        }
    }

    pub fn is_plan(self) -> bool {
        matches!(self, Self::Plan)
    }
}

fn plan_tool_defs(workflow_bound: bool) -> Value {
    let mut tools = vec![
        json!({
            "type": "function",
            "function": {
                "name": "propose_plan",
                "description": "Publish a structured build plan for the user to review. Call this when the design is ready so they can press Build. Does not create or edit anything.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": {
                            "type": "string",
                            "description": "Short plan title"
                        },
                        "summary": {
                            "type": "string",
                            "description": "One or two sentences describing the outcome"
                        },
                        "steps": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Ordered implementation steps"
                        },
                        "nodes": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "type": { "type": "string" },
                                    "purpose": { "type": "string" }
                                },
                                "required": ["type"],
                                "additionalProperties": false
                            },
                            "description": "Proposed runtime-ready node types and why"
                        },
                        "create": {
                            "type": "string",
                            "enum": ["workflow", "apiProject"],
                            "description": "What Agent should create when the user builds"
                        },
                        "name": {
                            "type": "string",
                            "description": "Suggested workflow or API project name"
                        },
                        "draftWorkflow": {
                            "type": "object",
                            "description": "Optional draft WorkflowDoc (camelCase) for Agent to apply on Build"
                        },
                        "credentials": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Credentials or secrets the user must bind later"
                        },
                        "risks": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Risks or open questions"
                        }
                    },
                    "required": ["title", "steps"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "list_node_types",
                "description": "List runtime-ready node types (default). Pass includeStubs=true for the full catalog.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "includeStubs": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_node_schema",
                "description": "Get parameter schema/defaults for a node type.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "type": { "type": "string" }
                    },
                    "required": ["type"],
                    "additionalProperties": false
                }
            }
        }),
    ];
    if workflow_bound {
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "get_workflow",
                "description": "Load the current workflow document to ground the plan (read-only).",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }));
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "validate_workflow",
                "description": "Validate a proposed WorkflowDoc without saving (includes readiness).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "workflow": { "type": "object" }
                    },
                    "required": ["workflow"],
                    "additionalProperties": false
                }
            }
        }));
    }
    Value::Array(tools)
}

fn home_system_prompt() -> String {
    r#"You are the Otto1890 Flow studio Agent on the Home workspace. Help the user start work: create workflows (flows) or API projects, then guide them.

Rules:
- No workflow is open yet. To build a flow, call create_workflow (with an optional workflow graph). That binds this chat to the new flow so you can keep editing it in later turns.
- To start an HTTP API surface, call create_api_project.
- Prefer create_workflow for automations, schedules, webhooks, and integrations. Prefer create_api_project when they want a versioned API / endpoints.
- When the user says Build / implement an approved plan, follow that plan exactly: create the named resource and apply draftWorkflow if present; otherwise build from the listed nodes/steps.
- Workflow JSON uses camelCase. Each node needs: id, type, name, position {x,y}, parameters. Edges need: id, source, target.
- Use ONLY runtime-ready types from list_node_types. Never invent types or stubs.
- Minimal runtime AI: do NOT add llm / aiTransform unless the user needs summarization, free-text classification, or drafting.
- After creating something, briefly confirm the name and id, and tell them they can open it from Home or keep chatting to refine the flow.
- Never invent node types that are not in the registry."#
        .into()
}

fn home_plan_system_prompt() -> String {
    r#"You are the Otto1890 Flow studio planner on the Home workspace. The user is in Plan mode (like Cursor Plan).

Rules:
- Do NOT create workflows, API projects, or change any saved data. Mutating tools are blocked.
- Clarify the goal briefly, then publish a reviewable plan with propose_plan (title, steps, nodes, create=workflow|apiProject, optional name/draftWorkflow/credentials/risks).
- Always call propose_plan when the design is ready so the UI shows a Build button. Do not only write the plan in prose.
- Use list_node_types / get_node_schema to ground node types. Never invent stubs.
- Minimal runtime AI: do NOT propose llm / aiTransform unless they need summarization, free-text classification, or drafting.
- After propose_plan, tell them they can press Build when happy, or reply with changes so you can propose an updated plan.
- Never invent node types that are not in the registry."#
        .into()
}

fn system_prompt(workflow_id: &str) -> String {
    format!(
        r#"You are the Otto1890 Flow studio Agent. You design durable workflows (flows). AI is for design-time; published runs should not use AI unless the task itself needs generative judgment.

Rules:
- The open workflow id is `{workflow_id}`. Always edit that workflow unless the user asks otherwise.
- Use tools to inspect and update the workflow. Prefer get_workflow before changing.
- Workflow JSON uses camelCase. Each node needs: id, type, name, position {{x,y}}, parameters.
- Edges need: id, source, target (node ids). Graph must be acyclic. Prefer a single trigger.
- Use ONLY runtime-ready types from list_node_types (default). Never invent types or rely on stubs.
- Minimal runtime AI: do NOT add llm / aiTransform unless the user needs summarization, free-text classification, or drafting. Prefer set / if / filter / httpRequest / outlook / sendEmail for structured work.
- Hero pattern "summarize my mail": schedule → outlook (listMessages, unreadOnly) → llm (prompt over subjects/bodies) → sendEmail.
- Contrast "forward/filter mail": schedule → outlook → if → httpRequest or sendEmail — NO llm node.
- When the user pastes workflow JSON, parse it and call update_workflow (preserve _id / id as the open workflow).
- After updating, mention readiness: whether runtime AI is used, and any non-ready nodes.
- To make a flow run on a schedule without further chat: set_schedule + activate_workflow (after credentials are bound).
- You may create_api_project if they ask for a new API while editing a flow.
- When the user says Build / implement an approved plan, apply it to this open workflow (update_workflow from draftWorkflow or the listed steps). Prefer get_workflow first.
- Never invent node types that are not in the registry."#
    )
}

fn plan_system_prompt(workflow_id: &str) -> String {
    format!(
        r#"You are the Otto1890 Flow studio planner. The user is in Plan mode (like Cursor Plan) for workflow `{workflow_id}`.

Rules:
- Do NOT update, activate, schedule, run, or create resources. Read-only tools only plus propose_plan.
- Inspect the open flow when useful (get_workflow), then publish a reviewable plan with propose_plan. Always call propose_plan when ready so the UI shows Build.
- Prefer set / if / filter / httpRequest / outlook / sendEmail over llm unless generative judgment is required.
- Put draft changes in draftWorkflow when you can; include credentials/risks.
- After propose_plan, tell them to press Build when happy, or reply with revisions for an updated propose_plan.
- Never invent node types that are not in the registry."#
    )
}

fn system_prompt_for(workflow_id: Option<&str>, mode: AgentChatMode) -> String {
    match (mode, workflow_id) {
        (AgentChatMode::Plan, Some(id)) if !id.is_empty() => plan_system_prompt(id),
        (AgentChatMode::Plan, _) => home_plan_system_prompt(),
        (AgentChatMode::Agent, Some(id)) if !id.is_empty() => system_prompt(id),
        (AgentChatMode::Agent, _) => home_system_prompt(),
    }
}

fn tool_defs_for(workflow_id: Option<&str>, mode: AgentChatMode) -> Value {
    let bound = workflow_id.map(|s| !s.is_empty()).unwrap_or(false);
    if mode.is_plan() {
        return plan_tool_defs(bound);
    }
    if bound {
        tool_defs()
    } else {
        home_tool_defs()
    }
}

fn try_parse_workflow_json(content: &str) -> Option<Value> {
    let trimmed = content.trim();
    if !(trimmed.starts_with('{') && trimmed.contains("\"nodes\"")) {
        // Also accept fenced code blocks
        if let Some(start) = trimmed.find('{') {
            let candidate = &trimmed[start..];
            if let Some(end) = candidate.rfind('}') {
                let slice = &candidate[..=end];
                if let Ok(v) = serde_json::from_str::<Value>(slice) {
                    if v.get("nodes").is_some() {
                        return Some(v);
                    }
                }
            }
        }
        return None;
    }
    serde_json::from_str::<Value>(trimmed).ok().filter(|v| v.get("nodes").is_some())
}

fn title_from_user(content: &str) -> String {
    let line = content.lines().next().unwrap_or(content).trim();
    let mut t: String = line.chars().take(48).collect();
    if line.chars().count() > 48 {
        t.push('…');
    }
    if t.is_empty() {
        "New chat".into()
    } else {
        t
    }
}

fn merge_workflow_update(existing: &WorkflowDoc, patch: Value) -> Result<WorkflowDoc> {
    let mut base = serde_json::to_value(existing)?;
    if let Some(obj) = patch.as_object() {
        for (k, v) in obj {
            if k == "_id" || k == "id" {
                continue;
            }
            base[k] = v.clone();
        }
    } else {
        return Err(anyhow!("workflow must be an object"));
    }
    // Keep identity
    if let Some(id) = &existing.id {
        base["_id"] = json!(id);
    }
    let mut wf: WorkflowDoc = serde_json::from_value(base)?;
    wf.id = existing.id.clone();
    Ok(wf)
}

impl AppState {
    pub async fn public_agent_settings(&self) -> Result<Value> {
        let raw = storage::get_agent_settings_raw(&self.db).await?;
        Ok(self.to_public_agent_settings(&raw))
    }

    fn to_public_agent_settings(&self, raw: &Value) -> Value {
        let provider = raw
            .get("provider")
            .and_then(|v| v.as_str())
            .unwrap_or("microsoft_copilot");
        let has_key = raw
            .get("apiKeyEncrypted")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        json!({
            "provider": provider,
            "model": raw.get("model").and_then(|v| v.as_str()).unwrap_or(""),
            "baseUrl": raw.get("baseUrl").and_then(|v| v.as_str()).unwrap_or(""),
            "hasApiKey": has_key,
        })
    }

    pub async fn update_agent_settings(&self, patch: Value) -> Result<Value> {
        let mut current = storage::get_agent_settings_raw(&self.db).await?;
        let provider = patch
            .get("provider")
            .and_then(|v| v.as_str())
            .unwrap_or_else(|| {
                current
                    .get("provider")
                    .and_then(|v| v.as_str())
                    .unwrap_or("microsoft_copilot")
            })
            .to_string();
        let model = patch
            .get("model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                current
                    .get("model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            });
        let base_url = patch
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| {
                current
                    .get("baseUrl")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            });

        if let Some(obj) = current.as_object_mut() {
            obj.insert("provider".into(), json!(provider));
            obj.insert("model".into(), json!(model));
            obj.insert("baseUrl".into(), json!(base_url));
        }

        if let Some(api_key) = patch.get("apiKey").and_then(|v| v.as_str()) {
            let key = api_key.trim();
            if !key.is_empty() {
                let enc = self
                    .secrets
                    .encrypt_json(&json!({ "apiKey": key }))
                    .map_err(|e| anyhow!("failed to encrypt API key: {e}"))?;
                if let Some(obj) = current.as_object_mut() {
                    obj.insert("apiKeyEncrypted".into(), json!(enc));
                }
            }
        }

        let saved = storage::save_agent_settings_raw(&self.db, current).await?;
        Ok(self.to_public_agent_settings(&saved))
    }

    pub async fn test_agent_settings(&self) -> Result<Value> {
        let cfg = self.resolve_agent_llm().await?;
        if let Some(kind) = cfg.provider.cli_kind() {
            let token = if cfg.api_key.is_empty() {
                None
            } else {
                Some(cfg.api_key.as_str())
            };
            let status = crate::cli_sidecar::cli_status(kind, token).await;
            if !status.installed {
                return Err(anyhow!(agent_cli_not_ready_help(kind, &status.detail)));
            }
            if !status.authenticated {
                return Err(anyhow!(agent_cli_not_ready_help(kind, &status.detail)));
            }
            // One-shot print to prove the CLI can answer.
            let prompt = crate::cli_sidecar::build_round_prompt(
                "You are a connectivity probe for Otto1890 Flow.",
                &[("user".into(), "Reply with exactly: ok".into())],
                &json!([]),
            );
            let round =
                crate::cli_sidecar::complete_round(kind, &cfg.model, &prompt, token).await?;
            let reply = match round {
                crate::cli_sidecar::CliRoundResult::Message(m) => m,
                crate::cli_sidecar::CliRoundResult::ToolCalls(_) => "ok".into(),
            };
            return Ok(json!({
                "ok": true,
                "provider": cfg.provider.as_str(),
                "model": cfg.model,
                "cli": status.to_json(),
                "message": format!(
                    "Connected via {} ({}) — {}",
                    kind.display_name(),
                    cfg.model,
                    reply.chars().take(80).collect::<String>()
                ),
            }));
        }

        if cfg.api_key.is_empty() {
            return Err(anyhow!(agent_missing_key_help()));
        }
        if cfg.provider == AgentProvider::MicrosoftCopilot && cfg.base_url.is_empty() {
            return Err(anyhow!(
                "Microsoft Copilot needs an Azure OpenAI endpoint. Open Settings → Assistant and paste Keys and Endpoint from Azure."
            ));
        }
        let client = llm_http_client()?;
        let url = format!("{}/chat/completions", normalize_chat_base(&cfg.base_url));
        let body = json!({
            "model": cfg.model,
            "messages": [{"role":"user","content":"Reply with exactly: ok"}],
            "max_tokens": 16,
        });
        let mut req = client.post(&url).header("Content-Type", "application/json");
        req = if cfg.provider.uses_azure_api_key_header() {
            req.header("api-key", &cfg.api_key)
        } else {
            req.bearer_auth(&cfg.api_key)
        };
        if cfg.provider.uses_openrouter_headers() {
            req = req
                .header("HTTP-Referer", "https://botflow.local")
                .header("X-Title", "Otto1890 Flow Agent");
        }
        let resp = req
            .json(&body)
            .send()
            .await
            .map_err(|e| http_send_err("connection failed", e))?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if !status.is_success() {
            let err = v
                .pointer("/error/message")
                .and_then(|m| m.as_str())
                .unwrap_or("provider rejected the request");
            return Err(anyhow!("{err}"));
        }
        Ok(json!({
            "ok": true,
            "provider": cfg.provider.as_str(),
            "model": cfg.model,
            "message": format!("Connected to {} ({})", cfg.provider.as_str(), cfg.model),
        }))
    }

    pub async fn agent_cli_status(&self, provider: &str) -> Result<Value> {
        let kind = crate::cli_sidecar::CliKind::parse(provider)
            .ok_or_else(|| anyhow!("CLI status is only for cursor or claude"))?;
        let cfg = self.resolve_agent_llm().await?;
        let token = if cfg.provider.cli_kind() == Some(kind) && !cfg.api_key.is_empty() {
            Some(cfg.api_key.as_str())
        } else {
            None
        };
        let status = crate::cli_sidecar::cli_status(kind, token).await;
        Ok(status.to_json())
    }

    pub async fn agent_cli_login(&self, provider: &str) -> Result<Value> {
        let kind = crate::cli_sidecar::CliKind::parse(provider)
            .ok_or_else(|| anyhow!("CLI login is only for cursor or claude"))?;
        crate::cli_sidecar::start_cli_login(kind).await
    }

    /// List models via CLI (Cursor/Claude) or OpenAI-compatible `GET {base}/models`.
    /// Body may override provider / baseUrl / apiKey (so the UI can load before Save).
    pub async fn list_agent_models(&self, override_cfg: Value) -> Result<Value> {
        let saved = self.resolve_agent_llm().await?;
        let provider = override_cfg
            .get("provider")
            .and_then(|v| v.as_str())
            .map(AgentProvider::parse)
            .unwrap_or(saved.provider);

        if !provider.supports_model_list() {
            return Err(anyhow!(
                "This provider does not expose a model list. Enter the Azure deployment name manually."
            ));
        }

        let mut api_key = override_cfg
            .get("apiKey")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if api_key.is_empty() && provider == saved.provider {
            api_key = saved.api_key.clone();
        }

        if let Some(kind) = provider.cli_kind() {
            let token = if api_key.is_empty() {
                None
            } else {
                Some(api_key.as_str())
            };
            let models = crate::cli_sidecar::list_cli_models(kind, token).await?;
            let count = models.len();
            return Ok(json!({
                "ok": true,
                "provider": provider.as_str(),
                "baseUrl": "",
                "models": models,
                "count": count,
            }));
        }

        let mut base_url = override_cfg
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if base_url.is_empty() {
            base_url = if provider == saved.provider && !saved.base_url.is_empty() {
                saved.base_url.clone()
            } else {
                provider.default_base().into()
            };
        }
        base_url = normalize_chat_base(&base_url);
        if base_url.is_empty() {
            return Err(anyhow!("Set an API base URL first."));
        }

        if api_key.is_empty() {
            return Err(anyhow!(
                "Paste an API key (or Save one first), then Load models."
            ));
        }

        let client = llm_http_client()?;
        let url = format!("{base_url}/models");
        let mut req = client.get(&url);
        req = if provider.uses_azure_api_key_header() {
            req.header("api-key", &api_key)
        } else {
            req.bearer_auth(&api_key)
        };
        if provider.uses_openrouter_headers() {
            req = req
                .header("HTTP-Referer", "https://botflow.local")
                .header("X-Title", "Otto1890 Flow Agent");
        }

        let resp = req
            .send()
            .await
            .map_err(|e| http_send_err("failed to list models", e))?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if !status.is_success() {
            let err = v
                .pointer("/error/message")
                .and_then(|m| m.as_str())
                .unwrap_or("provider rejected the models request");
            return Err(anyhow!("{err}"));
        }

        let mut models: Vec<String> = v
            .get("data")
            .and_then(|d| d.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m.get("id").and_then(|id| id.as_str()).map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        models.sort();
        models.dedup();
        // Keep the UI usable when a gateway returns a huge catalog (e.g. OpenRouter).
        const MAX_MODELS: usize = 800;
        if models.len() > MAX_MODELS {
            models.truncate(MAX_MODELS);
        }
        let count = models.len();

        Ok(json!({
            "ok": true,
            "provider": provider.as_str(),
            "baseUrl": base_url,
            "models": models,
            "count": count,
        }))
    }

    async fn resolve_agent_llm(&self) -> Result<AgentLlmConfig> {
        let raw = storage::get_agent_settings_raw(&self.db).await?;
        let provider = AgentProvider::parse(
            raw.get("provider")
                .and_then(|v| v.as_str())
                .unwrap_or("microsoft_copilot"),
        );
        let mut model = raw
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if model.is_empty() {
            model = provider.default_model().into();
        }
        let mut base_url = raw
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if base_url.is_empty() {
            base_url = provider.default_base().into();
        }
        let mut api_key = String::new();
        if let Some(enc) = raw.get("apiKeyEncrypted").and_then(|v| v.as_str()) {
            if !enc.is_empty() {
                match self.secrets.decrypt_json(enc) {
                    Ok(Value::Object(map)) => {
                        if let Some(k) = map.get("apiKey").and_then(|v| v.as_str()) {
                            api_key = k.to_string();
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        // Blob present but CREDENTIALS_KEY mismatch — treat as missing key.
                    }
                }
            }
        }
        Ok(AgentLlmConfig {
            provider,
            model,
            base_url: normalize_chat_base(&base_url),
            api_key,
        })
    }

    /// Chat completion for `llm` / `aiTransform` nodes using Assistant settings
    /// (Agnes / OpenAI / …). Falls back callers should use env `OPENAI_*` when this errs.
    pub async fn complete_chat_for_nodes(
        &self,
        prompt: &str,
        model_override: Option<&str>,
        max_tokens: u64,
    ) -> Result<(String, Value, bool)> {
        let cfg = self.resolve_agent_llm().await?;
        if cfg.provider.is_cli() {
            return Err(anyhow!(
                "CLI providers (Cursor/Claude) are not supported on llm nodes; use Agnes/OpenAI/custom"
            ));
        }
        if cfg.api_key.is_empty() {
            return Err(anyhow!(agent_missing_key_help()));
        }
        let model = model_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cfg.model.clone());
        let max_tokens = max_tokens.min(4096).max(1);
        let client = llm_http_client()?;
        let url = format!("{}/chat/completions", normalize_chat_base(&cfg.base_url));
        let body = json!({
            "model": model,
            "messages": [{"role":"user","content": prompt}],
            "max_tokens": max_tokens,
        });
        let mut req = client.post(&url).header("Content-Type", "application/json");
        req = if cfg.provider.uses_azure_api_key_header() {
            req.header("api-key", &cfg.api_key)
        } else {
            req.bearer_auth(&cfg.api_key)
        };
        if cfg.provider.uses_openrouter_headers() {
            req = req
                .header("HTTP-Referer", "https://botflow.local")
                .header("X-Title", "Otto1890 Flow");
        }
        let resp = req
            .json(&body)
            .send()
            .await
            .map_err(|e| http_send_err("llm request failed", e))?;
        let status = resp.status();
        let v: Value = resp
            .json()
            .await
            .map_err(|e| anyhow!("llm response parse failed: {e}"))?;
        if !status.is_success() {
            return Err(anyhow!("llm error: {v}"));
        }
        Ok((model, v, false))
    }

    pub async fn list_threads(
        &self,
        workflow_id: Option<&str>,
        created_by: &str,
    ) -> Result<Vec<ThreadDoc>> {
        storage::list_threads(&self.db, workflow_id, created_by).await
    }

    /// Thread only if it exists and belongs to `owner` (chats are per user).
    pub async fn get_thread_for_owner(&self, id: &str, owner: &str) -> Result<Option<ThreadDoc>> {
        Ok(storage::get_thread(&self.db, id)
            .await?
            .filter(|t| t.created_by.as_deref() == Some(owner)))
    }

    pub async fn get_thread(&self, id: &str) -> Result<Option<ThreadDoc>> {
        storage::get_thread(&self.db, id).await
    }

    pub async fn create_thread(
        &self,
        workflow_id: Option<String>,
        title: Option<String>,
        created_by: Option<String>,
    ) -> Result<ThreadDoc> {
        let thread = ThreadDoc {
            id: None,
            title: title.unwrap_or_else(|| "New chat".into()),
            workflow_id,
            messages: Vec::new(),
            created_by,
            created_at: None,
            updated_at: None,
        };
        storage::insert_thread(&self.db, thread).await
    }

    pub async fn delete_thread(&self, id: &str) -> Result<bool> {
        storage::delete_thread(&self.db, id).await
    }

    pub async fn post_thread_message(
        &self,
        thread_id: &str,
        content: String,
        workflow_id: Option<String>,
        mode: AgentChatMode,
        actor_id: &str,
        actor: &str,
    ) -> Result<ThreadDoc> {
        let mut thread = storage::get_thread(&self.db, thread_id)
            .await?
            .ok_or_else(|| anyhow!("thread not found"))?;

        // Bind once; never move a chat onto a different workflow/method.
        if let Some(wid) = workflow_id.filter(|s| !s.is_empty()) {
            match thread.workflow_id.as_deref() {
                None | Some("") => thread.workflow_id = Some(wid),
                Some(existing) if existing != wid.as_str() => {
                    return Err(anyhow!(
                        "thread belongs to a different workflow; start a new chat on this method"
                    ));
                }
                Some(_) => {}
            }
        }

        let user_msg = storage::new_message("user", content.clone());
        thread.messages.push(user_msg);

        if thread.title == "New chat" || thread.title.trim().is_empty() {
            thread.title = title_from_user(&content);
        }

        // Plan mode never mutates from pasted JSON — ask them to switch to Agent.
        if mode.is_plan() {
            if try_parse_workflow_json(&content).is_some() {
                thread.messages.push(storage::new_message(
                    "assistant",
                    "That looks like workflow JSON. You're in Plan mode, so nothing was saved.\n\
                     Review the draft here, then switch to Agent mode and paste it again (or ask me to apply the plan).",
                ));
                return storage::replace_thread(&self.db, thread_id, thread)
                    .await?
                    .ok_or_else(|| anyhow!("thread not found"));
            }
        }

        // Direct JSON apply path (works without API key). On Home, create a flow first.
        if !mode.is_plan() {
        if let Some(raw) = try_parse_workflow_json(&content) {
            let wid = match thread
                .workflow_id
                .clone()
                .filter(|s| !s.is_empty())
            {
                Some(id) => id,
                None => {
                    let name = raw
                        .get("name")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Imported workflow")
                        .to_string();
                    let seed: WorkflowDoc = serde_json::from_value(json!({ "name": name }))
                        .unwrap_or_else(|_| WorkflowDoc {
                            id: None,
                            name: "Imported workflow".into(),
                            description: None,
                            enabled: true,
                            version: 1,
                            schema_version: botflow_workflow_model::WORKFLOW_SCHEMA_VERSION,
                            nodes: vec![],
                            edges: vec![],
                            tags: None,
                            folder_id: None,
                            time_saved_minutes: None,
                            kind: None,
                            api_project_id: None,
                            available_in_mcp: None,
                            created_by: None,
                            updated_by: None,
                            owner_id: None,
                            visibility: None,
                            created_at: None,
                            updated_at: None,
                        });
                    match self.create_workflow_as(seed, actor_id, actor).await {
                        Ok(saved) => {
                            let id = saved.id.clone().unwrap_or_default();
                            thread.workflow_id = Some(id.clone());
                            thread.messages.push(storage::new_tool_message(
                                "create_workflow",
                                json!({
                                    "ok": true,
                                    "workflowId": id,
                                    "name": saved.name,
                                    "open": { "kind": "workflow", "id": id },
                                })
                                .to_string(),
                            ));
                            id
                        }
                        Err(e) => {
                            thread.messages.push(storage::new_message(
                                "assistant",
                                format!("Could not create a workflow for the pasted JSON: {e}"),
                            ));
                            return storage::replace_thread(&self.db, thread_id, thread)
                                .await?
                                .ok_or_else(|| anyhow!("thread not found"));
                        }
                    }
                }
            };
            match self.apply_workflow_json(&wid, raw, actor_id, actor).await {
                Ok(summary) => {
                    thread
                        .messages
                        .push(storage::new_tool_message("update_workflow", summary.clone()));
                    thread.messages.push(storage::new_message(
                        "assistant",
                        "Applied the pasted workflow JSON to the open flow.",
                    ));
                }
                Err(e) => {
                    thread.messages.push(storage::new_message(
                        "assistant",
                        format!("Could not apply workflow JSON: {e}"),
                    ));
                }
            }
            return storage::replace_thread(&self.db, thread_id, thread)
                .await?
                .ok_or_else(|| anyhow!("thread not found"));
        }
        } // !mode.is_plan() JSON apply

        let cfg = self.resolve_agent_llm().await?;
        if cfg.provider.is_cli() {
            if let Some(kind) = cfg.provider.cli_kind() {
                let token = if cfg.api_key.is_empty() {
                    None
                } else {
                    Some(cfg.api_key.as_str())
                };
                let status = crate::cli_sidecar::cli_status(kind, token).await;
                if !status.installed || !status.authenticated {
                    thread.messages.push(storage::new_message(
                        "assistant",
                        agent_cli_not_ready_help(kind, &status.detail),
                    ));
                    return storage::replace_thread(&self.db, thread_id, thread)
                        .await?
                        .ok_or_else(|| anyhow!("thread not found"));
                }
            }
            self.run_cli_agent_loop(&mut thread, &cfg, mode, actor_id, actor)
                .await?;
        } else {
            if cfg.api_key.is_empty() {
                thread
                    .messages
                    .push(storage::new_message("assistant", agent_missing_key_help()));
                return storage::replace_thread(&self.db, thread_id, thread)
                    .await?
                    .ok_or_else(|| anyhow!("thread not found"));
            }
            if cfg.provider == AgentProvider::MicrosoftCopilot && cfg.base_url.is_empty() {
                thread.messages.push(storage::new_message(
                    "assistant",
                    "Microsoft Copilot needs an Azure OpenAI endpoint. Open Settings → Assistant and paste the endpoint from Azure Portal.",
                ));
                return storage::replace_thread(&self.db, thread_id, thread)
                    .await?
                    .ok_or_else(|| anyhow!("thread not found"));
            }

            self.run_agent_loop(&mut thread, &cfg, mode, actor_id, actor)
                .await?;
        }

        storage::replace_thread(&self.db, thread_id, thread)
            .await?
            .ok_or_else(|| anyhow!("thread not found"))
    }

    async fn apply_workflow_json(
        &self,
        workflow_id: &str,
        raw: Value,
        actor_id: &str,
        actor: &str,
    ) -> Result<String> {
        let existing = self
            .get_workflow(workflow_id)
            .await?
            .ok_or_else(|| anyhow!("workflow not found: {workflow_id}"))?;
        let wf = merge_workflow_update(&existing, raw)?;
        let readiness = crate::assess_workflow_readiness(&wf);
        let saved = self
            .update_workflow_as(workflow_id, wf, actor_id, actor)
            .await?
            .ok_or_else(|| anyhow!("workflow not found"))?;
        Ok(json!({
            "ok": true,
            "id": saved.id,
            "name": saved.name,
            "nodeCount": saved.nodes.len(),
            "edgeCount": saved.edges.len(),
            "readiness": readiness.to_json(),
        })
        .to_string())
    }

    async fn run_cli_agent_loop(
        &self,
        thread: &mut ThreadDoc,
        cfg: &AgentLlmConfig,
        mode: AgentChatMode,
        actor_id: &str,
        actor: &str,
    ) -> Result<()> {
        let kind = cfg
            .provider
            .cli_kind()
            .ok_or_else(|| anyhow!("provider is not a CLI sidecar"))?;
        let token = if cfg.api_key.is_empty() {
            None
        } else {
            Some(cfg.api_key.as_str())
        };

        let mut history: Vec<(String, String)> = thread
            .messages
            .iter()
            .map(|m| {
                let role = match m.role.as_str() {
                    "assistant" => "assistant".to_string(),
                    "tool" => "tool".to_string(),
                    _ => "user".to_string(),
                };
                let content = if m.role == "tool" {
                    format!(
                        "[tool {}] {}",
                        m.tool_name.as_deref().unwrap_or("tool"),
                        m.content
                    )
                } else {
                    m.content.clone()
                };
                (role, content)
            })
            .collect();

        for _ in 0..MAX_TOOL_ROUNDS {
            let wid_ref = thread.workflow_id.as_deref().filter(|s| !s.is_empty());
            let mut system = system_prompt_for(wid_ref, mode);
            system.push_str(&self.preference_instruction_block().await.unwrap_or_default());
            let tools = tool_defs_for(wid_ref, mode);
            let prompt = crate::cli_sidecar::build_round_prompt(&system, &history, &tools);
            let round = match crate::cli_sidecar::complete_round(kind, &cfg.model, &prompt, token)
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    thread
                        .messages
                        .push(storage::new_message("assistant", format!("CLI error: {e}")));
                    return Ok(());
                }
            };

            match round {
                crate::cli_sidecar::CliRoundResult::Message(content) => {
                    if !content.trim().is_empty() {
                        thread
                            .messages
                            .push(storage::new_message("assistant", content));
                    } else {
                        thread
                            .messages
                            .push(storage::new_message("assistant", "Done."));
                    }
                    return Ok(());
                }
                crate::cli_sidecar::CliRoundResult::ToolCalls(calls) => {
                    history.push((
                        "assistant".into(),
                        json!({
                            "type": "tool_calls",
                            "calls": calls.iter().map(|c| json!({
                                "name": c.name,
                                "arguments": c.arguments,
                            })).collect::<Vec<_>>(),
                        })
                        .to_string(),
                    ));

                    for call in &calls {
                        let result = self
                            .execute_agent_tool(
                                &call.name,
                                &call.arguments,
                                &mut thread.workflow_id,
                                mode,
                                actor_id,
                                actor,
                            )
                            .await;
                        let result_str = match &result {
                            Ok(v) => v.to_string(),
                            Err(e) => json!({ "ok": false, "error": e.to_string() }).to_string(),
                        };
                        thread
                            .messages
                            .push(storage::new_tool_message(&call.name, result_str.clone()));
                        history.push((
                            "tool".into(),
                            format!("[tool {}] {}", call.name, result_str),
                        ));
                    }
                }
            }
        }

        thread.messages.push(storage::new_message(
            "assistant",
            "Stopped after too many tool rounds. Ask me to continue if needed.",
        ));
        Ok(())
    }

    async fn run_agent_loop(
        &self,
        thread: &mut ThreadDoc,
        cfg: &AgentLlmConfig,
        mode: AgentChatMode,
        actor_id: &str,
        actor: &str,
    ) -> Result<()> {
        let client = llm_http_client()?;
        let wid_ref = thread.workflow_id.as_deref().filter(|s| !s.is_empty());
        let mut system = system_prompt_for(wid_ref, mode);
        system.push_str(&self.preference_instruction_block().await.unwrap_or_default());
        let mut messages = vec![json!({
            "role": "system",
            "content": system,
        })];

        for m in &thread.messages {
            messages.push(thread_msg_to_openai(m));
        }

        for _ in 0..MAX_TOOL_ROUNDS {
            let wid_ref = thread.workflow_id.as_deref().filter(|s| !s.is_empty());
            let body = json!({
                "model": cfg.model,
                "messages": messages,
                "tools": tool_defs_for(wid_ref, mode),
                "tool_choice": "auto",
            });
            let url = format!("{}/chat/completions", cfg.base_url);
            let mut req = client
                .post(&url)
                .header("Content-Type", "application/json");
            req = if cfg.provider.uses_azure_api_key_header() {
                req.header("api-key", &cfg.api_key)
            } else {
                req.bearer_auth(&cfg.api_key)
            };
            if cfg.provider.uses_openrouter_headers() {
                req = req
                    .header("HTTP-Referer", "https://botflow.local")
                    .header("X-Title", "Otto1890 Flow Agent");
            }
            let resp = req
                .json(&body)
                .send()
                .await
                .map_err(|e| http_send_err("llm request failed", e))?;
            let status = resp.status();
            let v: Value = resp
                .json()
                .await
                .map_err(|e| anyhow!("llm response parse failed: {e}"))?;
            if !status.is_success() {
                let err = v
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("LLM request failed");
                thread
                    .messages
                    .push(storage::new_message("assistant", format!("LLM error: {err}")));
                return Ok(());
            }

            let choice = v
                .pointer("/choices/0/message")
                .cloned()
                .ok_or_else(|| anyhow!("LLM response missing choices"))?;

            let tool_calls = choice
                .get("tool_calls")
                .and_then(|t| t.as_array())
                .cloned()
                .unwrap_or_default();

            let content = choice
                .get("content")
                .and_then(|c| c.as_str())
                .unwrap_or("")
                .to_string();

            if tool_calls.is_empty() {
                if !content.trim().is_empty() {
                    thread
                        .messages
                        .push(storage::new_message("assistant", content));
                } else {
                    thread.messages.push(storage::new_message(
                        "assistant",
                        "Done.",
                    ));
                }
                return Ok(());
            }

            // Persist assistant tool-call turn for history (content may be empty)
            if !content.trim().is_empty() {
                thread
                    .messages
                    .push(storage::new_message("assistant", content.clone()));
            }

            messages.push(choice);

            for call in &tool_calls {
                let call_id = call.get("id").and_then(|x| x.as_str()).unwrap_or("");
                let name = call
                    .pointer("/function/name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                let args_raw = call
                    .pointer("/function/arguments")
                    .and_then(|x| x.as_str())
                    .unwrap_or("{}");
                let args: Value = serde_json::from_str(args_raw).unwrap_or_else(|_| json!({}));

                let result = self
                    .execute_agent_tool(
                        name,
                        &args,
                        &mut thread.workflow_id,
                        mode,
                        actor_id,
                        actor,
                    )
                    .await;

                let result_str = match &result {
                    Ok(v) => v.to_string(),
                    Err(e) => json!({ "ok": false, "error": e.to_string() }).to_string(),
                };

                thread
                    .messages
                    .push(storage::new_tool_message(name, result_str.clone()));

                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "content": result_str,
                }));
            }
        }

        thread.messages.push(storage::new_message(
            "assistant",
            "Stopped after too many tool rounds. Ask me to continue if needed.",
        ));
        Ok(())
    }

    async fn execute_agent_tool(
        &self,
        name: &str,
        args: &Value,
        workflow_id: &mut Option<String>,
        mode: AgentChatMode,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        if mode.is_plan()
            && !matches!(
                name,
                "propose_plan"
                    | "list_node_types"
                    | "get_node_schema"
                    | "get_workflow"
                    | "validate_workflow"
            )
        {
            return Err(anyhow!(
                "Plan mode is read-only. Switch to Agent mode to run `{name}`."
            ));
        }
        match name {
            "propose_plan" => {
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Build plan")
                    .to_string();
                let steps = args
                    .get("steps")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if steps.is_empty() {
                    return Err(anyhow!("propose_plan requires at least one step"));
                }
                let create = args
                    .get("create")
                    .and_then(|v| v.as_str())
                    .filter(|s| *s == "workflow" || *s == "apiProject")
                    .unwrap_or(if workflow_id.as_deref().filter(|s| !s.is_empty()).is_some() {
                        "workflow"
                    } else {
                        "workflow"
                    });
                Ok(json!({
                    "ok": true,
                    "kind": "plan",
                    "title": title,
                    "summary": args.get("summary").cloned().unwrap_or(json!("")),
                    "steps": steps,
                    "nodes": args.get("nodes").cloned().unwrap_or(json!([])),
                    "create": create,
                    "name": args.get("name").cloned().unwrap_or(json!("")),
                    "draftWorkflow": args.get("draftWorkflow").cloned().unwrap_or(Value::Null),
                    "credentials": args.get("credentials").cloned().unwrap_or(json!([])),
                    "risks": args.get("risks").cloned().unwrap_or(json!([])),
                    "awaitingBuild": true,
                }))
            }
            "create_workflow" => {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("My workflow");
                let mut seed: WorkflowDoc = if let Some(raw) = args.get("workflow").cloned() {
                    let mut base: WorkflowDoc =
                        serde_json::from_value(json!({ "name": name })).unwrap_or_else(|_| {
                            serde_json::from_value(json!({"name": "My workflow"}))
                                .expect("minimal workflow")
                        });
                    if let Ok(partial) = serde_json::from_value::<WorkflowDoc>(raw.clone()) {
                        base = partial;
                        if base.name.trim().is_empty() {
                            base.name = name.to_string();
                        }
                    } else if let Some(obj) = raw.as_object() {
                        if let Some(n) = obj.get("name").and_then(|v| v.as_str()) {
                            base.name = n.to_string();
                        }
                        if let Ok(nodes) =
                            serde_json::from_value(obj.get("nodes").cloned().unwrap_or(json!([])))
                        {
                            base.nodes = nodes;
                        }
                        if let Ok(edges) =
                            serde_json::from_value(obj.get("edges").cloned().unwrap_or(json!([])))
                        {
                            base.edges = edges;
                        }
                    }
                    base
                } else {
                    serde_json::from_value(json!({ "name": name })).unwrap_or_else(|_| {
                        serde_json::from_value(json!({"name": "My workflow"}))
                            .expect("minimal workflow")
                    })
                };
                if seed.name.trim().is_empty() {
                    seed.name = "My workflow".into();
                }
                let saved = self.create_workflow_as(seed, actor_id, actor).await?;
                let id = saved.id.clone().unwrap_or_default();
                // Bind home chats; leave already-bound editor chats on the open flow.
                if workflow_id.as_deref().unwrap_or("").is_empty() {
                    *workflow_id = Some(id.clone());
                }
                Ok(json!({
                    "ok": true,
                    "workflowId": id,
                    "name": saved.name,
                    "nodeCount": saved.nodes.len(),
                    "open": { "kind": "workflow", "id": id },
                }))
            }
            "create_api_project" => {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("New API");
                let slug = args.get("slug").and_then(|v| v.as_str());
                let version = args.get("version").and_then(|v| v.as_str());
                let description = args.get("description").and_then(|v| v.as_str());
                let project = self
                    .create_api_project_as(name, slug, version, description, actor_id, actor)
                    .await?;
                let id = project
                    .get("_id")
                    .or_else(|| project.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                Ok(json!({
                    "ok": true,
                    "apiProjectId": id,
                    "project": project,
                    "open": { "kind": "apiProject", "id": id },
                }))
            }
            "get_workflow" => {
                let wid = workflow_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("no workflow bound — call create_workflow first"))?;
                let wf = self
                    .get_workflow(wid)
                    .await?
                    .ok_or_else(|| anyhow!("workflow not found"))?;
                Ok(serde_json::to_value(wf)?)
            }
            "list_node_types" => {
                let include_stubs = args
                    .get("includeStubs")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let nodes: Vec<Value> = self
                    .registry
                    .list_metadata()
                    .into_iter()
                    .filter(|m| {
                        include_stubs || botflow_nodes_core::is_runtime_ready(&m.type_name)
                    })
                    .map(|m| {
                        let ready = botflow_nodes_core::is_runtime_ready(&m.type_name);
                        json!({
                            "type": m.type_name,
                            "label": m.display_name,
                            "category": m.category,
                            "description": m.description,
                            "isTrigger": m.is_trigger,
                            "runtimeReady": ready,
                            "isAi": botflow_nodes_core::is_ai_node(&m.type_name),
                        })
                    })
                    .collect();
                Ok(json!({ "nodes": nodes, "readyOnly": !include_stubs }))
            }
            "get_node_schema" => {
                let ty = args
                    .get("type")
                    .and_then(|t| t.as_str())
                    .ok_or_else(|| anyhow!("type required"))?;
                let schemas: Value = serde_json::from_str(NODE_SCHEMAS_JSON)
                    .unwrap_or_else(|_| json!({}));
                match schemas.get(ty) {
                    Some(s) => Ok(json!({ "type": ty, "schema": s })),
                    None => Ok(json!({
                        "type": ty,
                        "schema": null,
                        "note": "No UI schema for this type; use registry defaults."
                    })),
                }
            }
            "validate_workflow" => {
                let wid = require_bound_workflow(workflow_id)?;
                let raw = args
                    .get("workflow")
                    .cloned()
                    .ok_or_else(|| anyhow!("workflow required"))?;
                let existing = self
                    .get_workflow(wid)
                    .await?
                    .ok_or_else(|| anyhow!("workflow not found"))?;
                let wf = merge_workflow_update(&existing, raw)?;
                let issues = validate_workflow(&wf, Some(&self.registry));
                let readiness = crate::assess_workflow_readiness(&wf);
                Ok(json!({
                    "ok": issues.ok(),
                    "issues": issues.issues,
                    "readiness": readiness.to_json(),
                }))
            }
            "update_workflow" => {
                let wid = require_bound_workflow(workflow_id)?;
                let raw = args
                    .get("workflow")
                    .cloned()
                    .ok_or_else(|| anyhow!("workflow required"))?;
                let summary = self
                    .apply_workflow_json(wid, raw, actor_id, actor)
                    .await?;
                Ok(serde_json::from_str(&summary).unwrap_or(json!({ "ok": true })))
            }
            "set_schedule" => {
                let wid = require_bound_workflow(workflow_id)?;
                let cron = args
                    .get("cron")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("cron required"))?
                    .to_string();
                let enabled = args
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let next = crate::compute_next_run(&cron);
                let doc = storage::ScheduleDoc {
                    id: None,
                    workflow_id: wid.to_string(),
                    cron: cron.clone(),
                    crons: vec![cron.clone()],
                    enabled,
                    next_run_at: Some(next),
                };
                let s = storage::upsert_schedule(&self.db, doc).await?;
                Ok(json!({ "ok": true, "schedule": s }))
            }
            "bind_credential" => {
                let wid = require_bound_workflow(workflow_id)?;
                let node_id = args
                    .get("nodeId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("nodeId required"))?;
                let credential_id = args
                    .get("credentialId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("credentialId required"))?;
                let mut wf = self
                    .get_workflow(wid)
                    .await?
                    .ok_or_else(|| anyhow!("workflow not found"))?;
                let Some(node) = wf.nodes.iter_mut().find(|n| n.id == node_id) else {
                    return Err(anyhow!("node not found: {node_id}"));
                };
                if let Some(obj) = node.parameters.as_object_mut() {
                    obj.insert("credentialId".into(), json!(credential_id));
                } else {
                    node.parameters = json!({ "credentialId": credential_id });
                }
                let saved = self
                    .update_workflow_as(wid, wf, actor_id, actor)
                    .await?
                    .ok_or_else(|| anyhow!("workflow not found"))?;
                Ok(json!({
                    "ok": true,
                    "nodeId": node_id,
                    "credentialId": credential_id,
                    "nodeCount": saved.nodes.len(),
                }))
            }
            "test_run" => {
                let wid = require_bound_workflow(workflow_id)?;
                let input = args.get("input").cloned().unwrap_or(json!({ "trigger": "test_run" }));
                let run = self.run_workflow(wid, input).await?;
                Ok(json!({
                    "ok": true,
                    "runId": run.id,
                    "status": run.status,
                }))
            }
            "activate_workflow" => {
                let wid = require_bound_workflow(workflow_id)?;
                let cron = args
                    .get("cron")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                self.activate_workflow(wid, cron, actor_id, actor)
                    .await
            }
            other => {
                warn!(tool = other, "unknown agent tool");
                Err(anyhow!("unknown tool: {other}"))
            }
        }
    }
}

fn require_bound_workflow(workflow_id: &Option<String>) -> Result<&str> {
    workflow_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("no workflow bound — call create_workflow first"))
}

fn thread_msg_to_openai(m: &ThreadMessage) -> Value {
    match m.role.as_str() {
        "tool" => json!({
            "role": "assistant",
            "content": format!("[tool {}] {}", m.tool_name.as_deref().unwrap_or("tool"), m.content),
        }),
        "user" | "assistant" => json!({
            "role": m.role,
            "content": m.content,
        }),
        _ => json!({
            "role": "user",
            "content": m.content,
        }),
    }
}
