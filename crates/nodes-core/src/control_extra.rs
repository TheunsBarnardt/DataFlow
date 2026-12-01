use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeRegistry, NodeResult, PortDef,
};
use serde_json::json;
use std::sync::Arc;

fn meta(ty: &str, name: &str, description: &str, outs: Vec<PortDef>) -> NodeMetadata {
    NodeMetadata {
        type_name: ty.into(),
        display_name: name.into(),
        category: "control".into(),
        description: description.into(),
        version: 1,
        is_trigger: false,
        runtime_ready: true,
        inputs: vec![PortDef {
            id: "main".into(),
            name: "Main".into(),
        }],
        outputs: outs,
    }
}

pub struct SwitchNode;
#[async_trait]
impl NodeExecutor for SwitchNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "switch",
            "Switch",
            "Route items to different branches by matching rules",
            vec![
                PortDef {
                    id: "0".into(),
                    name: "0".into(),
                },
                PortDef {
                    id: "1".into(),
                    name: "1".into(),
                },
                PortDef {
                    id: "default".into(),
                    name: "Default".into(),
                },
            ],
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let field = ctx
            .node
            .parameters
            .get("field")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let rules = ctx
            .node
            .parameters
            .get("rules")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut handle = "default".to_string();
        let item = ctx.input_items.first().cloned().unwrap_or(json!({}));
        let val = if field.is_empty() {
            item.clone()
        } else {
            item.get(field).cloned().unwrap_or(serde_json::Value::Null)
        };
        for (i, rule) in rules.iter().enumerate() {
            let expected = rule.get("value").cloned().unwrap_or(serde_json::Value::Null);
            if val == expected {
                handle = i.to_string();
                break;
            }
        }
        Ok(NodeResult::branched(&handle, ctx.input_items))
    }
}

pub struct NoOpNode;
#[async_trait]
impl NodeExecutor for NoOpNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "noOp",
            "No Operation",
            "Pass items through unchanged",
            vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        Ok(NodeResult::single(ctx.input_items))
    }
}

pub struct StopAndErrorNode;
#[async_trait]
impl NodeExecutor for StopAndErrorNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "stopAndError",
            "Stop and Error",
            "Stop the workflow and raise an error",
            vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let msg = ctx
            .node
            .parameters
            .get("message")
            .or_else(|| ctx.node.parameters.get("errorMessage"))
            .and_then(|v| v.as_str())
            .unwrap_or("stopped by stopAndError node");
        Err(NodeError::msg(msg))
    }
}

pub struct StickyNoteNode;
#[async_trait]
impl NodeExecutor for StickyNoteNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "stickyNote",
            "Sticky Note",
            "Add a note on the canvas (does not affect data)",
            vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        Ok(NodeResult::single(ctx.input_items))
    }
}

pub struct ExecuteCommandNode;
#[async_trait]
impl NodeExecutor for ExecuteCommandNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "executeCommand",
            "Execute Command",
            "Run a local shell command and capture output",
            vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let cmd = ctx
            .node
            .parameters
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("command is required".into()))?;
        if std::env::var("ALLOW_EXECUTE_COMMAND").ok().as_deref() != Some("1") {
            return Err(NodeError::msg(
                "executeCommand disabled (set ALLOW_EXECUTE_COMMAND=1)",
            ));
        }
        let mut command = tokio::process::Command::new("cmd");
        command.args(["/C", cmd]);
        // Avoid flashing a console window when spawning cmd on Windows.
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = command
            .output()
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        Ok(NodeResult::single(vec![json!({
            "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr),
            "code": output.status.code(),
        })]))
    }
}

pub struct ExecuteWorkflowNode;
#[async_trait]
impl NodeExecutor for ExecuteWorkflowNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "executeWorkflow",
            "Execute Sub-workflow",
            "Run another workflow and continue with its output",
            vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let id = ctx
            .node
            .parameters
            .get("workflowId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            return Err(NodeError::Config("workflowId is required".into()));
        }
        let wait = ctx
            .node
            .parameters
            .get("wait")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let services = ctx
            .services
            .as_ref()
            .ok_or_else(|| NodeError::msg("executeWorkflow requires host RuntimeServices"))?;
        let input = if ctx.input_items.len() == 1 {
            ctx.input_items[0].clone()
        } else {
            json!(ctx.input_items.clone())
        };
        let result = services
            .run_child_workflow(&id, input, wait, ctx.subworkflow_depth)
            .await?;
        Ok(NodeResult::single(vec![result]))
    }
}

pub struct McpCallNode;
#[async_trait]
impl NodeExecutor for McpCallNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "mcpCall",
            "MCP Call",
            "Invoke an MCP tool from a connected server",
            vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let tool = ctx
            .node
            .parameters
            .get("tool")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if tool.is_empty() {
            return Err(NodeError::Config("tool is required".into()));
        }
        let args = ctx
            .node
            .parameters
            .get("arguments")
            .cloned()
            .unwrap_or(json!({}));
        let mut url = ctx
            .node
            .parameters
            .get("serverUrl")
            .or_else(|| ctx.node.parameters.get("url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut headers = std::collections::HashMap::new();
        if let Some(cid) = ctx
            .node
            .parameters
            .get("credentialId")
            .and_then(|v| v.as_str())
        {
            if let Some(cred) = ctx.credentials.get(cid) {
                if url.is_empty() {
                    url = cred
                        .get("url")
                        .or_else(|| cred.get("serverUrl"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                }
                if let Some(token) = cred
                    .get("token")
                    .or_else(|| cred.get("apiKey"))
                    .or_else(|| cred.get("accessToken"))
                    .and_then(|v| v.as_str())
                {
                    headers.insert("Authorization".into(), format!("Bearer {token}"));
                }
            }
        }
        if url.is_empty() {
            url = std::env::var("BOTFLOW_MCP_SERVER_URL").unwrap_or_default();
        }
        if url.is_empty() {
            return Err(NodeError::Config(
                "serverUrl or credentialId with url required for mcpCall".into(),
            ));
        }
        let services = ctx
            .services
            .as_ref()
            .ok_or_else(|| NodeError::msg("mcpCall requires host RuntimeServices"))?;
        let result = services
            .call_mcp_tool(&url, &tool, args, headers)
            .await?;
        Ok(NodeResult::single(vec![json!({
            "tool": tool,
            "result": result,
        })]))
    }
}

pub fn register(registry: &mut NodeRegistry) {
    registry.register(Arc::new(SwitchNode));
    registry.register(Arc::new(NoOpNode));
    registry.register(Arc::new(StopAndErrorNode));
    registry.register(Arc::new(StickyNoteNode));
    registry.register(Arc::new(ExecuteCommandNode));
    registry.register(Arc::new(ExecuteWorkflowNode));
    registry.register(Arc::new(McpCallNode));
}
