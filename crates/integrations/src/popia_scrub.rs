//! POPIA scrub node — drop denied (and optionally non-allowlisted) keys before respond.

use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeResult, PortDef,
};
use botflow_security::{scrub_value, string_list_param};
use serde_json::Value;

pub struct PopiaScrubNode;

#[async_trait]
impl NodeExecutor for PopiaScrubNode {
    fn metadata(&self) -> NodeMetadata {
        NodeMetadata {
            type_name: "popiaScrub".into(),
            display_name: "POPIA Scrub".into(),
            category: "transform".into(),
            description: "Strip denied / non-allowlisted keys from JSON items (POPIA / FAIS defense-in-depth)".into(),
            version: 1,
            is_trigger: false,
            runtime_ready: true,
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

    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let denied = string_list_param(ctx.node.parameters.get("deniedSubstrings"));
        let allowed = string_list_param(ctx.node.parameters.get("allowedKeys"));

        let items: Vec<Value> = if ctx.input_items.is_empty() {
            vec![Value::Object(Default::default())]
        } else {
            ctx.input_items
                .into_iter()
                .map(|item| scrub_value(item, &allowed, &denied))
                .collect()
        };

        Ok(NodeResult::single(items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use botflow_workflow_model::WorkflowNode;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn scrubs_denied_keys() {
        let node = PopiaScrubNode;
        let ctx = ExecutionContext {
            run_id: "r".into(),
            workflow_id: "w".into(),
            trace_id: "t".into(),
            node: WorkflowNode {
                id: "n1".into(),
                name: "popia".into(),
                node_type: "popiaScrub".into(),
                parameters: json!({
                    "deniedSubstrings": ["email", "mobile"],
                    "allowedKeys": []
                }),
                position: botflow_workflow_model::Position { x: 0.0, y: 0.0 },
                settings: None,
            },
            input_items: vec![json!({
                "clientRef": "x",
                "emailAddress": "a@b.com",
                "branchCode": "JHB"
            })],
            cancel: CancellationToken::new(),
            timeout: Duration::from_secs(5),
            credentials: Arc::new(HashMap::new()),
            variables: HashMap::new(),
            services: None,
            subworkflow_depth: 0,
            run_trigger: "studio".into(),
        };
        let out = node.execute(ctx).await.unwrap();
        let item = &out.outputs[0].items[0];
        assert_eq!(item["clientRef"], "x");
        assert_eq!(item["branchCode"], "JHB");
        assert!(item.get("emailAddress").is_none());
    }
}
