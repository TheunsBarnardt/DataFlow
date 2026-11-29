use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeRegistry, NodeResult, PortDef,
};
use serde_json::json;
use std::sync::Arc;

fn meta(ty: &str, name: &str, description: &str) -> NodeMetadata {
    NodeMetadata {
        type_name: ty.into(),
        display_name: name.into(),
        category: "microsoft".into(),
        description: description.into(),
        version: 1,
        is_trigger: false,
        runtime_ready: matches!(ty, "outlook" | "microsoftGraph" | "dynamics"),
        inputs: vec![PortDef {
            id: "main".into(),
            name: "Main".into(),
        }],
        outputs: vec![PortDef {
            id: "main".into(),
            name: "Main".into(),
        }],
    }
}

fn graph_token(ctx: &ExecutionContext) -> Result<String, NodeError> {
    let cred_id = ctx
        .node
        .parameters
        .get("credentialId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(id) = cred_id {
        if let Some(data) = ctx.credentials.get(id) {
            for key in ["accessToken", "token", "access_token", "bearer"] {
                if let Some(t) = data.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                    return Ok(t.to_string());
                }
            }
            // OAuth-style nested
            if let Some(t) = data
                .pointer("/oauthTokenData/access_token")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                return Ok(t.to_string());
            }
        }
        return Err(NodeError::Config(format!(
            "credential '{id}' has no accessToken (store Graph bearer in credential data)"
        )));
    }
    std::env::var("MS_GRAPH_TOKEN")
        .map_err(|_| NodeError::Config("credentialId or MS_GRAPH_TOKEN required".into()))
}

async fn graph_get(token: &str, path: &str) -> Result<serde_json::Value, NodeError> {
    let url = if path.starts_with("http") {
        path.to_string()
    } else {
        format!("https://graph.microsoft.com/v1.0{}", path)
    };
    let resp = reqwest::Client::new()
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| NodeError::msg(e.to_string()))?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.unwrap_or(json!({}));
    if !status.is_success() {
        return Err(NodeError::msg(format!("graph {status}: {body}")));
    }
    Ok(body)
}

pub struct MicrosoftGraphNode;
#[async_trait]
impl NodeExecutor for MicrosoftGraphNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "microsoftGraph",
            "Microsoft Graph",
            "Call Microsoft Graph REST endpoints",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let token = graph_token(&ctx)?;
        let path = ctx
            .node
            .parameters
            .get("path")
            .or_else(|| ctx.node.parameters.get("url"))
            .and_then(|v| v.as_str())
            .unwrap_or("/me");
        let body = graph_get(&token, path).await?;
        Ok(NodeResult::single(vec![body]))
    }
}

pub struct OutlookNode;
#[async_trait]
impl NodeExecutor for OutlookNode {
    fn metadata(&self) -> NodeMetadata {
        meta("outlook", "Outlook", "Read Outlook mail via Graph (credentialId or MS_GRAPH_TOKEN)")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let token = graph_token(&ctx)?;
        let op = ctx
            .node
            .parameters
            .get("operation")
            .or_else(|| ctx.node.parameters.get("action"))
            .and_then(|v| v.as_str())
            .unwrap_or("listMessages");

        let top = ctx
            .node
            .parameters
            .get("top")
            .and_then(|v| v.as_u64())
            .unwrap_or(10)
            .clamp(1, 50);
        let select = ctx
            .node
            .parameters
            .get("select")
            .and_then(|v| v.as_str())
            .unwrap_or("id,subject,from,receivedDateTime,bodyPreview,isRead");
        let filter = ctx
            .node
            .parameters
            .get("filter")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let path = match op {
            "listMessages" | "getAll" => {
                let mut q = format!("/me/messages?$top={top}&$select={select}");
                if !filter.is_empty() {
                    q.push_str(&format!("&$filter={}", urlencoding::encode(filter)));
                }
                // Optional unread-only shortcut
                if ctx
                    .node
                    .parameters
                    .get("unreadOnly")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    && filter.is_empty()
                {
                    q.push_str("&$filter=isRead eq false");
                }
                q
            }
            "get" => {
                let id = ctx
                    .node
                    .parameters
                    .get("messageId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| NodeError::Config("messageId required for get".into()))?;
                format!("/me/messages/{id}")
            }
            "folders" | "mailFolders" => "/me/mailFolders".into(),
            other if other.starts_with('/') => other.to_string(),
            _ => format!("/me/messages?$top={top}&$select={select}"),
        };

        // Allow full path override
        let path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or(path);

        let body = graph_get(&token, &path).await?;
        // Flatten value array into items when present
        if let Some(arr) = body.get("value").and_then(|v| v.as_array()) {
            return Ok(NodeResult::single(arr.clone()));
        }
        Ok(NodeResult::single(vec![body]))
    }
}

pub struct ExcelOnlineNode;
#[async_trait]
impl NodeExecutor for ExcelOnlineNode {
    fn metadata(&self) -> NodeMetadata {
        let mut m = meta(
            "excelOnline",
            "Excel Online",
            "Work with Excel workbooks in OneDrive or SharePoint",
        );
        m.runtime_ready = false;
        m
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let token = graph_token(&ctx).unwrap_or_default();
        let path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("/me/drive/root/children");
        if token.is_empty() {
            return Ok(NodeResult::single(vec![json!({
                "error": "credentialId or MS_GRAPH_TOKEN required",
                "stub": true,
            })]));
        }
        let body = graph_get(&token, path)
            .await
            .unwrap_or_else(|e| json!({ "error": e.to_string() }));
        Ok(NodeResult::single(vec![body]))
    }
}

pub struct SharepointNode;
#[async_trait]
impl NodeExecutor for SharepointNode {
    fn metadata(&self) -> NodeMetadata {
        let mut m = meta(
            "sharepoint",
            "SharePoint",
            "Access SharePoint sites, lists, and files",
        );
        m.runtime_ready = false;
        m
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let token = graph_token(&ctx).unwrap_or_default();
        let site = ctx
            .node
            .parameters
            .get("siteId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let path = if site.is_empty() {
            "/sites?search=*".to_string()
        } else {
            format!("/sites/{site}")
        };
        if token.is_empty() {
            return Ok(NodeResult::single(vec![json!({
                "error": "credentialId or MS_GRAPH_TOKEN required",
                "stub": true,
            })]));
        }
        let body = graph_get(&token, &path)
            .await
            .unwrap_or_else(|e| json!({ "error": e.to_string() }));
        Ok(NodeResult::single(vec![body]))
    }
}

pub fn register(registry: &mut NodeRegistry) {
    registry.register(Arc::new(MicrosoftGraphNode));
    registry.register(Arc::new(OutlookNode));
    registry.register(Arc::new(ExcelOnlineNode));
    registry.register(Arc::new(SharepointNode));
    registry.register(Arc::new(crate::dataverse::DynamicsNode));
}
