use botflow_nodes_core::{is_ai_node, is_runtime_ready};
use botflow_workflow_model::WorkflowDoc;
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct WorkflowReadiness {
    pub ok: bool,
    pub uses_runtime_ai: bool,
    pub ai_nodes: Vec<String>,
    pub not_ready_types: Vec<String>,
    pub warnings: Vec<String>,
    pub trigger_types: Vec<String>,
}

impl WorkflowReadiness {
    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.ok,
            "usesRuntimeAi": self.uses_runtime_ai,
            "aiNodes": self.ai_nodes,
            "notReadyTypes": self.not_ready_types,
            "warnings": self.warnings,
            "triggerTypes": self.trigger_types,
            "runtimeAiLabel": if self.uses_runtime_ai {
                "Uses AI at runtime"
            } else {
                "No AI at runtime"
            },
        })
    }
}

/// Assess whether a workflow is safe to activate (enable) as a durable flow.
pub fn assess_workflow_readiness(wf: &WorkflowDoc) -> WorkflowReadiness {
    let mut not_ready = Vec::new();
    let mut ai_nodes = Vec::new();
    let mut warnings = Vec::new();
    let mut triggers = Vec::new();

    for node in &wf.nodes {
        let ty = node.node_type.as_str();
        if node
            .settings
            .as_ref()
            .and_then(|s| s.disabled)
            .unwrap_or(false)
        {
            continue;
        }
        if !is_runtime_ready(ty) {
            not_ready.push(format!("{} ({})", node.name, ty));
        }
        if is_ai_node(ty) {
            ai_nodes.push(format!("{} ({})", node.name, ty));
            if ty == "aiTransform" {
                warnings.push(format!(
                    "Node '{}' uses aiTransform — prefer llm when a simple generative call is enough",
                    node.name
                ));
            }
        }
        // Detect trigger-ish types
        if matches!(
            ty,
            "manual"
                | "webhook"
                | "schedule"
                | "apiEndpoint"
                | "interval"
        ) || ty.ends_with("Trigger")
        {
            triggers.push(ty.to_string());
        }
    }

    if triggers.is_empty() {
        warnings.push("No trigger node found — add schedule, webhook, or manual".into());
    } else if triggers.len() > 1 {
        warnings.push(format!(
            "Multiple triggers ({}) — prefer a single trigger for activated flows",
            triggers.join(", ")
        ));
    }

    if ai_nodes.iter().any(|n| n.contains("(llm)")) {
        warnings.push(
            "Flow includes llm — keep it only if the task needs generative AI (e.g. summarize mail)"
                .into(),
        );
    }

    // Missing credential hints for hero nodes
    for node in &wf.nodes {
        if node.node_type == "outlook" {
            let has = node
                .parameters
                .get("credentialId")
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !has && std::env::var("MS_GRAPH_TOKEN").is_err() {
                warnings.push(format!(
                    "Outlook node '{}' has no credentialId (and MS_GRAPH_TOKEN unset)",
                    node.name
                ));
            }
        }
        if node.node_type == "sendEmail" {
            let has = node
                .parameters
                .get("credentialId")
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !has && std::env::var("SMTP_HOST").is_err() {
                warnings.push(format!(
                    "Send Email node '{}' has no credentialId (and SMTP_HOST unset)",
                    node.name
                ));
            }
        }
    }

    not_ready.sort();
    not_ready.dedup();

    WorkflowReadiness {
        ok: not_ready.is_empty() && !triggers.is_empty(),
        uses_runtime_ai: !ai_nodes.is_empty(),
        ai_nodes,
        not_ready_types: not_ready,
        warnings,
        trigger_types: triggers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use botflow_workflow_model::{Position, WorkflowNode};

    fn node(id: &str, ty: &str) -> WorkflowNode {
        WorkflowNode {
            id: id.into(),
            name: id.into(),
            node_type: ty.into(),
            position: Position { x: 0.0, y: 0.0 },
            parameters: json!({}),
            settings: None,
        }
    }

    fn bare_wf(nodes: Vec<WorkflowNode>) -> WorkflowDoc {
        WorkflowDoc {
            id: Some("w1".into()),
            name: "test".into(),
            description: None,
            enabled: true,
            version: 1,
            schema_version: 1,
            nodes,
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
        }
    }

    #[test]
    fn hero_summarize_ready() {
        let wf = bare_wf(vec![
            node("t", "schedule"),
            node("o", "outlook"),
            node("l", "llm"),
            node("e", "sendEmail"),
        ]);
        let r = assess_workflow_readiness(&wf);
        assert!(r.ok, "{:?}", r.not_ready_types);
        assert!(r.uses_runtime_ai);
    }

    #[test]
    fn stub_trigger_blocks_activate() {
        let wf = bare_wf(vec![node("t", "outlookTrigger"), node("s", "set")]);
        let r = assess_workflow_readiness(&wf);
        assert!(!r.ok);
        assert!(!r.uses_runtime_ai);
    }

    #[test]
    fn filter_forward_no_ai() {
        let wf = bare_wf(vec![
            node("t", "schedule"),
            node("o", "outlook"),
            node("i", "if"),
            node("h", "httpRequest"),
        ]);
        let r = assess_workflow_readiness(&wf);
        assert!(r.ok);
        assert!(!r.uses_runtime_ai);
    }
}
