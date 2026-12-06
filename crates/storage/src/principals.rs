//! MSSQL-style principals: shared access model for users and API clients.
//! Three-level project mapping: project → access types → endpoint/flow allows.

use anyhow::Result;
use chrono::Utc;
use futures::TryStreamExt;
use mongodb::bson::{doc, Document};
use serde_json::{json, Value};

use crate::{
    botflow_db, document_to_json, find_user_by_id, find_user_by_identity, get_role,
    list_api_projects, list_roles, permissions_for_role, update_user_by_id, users_coll, Db,
};

const MIGRATION_FLAG: &str = "principals_v1";

fn now() -> String {
    Utc::now().to_rfc3339()
}

fn str_vec(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| i.as_str().map(str::trim).filter(|s| !s.is_empty()))
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Project access types (Level 2), analogous to SQL database roles.
pub fn project_access_types() -> Value {
    json!([
        { "id": "public", "label": "public", "description": "Project membership only — no API invoke by itself" },
        { "id": "reader", "label": "reader", "description": "Read-only calls: GET, HEAD, OPTIONS" },
        { "id": "writer", "label": "writer", "description": "Invoke any HTTP method on allowed APIs" },
        { "id": "owner", "label": "owner", "description": "Full invoke plus manage project settings" },
        { "id": "mcp", "label": "mcp", "description": "Reuse Allow API calls / Allow flows via MCP (execute / api.invoke clients)" },
    ])
}

pub fn permissions_include(permissions: &[String], permission: &str) -> bool {
    permissions
        .iter()
        .any(|p| p == permission || p == "*")
}

pub fn permissions_include_studio_access(permissions: &[String]) -> bool {
    permissions_include(permissions, "studio.access")
}

pub fn permissions_include_audit_view_all(permissions: &[String]) -> bool {
    permissions_include(permissions, "audit.view_all")
}

/// Convert legacy flat `apiAccess` / key metadata into Level 1–3 projectMappings.
pub fn api_access_to_project_mappings(access: &Value, all_project_ids: &[String]) -> Vec<Value> {
    let project_ids = {
        let mut ids = str_vec(access, "projectIds");
        if let Some(s) = access
            .get("projectId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !ids.iter().any(|id| id == s) {
                ids.push(s.to_string());
            }
        }
        if ids.is_empty() {
            all_project_ids.to_vec()
        } else {
            ids
        }
    };
    let readonly = access
        .get("readonly")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut access_types = vec!["public".to_string()];
    if readonly {
        access_types.push("reader".to_string());
    } else {
        access_types.push("writer".to_string());
    }
    let endpoint_ids = str_vec(access, "endpointIds");
    project_ids
        .into_iter()
        .map(|project_id| {
            json!({
                "projectId": project_id,
                "mapped": true,
                "accessTypes": access_types.clone(),
                "allowedEndpointIds": endpoint_ids.clone(),
                "allowedFlowIds": [],
            })
        })
        .collect()
}

/// Derive a legacy-compatible `apiAccess` snapshot from projectMappings (for older callers).
pub fn project_mappings_to_api_access(mappings: &[Value]) -> Value {
    let mut project_ids = Vec::new();
    let mut endpoint_ids = Vec::new();
    let mut readonly = true;
    let mut any_mapped = false;
    for m in mappings {
        if !m.get("mapped").and_then(|v| v.as_bool()).unwrap_or(true) {
            continue;
        }
        any_mapped = true;
        if let Some(pid) = m.get("projectId").and_then(|v| v.as_str()) {
            project_ids.push(json!(pid));
        }
        let types = str_vec(m, "accessTypes");
        if types.iter().any(|t| t == "writer" || t == "owner") {
            readonly = false;
        }
        for eid in str_vec(m, "allowedEndpointIds") {
            endpoint_ids.push(json!(eid));
        }
    }
    if !any_mapped {
        // Explicit empty mapping = no projects (deny-by-default for new principals).
        return json!({ "projectIds": [] });
    }
    let mut out = serde_json::Map::new();
    out.insert("projectIds".into(), Value::Array(project_ids));
    if !endpoint_ids.is_empty() {
        out.insert("endpointIds".into(), Value::Array(endpoint_ids));
    }
    if readonly {
        out.insert("readonly".into(), Value::Bool(true));
    }
    Value::Object(out)
}

fn method_allowed_by_access_types(access_types: &[String], method: &str) -> bool {
    let m = method.to_uppercase();
    let read_ok = m == "GET" || m == "HEAD" || m == "OPTIONS";
    if access_types.iter().any(|t| t == "writer" || t == "owner") {
        return true;
    }
    if access_types.iter().any(|t| t == "reader") {
        return read_ok;
    }
    false
}

fn find_mapped_project<'a>(
    mappings: &'a [Value],
    project_id: &str,
    project_slug: &str,
) -> Option<&'a Value> {
    mappings.iter().find(|m| {
        let pid = m.get("projectId").and_then(|v| v.as_str()).unwrap_or("");
        m.get("mapped").and_then(|v| v.as_bool()).unwrap_or(true)
            && (pid == project_id || pid == project_slug || pid == "*")
    })
}

fn level3_allows(m: &Value, endpoint_id: Option<&str>, flow_id: Option<&str>) -> bool {
    let endpoints = str_vec(m, "allowedEndpointIds");
    let flows = str_vec(m, "allowedFlowIds");
    // Empty both lists = all in project (within access types / mcp).
    if endpoints.is_empty() && flows.is_empty() {
        return true;
    }
    // HTTP and MCP share the same checked Allow API calls + Allow flows lists.
    // Match either resource id against the union (registry endpoint id and/or workflow id).
    let mut allowed = endpoints;
    allowed.extend(flows);
    if allowed.iter().any(|id| id == "*") {
        return true;
    }
    for id in [endpoint_id, flow_id]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if allowed.iter().any(|a| a == id) {
            return true;
        }
    }
    false
}

/// Level 1–3 mapping check for an API call.
pub fn project_mapping_allows(
    mappings: &[Value],
    project_id: &str,
    project_slug: &str,
    method: &str,
    endpoint_id: Option<&str>,
    flow_id: Option<&str>,
) -> bool {
    let Some(m) = find_mapped_project(mappings, project_id, project_slug) else {
        return false;
    };
    let types = str_vec(m, "accessTypes");
    if !method_allowed_by_access_types(&types, method) {
        return false;
    }
    level3_allows(m, endpoint_id, flow_id)
}

/// MCP channel check: requires `mcp` access type + same endpoint/flow allowlist as HTTP.
/// `mcp` is orthogonal to reader/writer/owner (does not grant HTTP by itself).
pub fn project_mapping_allows_mcp(
    mappings: &[Value],
    project_id: &str,
    project_slug: &str,
    endpoint_id: Option<&str>,
    flow_id: Option<&str>,
) -> bool {
    let Some(m) = find_mapped_project(mappings, project_id, project_slug) else {
        return false;
    };
    let types = str_vec(m, "accessTypes");
    if !types.iter().any(|t| t == "mcp") {
        return false;
    }
    level3_allows(m, endpoint_id, flow_id)
}

/// Whether a non-admin principal auth context may see an API project in Studio
/// (mapped in `projectMappings`, or legacy `apiAccess.projectIds`). Deny-by-default.
pub fn principal_can_see_project(ctx: &Value, project_id: &str, project_slug: &str) -> bool {
    let mappings = principal_project_mappings(ctx);
    if !mappings.is_empty() {
        return find_mapped_project(&mappings, project_id, project_slug).is_some();
    }
    let ids = ctx
        .get("apiAccess")
        .map(|a| str_vec(a, "projectIds"))
        .unwrap_or_default();
    ids.iter()
        .any(|id| id == project_id || id == project_slug || id == "*")
}

/// Map a project onto a user principal as `owner` so creators keep seeing what they create.
pub async fn grant_principal_project_owner(
    db: &Db,
    principal_id: &str,
    project_id: &str,
) -> Result<()> {
    let user = match find_user_by_id(db, principal_id).await? {
        Some(u) => Some(u),
        None => find_user_by_identity(db, principal_id).await?,
    };
    let Some(user) = user else {
        return Ok(());
    };
    let Some(uid) = user.get("id").and_then(|v| v.as_str()) else {
        return Ok(());
    };
    let mut mappings = principal_project_mappings(&user);
    if mappings.iter().any(|m| {
        m.get("projectId").and_then(|v| v.as_str()) == Some(project_id)
            && m.get("mapped").and_then(|v| v.as_bool()).unwrap_or(true)
    }) {
        return Ok(());
    }
    mappings.retain(|m| m.get("projectId").and_then(|v| v.as_str()) != Some(project_id));
    mappings.push(json!({
        "projectId": project_id,
        "mapped": true,
        "accessTypes": ["public", "reader", "writer", "owner"],
        "allowedEndpointIds": [],
        "allowedFlowIds": [],
    }));
    let mut set = Document::new();
    set.insert("projectMappings", mongodb::bson::to_bson(&mappings)?);
    update_user_by_id(db, uid, set).await?;
    Ok(())
}

/// Project ids/slugs from mappings that include the `mcp` access type.
pub fn mcp_project_scope_from_mappings(mappings: &[Value]) -> Vec<String> {
    mappings
        .iter()
        .filter(|m| m.get("mapped").and_then(|v| v.as_bool()).unwrap_or(true))
        .filter(|m| str_vec(m, "accessTypes").iter().any(|t| t == "mcp"))
        .filter_map(|m| {
            m.get("projectId")
                .or_else(|| m.get("apiProjectId"))
                .or_else(|| m.get("slug"))
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .collect()
}

/// Principal status/connect gates.
pub fn principal_can_connect(principal: &Value) -> bool {
    let status = principal
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("active");
    if status == "disabled" || status == "banned" {
        return false;
    }
    if principal
        .get("banned")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return false;
    }
    let connect = principal
        .get("connect")
        .and_then(|v| v.as_str())
        .unwrap_or("grant");
    connect != "deny"
}

pub fn principal_instance_role_ids(principal: &Value) -> Vec<String> {
    let mut ids = str_vec(principal, "instanceRoleIds");
    if ids.is_empty() {
        if let Some(r) = principal
            .get("role")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ids.push(r.to_string());
        }
    }
    if ids.is_empty() {
        ids.push("editor".into());
    }
    ids
}

pub fn principal_project_mappings(principal: &Value) -> Vec<Value> {
    principal
        .get("projectMappings")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
}

pub async fn permissions_for_principal(db: &Db, principal: &Value) -> Result<Vec<String>> {
    let mut set = Vec::new();
    for rid in principal_instance_role_ids(principal) {
        for p in permissions_for_role(db, &rid).await? {
            if !set.iter().any(|x| x == &p) {
                set.push(p);
            }
        }
    }
    Ok(set)
}

/// Resolve effective access for a user or API-client principal document.
pub async fn effective_principal_access(db: &Db, principal: &Value) -> Result<Value> {
    let mappings = principal_project_mappings(principal);
    if !mappings.is_empty() {
        return Ok(project_mappings_to_api_access(&mappings));
    }
    // Legacy fallback: apiAccess on principal or first role.
    if let Some(access) = principal.get("apiAccess") {
        if !access.is_null() {
            return Ok(access.clone());
        }
    }
    for rid in principal_instance_role_ids(principal) {
        if let Some(role) = get_role(db, &rid).await? {
            if let Some(access) = role.get("apiAccess") {
                if !access.is_null() {
                    return Ok(access.clone());
                }
            }
        }
    }
    // No mappings and no legacy blob: deny-by-default (empty project list).
    Ok(json!({ "projectIds": [] }))
}

fn migration_coll(db: &Db) -> mongodb::Collection<Document> {
    botflow_db(db).collection::<Document>("_migrations")
}

async fn migration_done(db: &Db) -> Result<bool> {
    Ok(migration_coll(db)
        .find_one(doc! { "id": MIGRATION_FLAG })
        .await?
        .is_some())
}

async fn mark_migration_done(db: &Db) -> Result<()> {
    migration_coll(db)
        .update_one(
            doc! { "id": MIGRATION_FLAG },
            doc! { "$set": { "id": MIGRATION_FLAG, "at": now() } },
        )
        .upsert(true)
        .await?;
    Ok(())
}

async fn all_project_ids(db: &Db) -> Result<Vec<String>> {
    let projects = list_api_projects(db).await.unwrap_or_default();
    Ok(projects
        .into_iter()
        .filter_map(|p| {
            p.get("_id")
                .and_then(|v| v.as_str())
                .or_else(|| p.get("id").and_then(|v| v.as_str()))
                .map(String::from)
        })
        .collect())
}

/// Idempotent boot migration to principals v1 fields.
pub async fn ensure_principals_migrated(db: &Db) -> Result<()> {
    crate::ensure_platform_auth_seeded(db).await?;
    patch_builtin_role_permissions(db).await?;
    if migration_done(db).await? {
        return Ok(());
    }
    let project_ids = all_project_ids(db).await?;

    // Users → kind=user + instanceRoleIds + projectMappings + connect
    let mut cursor = users_coll(db).find(doc! {}).await?;
    while let Some(doc) = cursor.try_next().await? {
        let Ok(user) = document_to_json(doc) else {
            continue;
        };
        let id = user
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }
        let mut set = Document::new();
        if user.get("kind").and_then(|v| v.as_str()).is_none() {
            set.insert("kind", "user");
        }
        if user.get("connect").and_then(|v| v.as_str()).is_none() {
            set.insert("connect", "grant");
        }
        let role = user
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("editor")
            .to_string();
        if str_vec(&user, "instanceRoleIds").is_empty() {
            set.insert("instanceRoleIds", vec![role.clone()]);
        }
        if user
            .get("projectMappings")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false)
        {
            // already migrated shape
        } else {
            let access = if let Some(a) = user.get("apiAccess").filter(|a| !a.is_null()) {
                a.clone()
            } else if let Ok(Some(role_doc)) = get_role(db, &role).await {
                role_doc
                    .get("apiAccess")
                    .cloned()
                    .unwrap_or_else(|| json!({}))
            } else {
                json!({})
            };
            // Empty legacy apiAccess meant all projects.
            let mappings = api_access_to_project_mappings(&access, &project_ids);
            if let Ok(b) = mongodb::bson::to_bson(&mappings) {
                set.insert("projectMappings", b);
            }
        }
        if !set.is_empty() {
            set.insert("updatedAt", now());
            let _ = update_user_by_id(db, &id, set).await;
        }
    }

    // API keys → attach principal-style fields on the key doc (kind=api_client mirror).
    let keys = botflow_db(db).collection::<Document>("instance_api_keys");
    let mut kcursor = keys.find(doc! {}).await?;
    while let Some(doc) = kcursor.try_next().await? {
        let Ok(key) = document_to_json(doc.clone()) else {
            continue;
        };
        let id = key
            .get("id")
            .and_then(|v| v.as_str())
            .or_else(|| key.get("_id").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }
        let mut set = Document::new();
        if key.get("kind").and_then(|v| v.as_str()).is_none() {
            set.insert("kind", "api_client");
        }
        if key.get("clientId").and_then(|v| v.as_str()).is_none() {
            set.insert("clientId", id.clone());
        }
        if key.get("connect").and_then(|v| v.as_str()).is_none() {
            set.insert("connect", "grant");
        }
        if key.get("status").and_then(|v| v.as_str()).is_none() {
            let enabled = key.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
            set.insert("status", if enabled { "active" } else { "disabled" });
        }
        if str_vec(&key, "instanceRoleIds").is_empty() {
            set.insert("instanceRoleIds", vec!["api_consumer".to_string()]);
        }
        if key
            .get("projectMappings")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false)
        {
        } else {
            let meta = key.get("metadata").cloned().unwrap_or_else(|| json!({}));
            let mappings = api_access_to_project_mappings(&meta, &project_ids);
            if let Ok(b) = mongodb::bson::to_bson(&mappings) {
                set.insert("projectMappings", b);
            }
        }
        if !set.is_empty() {
            set.insert("updatedAt", now());
            let filter = doc! { "$or": [{ "id": &id }, { "_id": &id }] };
            let _ = keys.update_one(filter, doc! { "$set": set }).await;
        }
    }

    // Strip apiAccess from roles (keep during transition but clear after copy).
    let roles = list_roles(db).await.unwrap_or_default();
    for role in roles {
        let rid = role.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if rid.is_empty() {
            continue;
        }
        let _ = botflow_db(db)
            .collection::<Document>("roles")
            .update_one(doc! { "id": rid }, doc! { "$unset": { "apiAccess": "" } })
            .await;
    }

    mark_migration_done(db).await?;
    Ok(())
}

/// Ensure builtin roles include studio.access / audit.view_all as specified.
async fn patch_builtin_role_permissions(db: &Db) -> Result<()> {
    let patches: &[(&str, &[&str])] = &[
        (
            "admin",
            &[
                "studio.access",
                "audit.view_all",
                "settings.manage",
                "workflows.read",
                "workflows.write",
                "credentials.manage",
                "execute",
                "api.invoke",
                "companies.manage",
                "roles.manage",
                "identities.manage",
                "keys.manage",
                "bff.invoke",
            ],
        ),
        (
            "editor",
            &[
                "studio.access",
                "workflows.read",
                "workflows.write",
                "credentials.manage",
                "execute",
                "api.invoke",
                "bff.invoke",
            ],
        ),
        ("viewer", &["studio.access", "workflows.read"]),
        ("api_consumer", &["api.invoke"]),
        (
            "mcp_consumer",
            &["workflows.read", "execute", "api.invoke"],
        ),
        (
            "otto1890_advisor",
            &[
                "studio.access",
                "workflows.read",
                "execute",
                "api.invoke",
            ],
        ),
        ("shell_user", &["bff.invoke", "api.invoke"]),
    ];
    let roles = botflow_db(db).collection::<Document>("roles");
    for (id, perms) in patches {
        let arr: Vec<_> = perms
            .iter()
            .map(|p| mongodb::bson::Bson::String((*p).to_string()))
            .collect();
        // Match by id only — older DBs may have dropped `builtin: true`.
        let _ = roles
            .update_one(
                doc! { "id": *id },
                doc! {
                    "$set": {
                        "permissions": arr,
                        "builtin": true,
                        "updatedAt": now()
                    }
                },
            )
            .await;
    }
    Ok(())
}

/// Build auth context for any principal (user id or loaded doc).
///
/// Resolves by id first, then by username/email so JWT `sub` values that are
/// usernames (env bootstrap) still match the stored user document.
/// When no principal exists, returns empty roles so `build_auth_context` can
/// apply the JWT role claim (e.g. env admin → admin, not a synthetic editor).
pub async fn build_principal_auth_context(db: &Db, principal_id: &str) -> Result<Value> {
    let user = match find_user_by_id(db, principal_id).await? {
        Some(u) => Some(u),
        None => find_user_by_identity(db, principal_id).await?,
    };
    let Some(principal) = user else {
        let links = crate::list_linked_identities(db, Some(principal_id)).await?;
        return Ok(json!({
            "sub": principal_id,
            "kind": "user",
            "role": "",
            "instanceRoleIds": [],
            "permissions": [],
            "projectMappings": [],
            "apiAccess": {},
            "status": "active",
            "connect": "grant",
            "companyId": "",
            "companyIds": [],
            "companyName": "",
            "linkedIdentities": links,
            "studioAccess": false,
            "auditViewAll": false,
        }));
    };
    // Prefer stable document id as sub when lookup was by username/email.
    let sub = principal
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or(principal_id)
        .to_string();
    let role_ids = principal_instance_role_ids(&principal);
    let primary_role = role_ids.first().cloned().unwrap_or_else(|| "editor".into());
    let permissions = permissions_for_principal(db, &principal).await?;
    let mappings = principal_project_mappings(&principal);
    let api_access = if mappings.is_empty() {
        effective_principal_access(db, &principal).await?
    } else {
        project_mappings_to_api_access(&mappings)
    };
    let links = crate::list_linked_identities(db, Some(&sub)).await?;
    // Prefer displayUsername (e.g. AFRICA\103762) for Data Api EmployeeLookup matching.
    let display_username = principal
        .get("displayUsername")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| principal.get("username").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let username = principal
        .get("username")
        .and_then(|v| v.as_str())
        .unwrap_or(display_username.as_str())
        .to_string();
    // Email/UPN is what Data Api accessFilter matches against EmployeeLookup.
    let email = principal
        .get("email")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(json!({
        "sub": sub,
        "username": username,
        "displayUsername": display_username,
        "email": email,
        "kind": principal.get("kind").and_then(|v| v.as_str()).unwrap_or("user"),
        "role": primary_role,
        "instanceRoleIds": role_ids,
        "permissions": permissions,
        "projectMappings": mappings,
        "apiAccess": api_access,
        "status": principal.get("status").cloned().unwrap_or(json!("active")),
        "connect": principal.get("connect").cloned().unwrap_or(json!("grant")),
        "companyId": principal.get("companyId").cloned().unwrap_or(json!("")),
        "companyIds": principal.get("companyIds").cloned().unwrap_or(json!([])),
        "companyName": principal.get("companyName").cloned().unwrap_or(json!("")),
        "linkedIdentities": links,
        "studioAccess": permissions_include_studio_access(&permissions),
        "auditViewAll": permissions_include_audit_view_all(&permissions),
    }))
}

/// Auth context from an API key document (company client).
pub async fn build_api_client_auth_context(db: &Db, key: &Value) -> Result<Value> {
    let id = key
        .get("id")
        .and_then(|v| v.as_str())
        .or_else(|| key.get("_id").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let mut principal = key.clone();
    let needs_roles = str_vec(&principal, "instanceRoleIds").is_empty();
    let needs_mappings = principal_project_mappings(&principal).is_empty();
    if let Some(obj) = principal.as_object_mut() {
        obj.entry("kind".to_string())
            .or_insert_with(|| json!("api_client"));
        if needs_roles {
            obj.insert("instanceRoleIds".into(), json!(["api_consumer"]));
        }
        if needs_mappings {
            if let Some(meta) = key.get("metadata") {
                let pids = all_project_ids(db).await.unwrap_or_default();
                obj.insert(
                    "projectMappings".into(),
                    Value::Array(api_access_to_project_mappings(meta, &pids)),
                );
            }
        }
    }
    let role_ids = principal_instance_role_ids(&principal);
    let permissions = permissions_for_principal(db, &principal).await?;
    let mappings = principal_project_mappings(&principal);
    let api_access = if mappings.is_empty() {
        key.get("metadata").cloned().unwrap_or_else(|| json!({}))
    } else {
        project_mappings_to_api_access(&mappings)
    };
    Ok(json!({
        "sub": id,
        "kind": "api_client",
        "clientId": key.get("clientId").cloned().unwrap_or(json!(id)),
        "role": role_ids.first().cloned().unwrap_or_else(|| "api_consumer".into()),
        "instanceRoleIds": role_ids,
        "permissions": permissions,
        "projectMappings": mappings,
        "apiAccess": api_access,
        "status": principal.get("status").cloned().unwrap_or(json!("active")),
        "connect": principal.get("connect").cloned().unwrap_or(json!("grant")),
        "studioAccess": false,
        "auditViewAll": false,
        "companyId": key.pointer("/metadata/companyId").cloned().unwrap_or(json!("")),
    }))
}

// --- Refresh tokens ---

fn refresh_tokens_coll(db: &Db) -> mongodb::Collection<Document> {
    botflow_db(db).collection::<Document>("refresh_tokens")
}

pub fn hash_token(raw: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(raw.as_bytes());
    digest.iter().map(|b| format!("{:02x}", b)).collect()
}

pub async fn store_refresh_token(
    db: &Db,
    principal_id: &str,
    raw_token: &str,
    expires_at: chrono::DateTime<Utc>,
) -> Result<()> {
    let id = uuid::Uuid::new_v4().to_string();
    refresh_tokens_coll(db)
        .insert_one(doc! {
            "id": &id,
            "principalId": principal_id,
            "tokenHash": hash_token(raw_token),
            "expiresAt": expires_at.to_rfc3339(),
            "createdAt": now(),
        })
        .await?;
    Ok(())
}

pub async fn consume_refresh_token(db: &Db, raw_token: &str) -> Result<Option<String>> {
    let hash = hash_token(raw_token);
    let Some(doc) = refresh_tokens_coll(db)
        .find_one(doc! { "tokenHash": &hash })
        .await?
    else {
        return Ok(None);
    };
    let _ = refresh_tokens_coll(db)
        .delete_one(doc! { "tokenHash": hash })
        .await?;
    if let Ok(exp) = doc.get_str("expiresAt") {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(exp) {
            if dt < Utc::now() {
                return Ok(None);
            }
        }
    }
    Ok(doc.get_str("principalId").ok().map(str::to_string))
}

pub fn new_refresh_token() -> String {
    format!(
        "bfr_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mapping_level3_empty_allows_all_in_project() {
        let mappings = vec![json!({
            "projectId": "p1",
            "mapped": true,
            "accessTypes": ["public", "writer"],
            "allowedEndpointIds": [],
            "allowedFlowIds": [],
        })];
        assert!(project_mapping_allows(
            &mappings,
            "p1",
            "slug",
            "POST",
            Some("e1"),
            None
        ));
    }

    #[test]
    fn mapping_level3_restricts_endpoints() {
        let mappings = vec![json!({
            "projectId": "p1",
            "mapped": true,
            "accessTypes": ["reader"],
            "allowedEndpointIds": ["e1"],
            "allowedFlowIds": [],
        })];
        assert!(project_mapping_allows(
            &mappings,
            "p1",
            "slug",
            "GET",
            Some("e1"),
            None
        ));
        assert!(!project_mapping_allows(
            &mappings,
            "p1",
            "slug",
            "GET",
            Some("e2"),
            None
        ));
        assert!(!project_mapping_allows(
            &mappings,
            "p1",
            "slug",
            "POST",
            Some("e1"),
            None
        ));
    }

    #[test]
    fn unmapped_project_denied() {
        let mappings = vec![json!({
            "projectId": "p1",
            "mapped": true,
            "accessTypes": ["writer"],
            "allowedEndpointIds": [],
            "allowedFlowIds": [],
        })];
        assert!(!project_mapping_allows(
            &mappings, "p2", "other", "GET", None, None
        ));
    }

    #[test]
    fn mcp_access_type_is_orthogonal_to_http() {
        let mappings = vec![json!({
            "projectId": "p1",
            "mapped": true,
            "accessTypes": ["public", "mcp"],
            "allowedEndpointIds": ["ep-wf"],
            "allowedFlowIds": ["flow-1"],
        })];
        // mcp alone does not grant HTTP invoke
        assert!(!project_mapping_allows(
            &mappings, "p1", "slug", "GET", None, Some("flow-1")
        ));
        assert!(project_mapping_allows_mcp(
            &mappings, "p1", "slug", None, Some("flow-1")
        ));
        // mcp reuses Allow API calls as well as Allow flows
        assert!(project_mapping_allows_mcp(
            &mappings, "p1", "slug", None, Some("ep-wf")
        ));
        assert!(!project_mapping_allows_mcp(
            &mappings, "p1", "slug", None, Some("flow-2")
        ));
        assert_eq!(mcp_project_scope_from_mappings(&mappings), vec!["p1".to_string()]);
    }

    #[test]
    fn mcp_scope_empty_without_mcp_type() {
        let mappings = vec![json!({
            "projectId": "p1",
            "mapped": true,
            "accessTypes": ["writer"],
            "allowedEndpointIds": [],
            "allowedFlowIds": [],
        })];
        assert!(!project_mapping_allows_mcp(
            &mappings, "p1", "slug", Some("e1"), None
        ));
        assert!(mcp_project_scope_from_mappings(&mappings).is_empty());
    }

    #[test]
    fn studio_and_audit_permission_helpers() {
        assert!(permissions_include_studio_access(&[
            "studio.access".into(),
            "workflows.read".into()
        ]));
        assert!(!permissions_include_studio_access(&["api.invoke".into()]));
        assert!(permissions_include_audit_view_all(&["audit.view_all".into()]));
        assert!(!permissions_include_audit_view_all(&["studio.access".into()]));
    }

    #[test]
    fn empty_legacy_api_access_maps_to_all_projects() {
        let all = vec!["a".into(), "b".into()];
        let maps = api_access_to_project_mappings(&json!({}), &all);
        assert_eq!(maps.len(), 2);
        assert!(maps.iter().all(|m| m["mapped"] == true));
    }

    #[test]
    fn connect_deny_blocks_principal() {
        assert!(!principal_can_connect(&json!({ "status": "active", "connect": "deny" })));
        assert!(!principal_can_connect(&json!({ "status": "disabled", "connect": "grant" })));
        assert!(principal_can_connect(&json!({ "status": "active", "connect": "grant" })));
    }
}
