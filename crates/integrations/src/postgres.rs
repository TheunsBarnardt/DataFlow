use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeResult, PortDef,
};
use serde_json::json;

pub struct PostgresNode;

fn enforce_mcp_sql_policy(ctx: &ExecutionContext, authored_query: &str) -> Result<(), NodeError> {
    if ctx.run_trigger != "mcp" && ctx.run_trigger != "api" {
        return Ok(());
    }
    for item in &ctx.input_items {
        if let Some(q) = item.get("query").and_then(|v| v.as_str()) {
            if q.trim() != authored_query.trim() {
                return Err(NodeError::msg(
                    "MCP/API runs cannot override pure SQL node query text; use stored-procedure nodes with typed parameters",
                ));
            }
        }
        if item.get("sql").is_some() || item.get("rawSql").is_some() {
            return Err(NodeError::msg(
                "MCP/API runs cannot supply raw SQL overrides on pure SQL nodes",
            ));
        }
    }
    Ok(())
}

fn validate_proc_name(name: &str) -> Result<String, NodeError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NodeError::Config("procedure is required".into()));
    }
    if name.contains(';') || name.contains("--") || name.contains("/*") || name.contains('\'') {
        return Err(NodeError::Config("invalid procedure name".into()));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    {
        return Err(NodeError::Config("invalid procedure name".into()));
    }
    Ok(name.to_string())
}

fn build_postgres_call_sql(
    procedure: &str,
    params: &serde_json::Value,
) -> Result<(String, Vec<String>), NodeError> {
    let procedure = validate_proc_name(procedure)?;
    let mut placeholders = Vec::new();
    let mut values = Vec::new();
    if let Some(obj) = params.as_object() {
        for (i, (_k, v)) in obj.iter().enumerate() {
            placeholders.push(format!("${}", i + 1));
            match v {
                serde_json::Value::Null => values.push(String::new()),
                serde_json::Value::Bool(b) => values.push(b.to_string()),
                serde_json::Value::Number(n) => values.push(n.to_string()),
                serde_json::Value::String(s) => values.push(s.clone()),
                other => values.push(other.to_string()),
            }
        }
    } else if !params.is_null() {
        return Err(NodeError::Config("parameters must be an object".into()));
    }
    let sql = if placeholders.is_empty() {
        format!("SELECT * FROM {procedure}()")
    } else {
        format!("SELECT * FROM {procedure}({})", placeholders.join(", "))
    };
    Ok((sql, values))
}

#[async_trait]
impl NodeExecutor for PostgresNode {
    fn metadata(&self) -> NodeMetadata {
        NodeMetadata {
            type_name: "postgres".into(),
            display_name: "PostgreSQL".into(),
            category: "database".into(),
            description: "Execute SQL against PostgreSQL".into(),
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
        let query = ctx
            .node
            .parameters
            .get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("query is required".into()))?;
        enforce_mcp_sql_policy(&ctx, query)?;
        let conn = ctx
            .node
            .parameters
            .get("connectionString")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| std::env::var("POSTGRES_URL").ok())
            .ok_or_else(|| NodeError::Config("connectionString or POSTGRES_URL required".into()))?;

        let (client, connection) = tokio_postgres::connect(&conn, tokio_postgres::NoTls)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let rows = client
            .query(query, &[])
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let mut obj = serde_json::Map::new();
            for (i, col) in row.columns().iter().enumerate() {
                let val: Option<String> = row.try_get(i).ok();
                obj.insert(
                    col.name().to_string(),
                    val.map(serde_json::Value::String)
                        .unwrap_or(serde_json::Value::Null),
                );
            }
            out.push(serde_json::Value::Object(obj));
        }
        if out.is_empty() {
            out.push(json!({ "rowCount": 0 }));
        }
        Ok(NodeResult::single(out))
    }
}

/// Call a PostgreSQL function/procedure with typed parameters (no freeform SQL).
pub struct PostgresStoredProcNode;

#[async_trait]
impl NodeExecutor for PostgresStoredProcNode {
    fn metadata(&self) -> NodeMetadata {
        NodeMetadata {
            type_name: "postgresStoredProc".into(),
            display_name: "PostgreSQL Stored Procedure".into(),
            category: "database".into(),
            description: "Execute an approved PostgreSQL function/procedure with typed parameters (preferred for MCP/AI)".into(),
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
        let procedure = ctx
            .node
            .parameters
            .get("procedure")
            .or_else(|| ctx.node.parameters.get("procedureName"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("procedure is required".into()))?;

        let mut params = ctx
            .node
            .parameters
            .get("parameters")
            .cloned()
            .unwrap_or(json!({}));
        if let Some(item) = ctx.input_items.first() {
            if let Some(obj) = item.get("parameters").and_then(|v| v.as_object()) {
                if let Some(base) = params.as_object_mut() {
                    for (k, v) in obj {
                        base.insert(k.clone(), v.clone());
                    }
                }
            }
            if (ctx.run_trigger == "mcp" || ctx.run_trigger == "api")
                && item.get("procedure").is_some()
            {
                let incoming = item.get("procedure").and_then(|v| v.as_str()).unwrap_or("");
                if incoming != procedure {
                    return Err(NodeError::msg(
                        "MCP/API runs cannot override stored procedure name",
                    ));
                }
            }
        }

        let (sql, values) = build_postgres_call_sql(procedure, &params)?;
        let conn = ctx
            .node
            .parameters
            .get("connectionString")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| std::env::var("POSTGRES_URL").ok())
            .ok_or_else(|| NodeError::Config("connectionString or POSTGRES_URL required".into()))?;

        let (client, connection) = tokio_postgres::connect(&conn, tokio_postgres::NoTls)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });

        // Bind as text params for simplicity.
        let param_refs: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = values
            .iter()
            .map(|s| s as &(dyn tokio_postgres::types::ToSql + Sync))
            .collect();
        let rows = client
            .query(&sql, &param_refs[..])
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let mut obj = serde_json::Map::new();
            for (i, col) in row.columns().iter().enumerate() {
                let val: Option<String> = row.try_get(i).ok();
                obj.insert(
                    col.name().to_string(),
                    val.map(serde_json::Value::String)
                        .unwrap_or(serde_json::Value::Null),
                );
            }
            out.push(serde_json::Value::Object(obj));
        }
        if out.is_empty() {
            out.push(json!({ "ok": true, "procedure": procedure, "rowCount": 0 }));
        }
        Ok(NodeResult::single(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_call_sql() {
        let (sql, vals) =
            build_postgres_call_sql("ai_search_clients", &json!({ "q": "x", "n": 1 })).unwrap();
        assert!(sql.contains("ai_search_clients"));
        assert_eq!(vals.len(), 2);
    }
}
