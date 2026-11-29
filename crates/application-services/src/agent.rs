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
    /// Claude — typically via OpenRouter until an Anthropic key is available.
    Claude,
    /// Cursor app has no public API; treated like OpenRouter for model access.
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
            Self::Claude | Self::Cursor | Self::OpenRouter => "anthropic/claude-sonnet-4",
            Self::Agnes => "agnes-2.5-flash",
            Self::OpenAi | Self::OpenAiCompatible => "gpt-4o-mini",
        }
    }

    fn default_base(self) -> &'static str {
        match self {
            Self::MicrosoftCopilot => "",
            // Claude/Cursor apps are not APIs — default traffic through OpenRouter.
            Self::Claude | Self::Cursor | Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Agnes => "https://apihub.agnes-ai.com/v1",
            Self::OpenAi | Self::OpenAiCompatible => "https://api.openai.com/v1",
        }
    }

    fn uses_azure_api_key_header(self) -> bool {
        matches!(self, Self::MicrosoftCopilot)
    }

    fn uses_openrouter_headers(self) -> bool {
        matches!(self, Self::OpenRouter | Self::Claude | Self::Cursor)
    }

    /// Providers that expose OpenAI-style `GET /models`.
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
    "No AI API key is configured yet.\n\
     • Agnes AI → paste your Agnes Platform API key (Settings → Assistant → Agnes AI)\n\
     • OpenAI / OpenRouter / custom → paste the provider API key\n\
     • Microsoft Copilot → Azure OpenAI / Foundry endpoint + key from IT\n\
     • Claude or Cursor apps → use OpenRouter (or Agnes) with a key\n\
     Or paste workflow JSON to apply offline."
        .into()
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

fn tool_defs() -> Value {
    json!([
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

fn system_prompt(workflow_id: &str) -> String {
    format!(
        r#"You are the BotFlow studio Agent. You design durable workflows (flows). AI is for design-time; published runs should not use AI unless the task itself needs generative judgment.

Rules:
- The open workflow id is `{workflow_id}`. Always edit that workflow unless the user asks otherwise.
- Use tools to inspect and update the workflow. Prefer get_workflow before changing.
- Workflow JSON uses camelCase. Each node needs: id, type, name, position {{x,y}}, parameters.
- Edges need: id, source, target (node ids). Graph must be acyclic. Prefer a single trigger.
- Use ONLY runtime-ready types from list_node_types (default). Never invent types or rely on stubs (outlookTrigger, mcpCall, ftp, …).
- Minimal runtime AI: do NOT add llm / aiTransform unless the user needs summarization, free-text classification, or drafting. Prefer set / if / filter / httpRequest / outlook / sendEmail for structured work.
- Hero pattern "summarize my mail": schedule → outlook (listMessages, unreadOnly) → llm (prompt over subjects/bodies) → sendEmail.
- Contrast "forward/filter mail": schedule → outlook → if → httpRequest or sendEmail — NO llm node.
- When the user pastes workflow JSON, parse it and call update_workflow (preserve _id / id as the open workflow).
- After updating, mention readiness: whether runtime AI is used, and any non-ready nodes.
- To make a flow run on a schedule without further chat: set_schedule + activate_workflow (after credentials are bound).
- Never invent node types that are not in the registry."#
    )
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
                .header("X-Title", "BotFlow Agent");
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

    /// List models via OpenAI-compatible `GET {base}/models`.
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

        let mut api_key = override_cfg
            .get("apiKey")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if api_key.is_empty() {
            api_key = saved.api_key;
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
                .header("X-Title", "BotFlow Agent");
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
                if let Ok(Value::Object(map)) = self.secrets.decrypt_json(enc) {
                    if let Some(k) = map.get("apiKey").and_then(|v| v.as_str()) {
                        api_key = k.to_string();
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

    pub async fn list_threads(&self) -> Result<Vec<ThreadDoc>> {
        storage::list_threads(&self.db).await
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
        actor_id: &str,
        actor: &str,
    ) -> Result<ThreadDoc> {
        let mut thread = storage::get_thread(&self.db, thread_id)
            .await?
            .ok_or_else(|| anyhow!("thread not found"))?;

        if let Some(wid) = workflow_id.filter(|s| !s.is_empty()) {
            thread.workflow_id = Some(wid);
        }

        let user_msg = storage::new_message("user", content.clone());
        thread.messages.push(user_msg);

        if thread.title == "New chat" || thread.title.trim().is_empty() {
            thread.title = title_from_user(&content);
        }

        let wid = thread
            .workflow_id
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("workflowId is required — open a workflow and try again"))?;

        // Direct JSON apply path (works without API key)
        if let Some(raw) = try_parse_workflow_json(&content) {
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

        let cfg = self.resolve_agent_llm().await?;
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

        self.run_agent_loop(&mut thread, &wid, &cfg, actor_id, actor)
            .await?;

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

    async fn run_agent_loop(
        &self,
        thread: &mut ThreadDoc,
        workflow_id: &str,
        cfg: &AgentLlmConfig,
        actor_id: &str,
        actor: &str,
    ) -> Result<()> {
        let client = llm_http_client()?;
        let mut system = system_prompt(workflow_id);
        system.push_str(&self.preference_instruction_block().await.unwrap_or_default());
        let mut messages = vec![json!({
            "role": "system",
            "content": system,
        })];

        for m in &thread.messages {
            messages.push(thread_msg_to_openai(m));
        }

        for _ in 0..MAX_TOOL_ROUNDS {
            let body = json!({
                "model": cfg.model,
                "messages": messages,
                "tools": tool_defs(),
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
                    .header("X-Title", "BotFlow Agent");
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
                    .execute_agent_tool(name, &args, workflow_id, actor_id, actor)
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
        workflow_id: &str,
        actor_id: &str,
        actor: &str,
    ) -> Result<Value> {
        match name {
            "get_workflow" => {
                let wf = self
                    .get_workflow(workflow_id)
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
                let raw = args
                    .get("workflow")
                    .cloned()
                    .ok_or_else(|| anyhow!("workflow required"))?;
                let existing = self
                    .get_workflow(workflow_id)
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
                let raw = args
                    .get("workflow")
                    .cloned()
                    .ok_or_else(|| anyhow!("workflow required"))?;
                let summary = self
                    .apply_workflow_json(workflow_id, raw, actor_id, actor)
                    .await?;
                Ok(serde_json::from_str(&summary).unwrap_or(json!({ "ok": true })))
            }
            "set_schedule" => {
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
                    workflow_id: workflow_id.to_string(),
                    cron: cron.clone(),
                    enabled,
                    next_run_at: Some(next),
                };
                let s = storage::upsert_schedule(&self.db, doc).await?;
                Ok(json!({ "ok": true, "schedule": s }))
            }
            "bind_credential" => {
                let node_id = args
                    .get("nodeId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("nodeId required"))?;
                let credential_id = args
                    .get("credentialId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("credentialId required"))?;
                let mut wf = self
                    .get_workflow(workflow_id)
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
                    .update_workflow_as(workflow_id, wf, actor_id, actor)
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
                let input = args.get("input").cloned().unwrap_or(json!({ "trigger": "test_run" }));
                let run = self.run_workflow(workflow_id, input).await?;
                Ok(json!({
                    "ok": true,
                    "runId": run.id,
                    "status": run.status,
                }))
            }
            "activate_workflow" => {
                let cron = args
                    .get("cron")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                self.activate_workflow(workflow_id, cron, actor_id, actor)
                    .await
            }
            other => {
                warn!(tool = other, "unknown agent tool");
                Err(anyhow!("unknown tool: {other}"))
            }
        }
    }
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
