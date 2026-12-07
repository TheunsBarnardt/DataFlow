mod binary_viewer;
mod execute_workflow_dialog;
mod webhook_listen_panel;
mod condition_builder;
mod credentials_picker;
mod conversations;
mod expression_field;
mod ndv_data_pane;
mod field_control;
mod fixed_width_fields_editor;
mod form_fields_editor;
mod json_schema_properties_editor;
mod json_schema_sample;
mod key_value_editor;
mod mssql_proc_params_editor;
mod node_details;
mod switch_rules_editor;
mod trigger_times_editor;
mod variable_aware_field;
mod workflow_list;
mod api_projects;
mod variables;
mod credentials;
mod nodes;
mod runs;
mod insights;
mod workflow_insights;
mod audit;
mod login;
mod chat;
mod mcp_app_frame;

pub use binary_viewer::{has_binary_data, BinaryViewer};
pub use ndv_data_pane::{normalize_drag_expr, DF_DRAG_MIME};
pub use api_projects::ApiProjectsPanel;
pub use audit::{AuditEventCard, AuditPanel};
pub use chat::ChatPanel;
pub use conversations::ConversationsPanel;
pub use credentials::CredentialsPanel;
pub use execute_workflow_dialog::{
    api_endpoint_form_fields, build_run_input, needs_execute_dialog, ExecuteWorkflowDialog,
    FormField,
};
pub use insights::InsightsPanel;
pub use workflow_insights::WorkflowApiInsights;
pub use login::LoginPage;
pub use node_details::{NodeDetailsPanel, NodeUpdate};
pub(crate) use node_details::input_for_node;
pub use nodes::{NodeCatalogItem, NodesPanel, NodesPanelVariant};
pub use runs::RunsPanel;
pub use variables::VariablesPanel;
pub use workflow_list::WorkflowList;

pub(crate) fn json_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Keep previously hydrated step I/O when a lean run summary omits payloads.
pub(crate) fn merge_log_io_from_prev(
    mut log: serde_json::Value,
    prev: &[serde_json::Value],
) -> serde_json::Value {
    let nid = log
        .get("nodeId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let Some(old) = prev.iter().rev().find(|p| {
        p.get("nodeId").and_then(|v| v.as_str()) == Some(nid)
    }) else {
        return log;
    };
    let Some(obj) = log.as_object_mut() else {
        return log;
    };
    for key in ["input", "output"] {
        let missing = obj.get(key).map(|v| v.is_null()).unwrap_or(true);
        if missing {
            if let Some(v) = old.get(key).cloned() {
                if !v.is_null() {
                    obj.insert(key.into(), v);
                }
            }
        }
    }
    log
}

pub(crate) fn json_id(v: &serde_json::Value) -> String {
    v.get("_id")
        .or_else(|| v.get("id"))
        .map(json_string)
        .unwrap_or_default()
}

pub(crate) fn json_bool(v: &serde_json::Value, key: &str, default: bool) -> bool {
    v.get(key)
        .and_then(|x| x.as_bool())
        .unwrap_or(default)
}

/// Parse an API ISO timestamp (UTC) into the system local timezone.
pub(crate) fn parse_local_datetime(raw: &str) -> Option<chrono::DateTime<chrono::Local>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&chrono::Local));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.fZ",
        "%Y-%m-%dT%H:%M:%SZ",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
    ] {
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(raw, fmt) {
            return Some(ndt.and_utc().with_timezone(&chrono::Local));
        }
    }
    None
}

/// Human-readable local datetime, e.g. `2026-11-26 12:28:04`.
pub(crate) fn format_local_datetime(raw: &str) -> String {
    match parse_local_datetime(raw) {
        Some(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
        None if raw.is_empty() => String::new(),
        None => raw.replace('T', " ").trim_end_matches('Z').to_string(),
    }
}

/// Short local datetime, e.g. `Nov 26, 2026 12:28`.
pub(crate) fn format_local_datetime_short(raw: &str) -> String {
    match parse_local_datetime(raw) {
        Some(dt) => dt.format("%b %d, %Y %H:%M").to_string(),
        None if raw.is_empty() => String::new(),
        None => raw.to_string(),
    }
}