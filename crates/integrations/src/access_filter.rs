//! Generic access filter node — mode-based (v1: principalBranches).
//! Type name is `accessFilter` (catalog `filter` is already the item keep/discard node).

use crate::mssql::{resolve_config, run_query};
use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeResult, PortDef,
};
use botflow_security::{resolve_principal, string_list_param};
use serde_json::{json, Value};

pub struct AccessFilterNode;

fn param_str(ctx: &ExecutionContext, key: &str) -> Option<String> {
    ctx.node
        .parameters
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn requested_branches(item: &Value) -> Option<Vec<String>> {
    let raw = item
        .pointer("/body/branches")
        .or_else(|| item.pointer("/query/branches"))
        .or_else(|| item.get("branches"))
        .or_else(|| item.pointer("/args/branches"));
    match raw {
        Some(Value::Array(a)) => {
            let v: Vec<String> = a
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect();
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        }
        Some(Value::String(s)) => {
            let v: Vec<String> = s
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        }
        _ => None,
    }
}

fn narrow_branches(allowed: &[String], requested: Option<Vec<String>>) -> Result<Vec<String>, NodeError> {
    match requested {
        None => Ok(allowed.to_vec()),
        Some(req) if req.is_empty() => Ok(allowed.to_vec()),
        Some(req) => {
            let narrowed: Vec<String> = req
                .iter()
                .filter(|r| allowed.iter().any(|a| a.eq_ignore_ascii_case(r)))
                .cloned()
                .collect();
            if narrowed.is_empty() || narrowed.len() != req.len() {
                return Err(NodeError::msg(
                    "forbidden: requested branches outside allow-list",
                ));
            }
            Ok(narrowed)
        }
    }
}

fn branch_codes_from_rows(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .filter_map(|r| {
            r.get("BranchCode")
                .or_else(|| r.get("branchCode"))
                .and_then(|v| match v {
                    Value::String(s) => Some(s.trim().to_string()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => v.as_str().map(|s| s.trim().to_string()),
                })
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn branches_select_sql(principal: &str) -> String {
    let safe = principal.replace('\'', "''");
    format!(
        "SELECT DISTINCT BranchCode\n\
         FROM security.vw_PrincipalBranches\n\
         WHERE Email = N'{safe}'\n\
            OR Partner = N'{safe}'\n\
            OR Email LIKE N'%' + N'{safe}' + N'%'\n\
            OR Partner LIKE N'%' + N'{safe}' + N'%'\n\
         ORDER BY BranchCode"
    )
}

fn branches_exec_sql(principal: &str) -> String {
    let safe = principal.replace('\'', "''");
    format!("EXEC ai.ListBranchesForEmail @Email=N'{safe}'")
}

async fn load_branches_for_principal(
    ctx: &ExecutionContext,
    principal: &str,
) -> Result<Vec<String>, NodeError> {
    let cfg = resolve_config(ctx)?;

    // Prefer direct view SELECT: Windows callers with DM_Wealth access succeed even when
    // Otto1890_DataApi TRUSTWORTHY is OFF (EXECUTE AS OWNER cross-db then fails with 916).
    // Fall back to EXEC for EXECUTE-only logins (ai_executor) that DENY SELECT on views.
    let select_err = match run_query(&cfg, &branches_select_sql(principal)).await {
        Ok(rows) => {
            let branches = branch_codes_from_rows(&rows);
            if !branches.is_empty() {
                return Ok(branches);
            }
            None
        }
        Err(e) => Some(e),
    };

    match run_query(&cfg, &branches_exec_sql(principal)).await {
        Ok(rows) => {
            let branches = branch_codes_from_rows(&rows);
            if !branches.is_empty() {
                return Ok(branches);
            }
            if let Some(e) = select_err {
                return Err(NodeError::msg(format!(
                    "branch lookup empty for '{principal}' (view select failed: {e}; proc returned no rows)"
                )));
            }
            Ok(branches)
        }
        Err(exec_err) => {
            if let Some(sel_err) = select_err {
                Err(NodeError::msg(format!(
                    "branch lookup failed for '{principal}': view select: {sel_err}; proc: {exec_err}"
                )))
            } else {
                // SELECT returned empty (no error) and EXEC failed — surface proc error.
                Err(NodeError::msg(format!(
                    "branch lookup failed for '{principal}': {exec_err}"
                )))
            }
        }
    }
}

async fn run_principal_branches(ctx: &ExecutionContext) -> Result<NodeResult, NodeError> {
    let item = ctx
        .input_items
        .first()
        .cloned()
        .unwrap_or(Value::Object(Default::default()));

    let principal_paths = string_list_param(ctx.node.parameters.get("principalPaths"));
    let principal_paths = if principal_paths.is_empty() {
        // Prefer email/UPN: EmployeeLookup is keyed by emailer address, not display name.
        // Studio injects upn; public/Swagger studio JWTs expose email on botflow.
        vec![
            "/jwt/upn".into(),
            "/jwt/botflow/email".into(),
            "/jwt/botflow/username".into(),
            "/jwt/botflow/displayUsername".into(),
            "/jwt/preferred_username".into(),
            "/jwt/unique_name".into(),
            "/jwt/nameid".into(),
            "/jwt/sub".into(),
            "/jwt/botflow/sub".into(),
            "/principal".into(),
            "/username".into(),
        ]
    } else {
        principal_paths
    };

    let principal = resolve_principal(&item, &principal_paths);
    if principal.is_empty() {
        return Err(NodeError::msg(
            "accessFilter: could not resolve principal from identity / principalPaths",
        ));
    }

    // Pilot / who-may-call is Flow user access (roles + project mapping) and optional
    // API project `dataApi.pilotPrincipals` — never a canvas-editable node allow-list.
    // This node only resolves the caller and loads branches from EmployeeLookup.

    let allowed = load_branches_for_principal(ctx, &principal).await?;
    if allowed.is_empty() {
        return Err(NodeError::msg(format!(
            "forbidden: no branches allowed for principal '{principal}'"
        )));
    }

    let branches = narrow_branches(&allowed, requested_branches(&item))?;

    let mut out = match item {
        Value::Object(map) => map,
        other => {
            let mut m = serde_json::Map::new();
            m.insert("input".into(), other);
            m
        }
    };
    out.insert("principal".into(), json!(principal));
    out.insert("principalId".into(), json!(principal));
    out.insert("email".into(), json!(principal));
    out.insert(
        "branches".into(),
        Value::Array(branches.iter().cloned().map(Value::String).collect()),
    );
    out.insert(
        "allowedBranches".into(),
        Value::Array(allowed.into_iter().map(Value::String).collect()),
    );

    Ok(NodeResult::single(vec![Value::Object(out)]))
}

#[async_trait]
impl NodeExecutor for AccessFilterNode {
    fn metadata(&self) -> NodeMetadata {
        NodeMetadata {
            type_name: "accessFilter".into(),
            display_name: "Access Filter".into(),
            category: "control".into(),
            description: "Resolve caller from identity, load allowed branches from user access (EmployeeLookup), fail closed, attach principal/branches for downstream TVPs. Who may call is Flow roles/mapping (not a node allow-list).".into(),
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
        let mode = param_str(&ctx, "mode").unwrap_or_else(|| "principalBranches".into());
        match mode.as_str() {
            "principalBranches" => run_principal_branches(&ctx).await,
            other => Err(NodeError::Config(format!(
                "accessFilter: unsupported mode '{other}' (supported: principalBranches)"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_rejects_widen() {
        let allowed = vec!["JHB".into(), "CPT".into()];
        assert!(narrow_branches(&allowed, Some(vec!["JHB".into(), "DBN".into()])).is_err());
        assert_eq!(
            narrow_branches(&allowed, Some(vec!["jhb".to_string()])).unwrap(),
            vec!["jhb".to_string()]
        );
    }
}
