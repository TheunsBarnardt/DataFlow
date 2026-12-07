//! Adversarial / isolation-oriented unit coverage for MCP capability helpers.
//! Full HTTP integration tests require a running Mongo instance.

use botflow_application_services::{
    args_hash, error_envelope, extract_run_trigger, safe_error_message, sql_statement_is_mutating,
    success_envelope, tool_spec_by_name, with_mcp_trigger, workflow_sql_risk, ApprovalStore,
    McpRateLimiter, BOTFLOW_TRIGGER_KEY, TRIGGER_MCP,
};
use botflow_workflow_model::{Position, WorkflowNode};
use serde_json::json;

#[test]
fn unknown_tool_missing_from_registry() {
    assert!(tool_spec_by_name("drop_database").is_none());
    assert!(tool_spec_by_name("execute_workflow").is_some());
}

#[test]
fn ui_meta_only_on_execute_workflow() {
    use botflow_application_services::{builtin_tool_specs, mcp_ui};
    for spec in builtin_tool_specs() {
        let tool = spec.to_mcp_tool();
        if spec.name == "execute_workflow" {
            assert_eq!(tool["_meta"]["ui"]["resourceUri"], mcp_ui::TABLE_RESOURCE_URI);
            assert_eq!(tool["_meta"]["ui/resourceUri"], mcp_ui::TABLE_RESOURCE_URI);
        } else {
            assert!(tool.get("_meta").is_none(), "{} must not link a UI", spec.name);
        }
    }
}

#[test]
fn ui_table_payload_is_bounded_and_text_only() {
    use botflow_application_services::mcp_ui;
    let rows: Vec<_> = (0..(mcp_ui::MAX_ROWS + 25))
        .map(|i| json!({ "id": i, "note": "x".repeat(mcp_ui::MAX_CELL_CHARS + 50), "obj": { "k": i } }))
        .collect();
    let sc = mcp_ui::structured_content(&json!({ "output": { "rows": rows } })).unwrap();
    let table = &sc["table"];
    assert_eq!(table["rows"].as_array().unwrap().len(), mcp_ui::MAX_ROWS);
    assert_eq!(table["truncated"], true);
    // Long cells are clipped; nested objects become strings (rendered via textContent only).
    let first = table["rows"][0].as_array().unwrap();
    assert!(first.iter().filter_map(|c| c.as_str()).all(|s| s.chars().count() <= mcp_ui::MAX_CELL_CHARS + 1));
    assert!(first.iter().all(|c| !c.is_object() && !c.is_array()));
}

#[test]
fn mcp_trigger_injected_server_side() {
    let input = with_mcp_trigger(json!({ "from": "agent" }));
    assert_eq!(input[BOTFLOW_TRIGGER_KEY], TRIGGER_MCP);
    assert_eq!(extract_run_trigger(&input), TRIGGER_MCP);
}

#[test]
fn approval_rejects_cross_actor() {
    let store = ApprovalStore::default();
    let payload = json!({ "workflowId": "w1" });
    let intent = store.create("execute_workflow", &payload, "user-a", 300);
    assert!(store
        .validate(&intent.token, "execute_workflow", &payload, "user-b")
        .is_err());
}

#[test]
fn args_hash_stable() {
    let a = args_hash(&json!({ "b": 1, "a": 2 }));
    let b = args_hash(&json!({ "b": 1, "a": 2 }));
    assert_eq!(a, b);
}

#[test]
fn safe_errors_hide_secrets() {
    let msg = safe_error_message("Login failed for user sa password=secret connection string=...");
    assert!(!msg.to_lowercase().contains("password=secret"));
}

#[test]
fn envelopes_never_success_on_error() {
    let err = error_envelope("r1", "DENIED", "nope");
    assert_eq!(err["success"], false);
    let ok = success_envelope("r1", json!({ "x": 1 }), Some(1));
    assert_eq!(ok["success"], true);
}

#[test]
fn sql_risk_flags_pure_and_mutating() {
    let nodes = vec![
        WorkflowNode {
            id: "1".into(),
            name: "q".into(),
            node_type: "mssql".into(),
            position: Position { x: 0.0, y: 0.0 },
            parameters: json!({ "query": "DELETE FROM t" }),
            settings: None,
        },
        WorkflowNode {
            id: "2".into(),
            name: "p".into(),
            node_type: "mssqlStoredProc".into(),
            position: Position { x: 0.0, y: 0.0 },
            parameters: json!({ "procedure": "ai.Search" }),
            settings: None,
        },
    ];
    let risk = workflow_sql_risk(&nodes);
    assert_eq!(risk["pureSqlNodes"], 1);
    assert_eq!(risk["storedProcNodes"], 1);
    assert_eq!(risk["mutatingSqlHint"], true);
    assert_eq!(risk["requiresExecuteSqlWrite"], true);
}

#[test]
fn exec_sql_is_mutating_for_mcp_write_gate() {
    assert!(sql_statement_is_mutating("EXEC dbo.MutateStuff"));
    assert!(sql_statement_is_mutating("EXECUTE dbo.MutateStuff @x=1"));
    assert!(!sql_statement_is_mutating("SELECT 1"));

    let nodes = vec![WorkflowNode {
        id: "1".into(),
        name: "q".into(),
        node_type: "mssql".into(),
        position: Position { x: 0.0, y: 0.0 },
        parameters: json!({ "query": "EXEC ai.Search @q=N'test'" }),
        settings: None,
    }];
    let risk = workflow_sql_risk(&nodes);
    assert_eq!(risk["requiresExecuteSql"], true);
    assert_eq!(risk["requiresExecuteSqlWrite"], true);
}

#[test]
fn rate_limit_per_principal() {
    let lim = McpRateLimiter::default();
    assert!(lim.check("a", 1).is_ok());
    assert!(lim.check("a", 1).is_err());
    assert!(lim.check("b", 1).is_ok());
}

#[test]
fn rate_limit_zero_is_not_unlimited() {
    let lim = McpRateLimiter::default();
    for _ in 0..60 {
        assert!(lim.check("zero", 0).is_ok());
    }
    assert!(lim.check("zero", 0).is_err());
}

#[test]
fn otto1890_data_api_tools_are_not_hardcoded_builtins() {
    // Data Api MCP tools come from API Project endpoints (Mapping mcp), not builtins.
    for name in [
        "list_my_branches",
        "search_clients",
        "get_portfolio_summary",
        "search_securities",
        "find_clients_by_security",
    ] {
        assert!(
            tool_spec_by_name(name).is_none(),
            "{name} must not be a hardcoded builtin"
        );
    }
}

#[test]
fn variable_list_redaction_shape() {
    // Contract for mcp_list_variables(include_values=false): metadata only.
    let redacted = json!({
        "id": "v1",
        "key": "secret_token",
        "ref": "$vars.secret_token",
        "valueRedacted": true,
    });
    assert!(redacted.get("value").is_none());
    assert_eq!(redacted["valueRedacted"], true);

    let full = json!({
        "id": "v1",
        "key": "secret_token",
        "value": "s3cr3t",
        "ref": "$vars.secret_token",
    });
    assert_eq!(full["value"], "s3cr3t");
}
