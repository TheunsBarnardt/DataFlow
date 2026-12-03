use botflow_application_services::{JobMessage, RuntimeCache};
use botflow_workflow_model::{Position, WorkflowDoc, WorkflowNode};
use serde_json::json;

#[tokio::test]
async fn credential_cache_hit_and_invalidate() {
    let cache = RuntimeCache::new();
    cache
        .put_credential("c1", json!({ "token": "abc" }))
        .await;
    let hit = cache.get_credential("c1").await.expect("hit");
    assert_eq!(hit.get("token").and_then(|v| v.as_str()), Some("abc"));
    cache.invalidate_credential("c1").await;
    assert!(cache.get_credential("c1").await.is_none());
}

#[tokio::test]
async fn workflow_cache_hit_and_invalidate() {
    let cache = RuntimeCache::new();
    let wf = WorkflowDoc {
        id: Some("w1".into()),
        name: "demo".into(),
        description: None,
        enabled: true,
        version: 2,
        schema_version: 1,
        nodes: vec![WorkflowNode {
            id: "n1".into(),
            name: "Manual".into(),
            node_type: "manual".into(),
            position: Position { x: 0.0, y: 0.0 },
            parameters: json!({}),
            settings: None,
        }],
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
    };
    cache.put_workflow(wf).await;
    let hit = cache.get_workflow("w1").await.expect("hit");
    assert_eq!(hit.version, 2);
    cache.invalidate_workflow("w1").await;
    assert!(cache.get_workflow("w1").await.is_none());
}

#[test]
fn job_message_roundtrip() {
    let job = JobMessage {
        workflow_id: "wf".into(),
        run_id: Some("r1".into()),
        input: json!({ "from": "test" }),
        attempts: 1,
    };
    let bytes = serde_json::to_vec(&job).unwrap();
    let back: JobMessage = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back.workflow_id, "wf");
    assert_eq!(back.attempts, 1);
}
