//! Public `/apis/{slug}` surface: OpenAPI, Swagger UI, and endpoint dispatch.

use crate::routes::HttpState;
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};
use botflow_security::{resolve_principal, string_list_param, verify_hs256_jwt};
use botflow_workflow_model::RunStatus;
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tracing::error;

fn with_response_time(started: Instant, mut response: Response) -> Response {
    let ms = started.elapsed().as_millis();
    if let Ok(val) = HeaderValue::from_str(&format!("{ms}ms")) {
        response.headers_mut().insert("x-response-time", val);
    }
    if let Ok(val) = HeaderValue::from_str(&format!("botflow;dur={ms}")) {
        response.headers_mut().insert("server-timing", val);
    }
    response
}

pub fn router() -> Router<HttpState> {
    Router::new()
        .route("/apis/{slug}/openapi.json", get(openapi_json))
        .route("/apis/{slug}/swagger", get(swagger_ui))
        .route("/apis/{slug}/{*rest}", any(dispatch))
}

fn project_id(project: &Value) -> String {
    project
        .get("_id")
        .or_else(|| project.get("id"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string().trim_matches('"').to_string(),
        })
        .unwrap_or_default()
}

fn json_str(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn normalize_path(path: &str) -> String {
    path.trim().trim_matches('/').to_string()
}

fn public_base_url() -> String {
    std::env::var("PUBLIC_BASE_URL").unwrap_or_else(|_| {
        let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
        let port = std::env::var("PORT").unwrap_or_else(|_| "8788".into());
        format!("http://{host}:{port}")
    })
}

fn params_from_schema(schema: Option<&Value>, location: &str) -> Vec<Value> {
    let Some(schema) = schema.filter(|s| s.is_object()) else {
        return vec![];
    };
    let props = schema
        .get("properties")
        .and_then(|p| p.as_object())
        .cloned()
        .unwrap_or_default();
    let required: std::collections::HashSet<String> = schema
        .get("required")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    props
        .into_iter()
        .map(|(name, prop)| {
            json!({
                "name": name,
                "in": location,
                "required": required.contains(&name),
                "schema": prop,
                "description": prop.get("description").and_then(|d| d.as_str()).unwrap_or(""),
            })
        })
        .collect()
}

fn path_params_from_template(path: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if let Some(name) = part.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            out.push(json!({
                "name": name,
                "in": "path",
                "required": true,
                "schema": { "type": "string" },
            }));
            continue;
        }
        // Mixed tokens e.g. {referenceType}s
        if let Some(open) = part.find('{') {
            if let Some(close) = part.find('}') {
                if open < close {
                    let name = &part[open + 1..close];
                    out.push(json!({
                        "name": name,
                        "in": "path",
                        "required": true,
                        "schema": { "type": "string" },
                    }));
                }
            }
        }
    }
    out
}

fn endpoint_needs_bearer(ep: &Value) -> bool {
    matches!(
        ep.get("auth").and_then(|a| a.as_str()).unwrap_or("none"),
        "jwt" | "headerBearer"
    )
}

fn endpoint_needs_api_key(ep: &Value) -> bool {
    ep.get("auth").and_then(|a| a.as_str()) == Some("apiKey")
}

fn docs_security_scheme_flags(project: &Value, all_endpoints: &[Value]) -> (bool, bool, String) {
    let auth = project.get("auth").cloned().unwrap_or(json!({}));
    let scheme_name = auth
        .get("schemeName")
        .and_then(|s| s.as_str())
        .unwrap_or("Bearer")
        .to_string();
    let project_jwt = auth.get("mode").and_then(|m| m.as_str()) == Some("jwt");
    let use_bearer = project_jwt || all_endpoints.iter().any(endpoint_needs_bearer);
    let use_api_key = all_endpoints.iter().any(endpoint_needs_api_key);
    (use_bearer, use_api_key, scheme_name)
}

/// Ensure Authorize stays available even when protected ops are filtered out of the paths.
fn apply_docs_security_schemes(doc: &mut Value, project: &Value, all_endpoints: &[Value]) {
    let (use_bearer, use_api_key, scheme_name) =
        docs_security_scheme_flags(project, all_endpoints);
    if !use_bearer && !use_api_key {
        return;
    }
    let components = doc
        .as_object_mut()
        .and_then(|o| o.get_mut("components"))
        .and_then(|c| c.as_object_mut());
    let Some(components) = components else {
        return;
    };
    let schemes = components
        .entry("securitySchemes".to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut();
    let Some(schemes) = schemes else {
        return;
    };
    if use_bearer {
        schemes.entry(scheme_name.clone()).or_insert_with(|| {
            json!({
                "type": "http",
                "scheme": "bearer",
                "bearerFormat": "JWT",
                "description": "Paste a Otto1890 Flow session JWT (Profile → Session JWT) or API key.",
            })
        });
    }
    if use_api_key {
        schemes
            .entry("ApiKey".to_string())
            .or_insert_with(|| {
                json!({
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-Api-Key",
                    "description": "API key required (X-Api-Key header).",
                })
            });
    }
    if use_bearer {
        if let Some(obj) = doc.as_object_mut() {
            if obj
                .get("security")
                .and_then(|s| s.as_array())
                .map(|a| a.is_empty())
                .unwrap_or(true)
            {
                obj.insert(
                    "security".into(),
                    json!([{ scheme_name.as_str(): [] }]),
                );
            }
        }
    }
}

pub fn build_openapi_document(project: &Value, endpoints: &[Value]) -> Value {
    let mut paths = Map::new();
    let (use_bearer, use_api_key, scheme_name) =
        docs_security_scheme_flags(project, endpoints);

    for ep in endpoints {
        let path = normalize_path(&json_str(ep, "path"));
        if path.is_empty() {
            continue;
        }
        let path_key = format!("/{path}");
        let method = json_str(ep, "method").to_lowercase();
        if method.is_empty() {
            continue;
        }

        let mut parameters = path_params_from_template(&path);
        parameters.extend(params_from_schema(ep.get("requestQuerySchema"), "query"));

        let response_status = ep
            .get("responseStatus")
            .and_then(|v| v.as_u64())
            .unwrap_or(200)
            .to_string();
        let mut responses = Map::new();
        let mut success = json!({ "description": "Success" });
        if let Some(schema) = ep.get("responseSchema") {
            if !schema.is_null() {
                success["content"] = json!({
                    "application/json": { "schema": schema }
                });
            }
        }
        responses.insert(response_status, success);
        responses.insert("401".into(), json!({ "description": "Unauthorized" }));
        responses.insert(
            "500".into(),
            json!({
                "description": "Error",
                "content": {
                    "application/json": {
                        "schema": {
                            "type": "object",
                            "properties": { "message": { "type": "string" } }
                        }
                    }
                }
            }),
        );

        let mut op = json!({
            "operationId": ep.get("operationId").and_then(|v| v.as_str()).unwrap_or(&format!("{}_{}", method, path)),
            "summary": ep.get("summary").and_then(|v| v.as_str()).unwrap_or(&path),
            "tags": [ep.get("tag").and_then(|v| v.as_str()).unwrap_or("default")],
            "parameters": parameters,
            "responses": responses,
        });

        if matches!(method.as_str(), "post" | "put" | "patch") {
            if let Some(body_schema) = ep.get("requestBodySchema") {
                if !body_schema.is_null() {
                    op["requestBody"] = json!({
                        "required": true,
                        "content": {
                            "application/json": { "schema": body_schema }
                        }
                    });
                }
            }
        }

        let ep_auth = ep.get("auth").and_then(|a| a.as_str()).unwrap_or("none");
        op["security"] = match ep_auth {
            "apiKey" => json!([{ "ApiKey": [] }]),
            "jwt" | "headerBearer" => json!([{ scheme_name.as_str(): [] }]),
            _ => json!([]),
        };

        let entry = paths.entry(path_key).or_insert_with(|| json!({}));
        if let Some(obj) = entry.as_object_mut() {
            obj.insert(method, op);
        }
    }

    let mut schemas = project
        .get("schemas")
        .and_then(|s| s.as_object())
        .cloned()
        .unwrap_or_default();
    schemas.remove("__seedVersion");

    let mut components = json!({ "schemas": schemas });
    if use_bearer || use_api_key {
        let mut schemes = Map::new();
        if use_bearer {
            schemes.insert(
                scheme_name.clone(),
                json!({
                    "type": "http",
                    "scheme": "bearer",
                    "bearerFormat": "JWT",
                    "description": "Paste a Otto1890 Flow session JWT (Profile → Session JWT) or API key.",
                }),
            );
        }
        if use_api_key {
            schemes.insert(
                "ApiKey".into(),
                json!({
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-Api-Key",
                    "description": "API key required (X-Api-Key header).",
                }),
            );
        }
        components["securitySchemes"] = Value::Object(schemes);
    }

    let slug = json_str(project, "slug");
    let mut version = json_str(project, "version");
    if version.is_empty() {
        version = "v1".into();
    }
    let security = if use_bearer {
        json!([{ scheme_name.as_str(): [] }])
    } else {
        json!([])
    };
    json!({
        "openapi": "3.0.3",
        "info": {
            "title": json_str(project, "name"),
            "description": json_str(project, "description"),
            "version": version,
        },
        "servers": [{
            "url": format!("{}/apis/{}", public_base_url(), slug),
            "description": "Otto1890 Flow API Integration",
        }],
        "paths": paths,
        "components": components,
        "security": security,
    })
}

fn swagger_ui_html(spec_url: &str, title: &str) -> String {
    let safe_title = title.replace('<', "&lt;");
    let spec = serde_json::to_string(spec_url).unwrap_or_else(|_| "\"\"".into());
    // Use r## so embedded "#id" selectors do not terminate the raw string.
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <title>{safe_title} — Swagger</title>
  <link rel="stylesheet" href="https://unpkg.com/swagger-ui-dist@5.17.14/swagger-ui.css" />
  <style>
    body{{margin:0}}
    .topbar{{display:none}}
    #bf-auth-hint{{padding:10px 16px;font:14px/1.4 system-ui,sans-serif;background:#fff8e6;border-bottom:1px solid #f0e0a0;color:#5c4b00}}
    .bf-exec-time{{margin:0 0 12px;padding:8px 12px;font:13px/1.4 system-ui,sans-serif;background:#eef6ff;border:1px solid #c5daf5;border-radius:4px;color:#1a3a5c}}
    .bf-exec-time strong{{font-weight:600}}
  </style>
</head>
<body>
  <div id="bf-auth-hint">Authorize with JWT (Bearer) or X-Api-Key — the operation list reloads to show endpoints your credentials may call.</div>
  <div id="swagger-ui"></div>
  <script src="https://unpkg.com/swagger-ui-dist@5.17.14/swagger-ui-bundle.js"></script>
  <script>
    (async function () {{
      const specUrl = {spec};
      const params = new URLSearchParams(location.search);
      let token = params.get("token") || "";
      let apiKey = params.get("api_key") || params.get("apiKey") || "";
      let lastReqStart = 0;
      let reloadTimer = null;
      let reloading = false;

      function authHeaders() {{
        const headers = {{}};
        if (token) headers["Authorization"] = "Bearer " + token;
        if (apiKey) headers["X-Api-Key"] = apiKey;
        return headers;
      }}

      function showExecTime(label) {{
        document.querySelectorAll(".opblock.is-open .responses-inner").forEach(function (inner) {{
          let badge = inner.querySelector(".bf-exec-time");
          if (!badge) {{
            badge = document.createElement("div");
            badge.className = "bf-exec-time";
            inner.insertBefore(badge, inner.firstChild);
          }}
          badge.innerHTML = "<strong>Execution time:</strong> " + label;
        }});
      }}

      function bearerSchemeName(specDoc) {{
        const schemes = (specDoc.components && specDoc.components.securitySchemes) || {{}};
        return Object.keys(schemes).find(function (k) {{
          const s = schemes[k];
          return s && s.type === "http" && String(s.scheme || "").toLowerCase() === "bearer";
        }}) || "Bearer";
      }}

      function readAuthFromUi() {{
        try {{
          const authorized = window.ui.getSystem().authSelectors.authorized();
          const js = authorized && authorized.toJS ? authorized.toJS() : (authorized || {{}});
          let nextToken = "";
          let nextKey = "";
          Object.keys(js).forEach(function (name) {{
            const entry = js[name] || {{}};
            const schema = entry.schema || {{}};
            const value = entry.value || "";
            if (!value) return;
            if (schema.type === "http" && String(schema.scheme || "").toLowerCase() === "bearer") {{
              nextToken = value;
            }} else if (schema.type === "apiKey") {{
              nextKey = value;
            }} else if (String(name).toLowerCase() === "apikey") {{
              nextKey = value;
            }}
          }});
          token = nextToken || (params.get("token") || "");
          apiKey = nextKey || (params.get("api_key") || params.get("apiKey") || "");
        }} catch (_) {{}}
      }}

      async function fetchSpec() {{
        const res = await fetch(specUrl, {{ headers: authHeaders(), cache: "no-store" }});
        if (!res.ok) {{
          throw new Error("HTTP " + res.status);
        }}
        return res.json();
      }}

      async function reloadFilteredSpec() {{
        if (reloading || !window.ui) return;
        reloading = true;
        try {{
          readAuthFromUi();
          const specDoc = await fetchSpec();
          window.ui.specActions.updateJsonSpec(specDoc);
          const hint = document.getElementById("bf-auth-hint");
          if (hint) {{
            const n = Object.keys((specDoc.paths) || {{}}).length;
            hint.textContent = token || apiKey
              ? "Authorized — showing " + n + " path(s) your credentials may call. Logout to return to public endpoints."
              : "Authorize with JWT (Bearer) or X-Api-Key — the operation list reloads to show endpoints your credentials may call.";
          }}
        }} catch (e) {{
          const hint = document.getElementById("bf-auth-hint");
          if (hint) {{
            hint.textContent = "Authorized credentials could not reload OpenAPI (" + e + "). Check the JWT / API key and try again.";
          }}
        }} finally {{
          reloading = false;
        }}
      }}

      function scheduleReload() {{
        if (reloadTimer) clearTimeout(reloadTimer);
        reloadTimer = setTimeout(function () {{ reloadFilteredSpec(); }}, 50);
      }}

      function wireAuthReload() {{
        try {{
          const system = window.ui.getSystem();
          const authorize = system.authActions.authorize;
          const logout = system.authActions.logout;
          system.authActions.authorize = function (payload) {{
            const result = authorize(payload);
            scheduleReload();
            return result;
          }};
          system.authActions.logout = function (payload) {{
            const result = logout(payload);
            scheduleReload();
            return result;
          }};
        }} catch (_) {{}}
      }}

      let specDoc;
      try {{
        specDoc = await fetchSpec();
      }} catch (e) {{
        document.getElementById("swagger-ui").textContent =
          "Failed to load OpenAPI (" + e + "). Provide ?token= or ?api_key= with credentials that can access this API, or use Authorize after load.";
        return;
      }}
      const bearerName = bearerSchemeName(specDoc);
      window.ui = SwaggerUIBundle({{
        spec: specDoc,
        dom_id: "#swagger-ui",
        deepLinking: true,
        persistAuthorization: true,
        presets: [SwaggerUIBundle.presets.apis],
        layout: "BaseLayout",
        requestInterceptor: function (req) {{
          lastReqStart = performance.now();
          if (token && !req.headers.Authorization && !req.headers.authorization) {{
            req.headers.Authorization = "Bearer " + token;
          }}
          if (apiKey && !req.headers["X-Api-Key"] && !req.headers["x-api-key"]) {{
            req.headers["X-Api-Key"] = apiKey;
          }}
          return req;
        }},
        responseInterceptor: function (res) {{
          const hdrs = res.headers || {{}};
          const server = hdrs["x-response-time"] || hdrs["X-Response-Time"];
          const clientMs = lastReqStart ? Math.round(performance.now() - lastReqStart) : null;
          const label = server || (clientMs != null ? clientMs + "ms" : null);
          if (label) {{
            setTimeout(function () {{ showExecTime(label); }}, 0);
          }}
          return res;
        }},
        onComplete: function () {{
          try {{
            if (token) window.ui.preauthorizeApiKey(bearerName, token);
            if (apiKey) window.ui.preauthorizeApiKey("ApiKey", apiKey);
          }} catch (_) {{}}
          wireAuthReload();
          // PersistAuthorization / ?token= may already be set — refresh filtered ops once.
          if (token || apiKey) scheduleReload();
        }}
      }});
    }})();
  </script>
</body>
</html>"##
    )
}

/// Match OpenAPI-style templates e.g. Opportunity/{{id}}/Won
fn match_path_template(template: &str, actual: &str) -> Option<HashMap<String, String>> {
    let t_parts: Vec<&str> = template.split('/').filter(|p| !p.is_empty()).collect();
    let a_parts: Vec<&str> = actual.split('/').filter(|p| !p.is_empty()).collect();
    if t_parts.len() != a_parts.len() {
        return None;
    }
    let mut params = HashMap::new();
    for (t, a) in t_parts.into_iter().zip(a_parts) {
        if let Some(name) = t.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            params.insert(name.to_string(), a.to_string());
            continue;
        }
        if let Some(open) = t.find('{') {
            if let Some(close) = t.find('}') {
                if open == 0 && close + 1 < t.len() {
                    let name = &t[1..close];
                    let suffix = &t[close + 1..];
                    if a.ends_with(suffix) && a.len() > suffix.len() {
                        params.insert(
                            name.to_string(),
                            a[..a.len() - suffix.len()].to_string(),
                        );
                        continue;
                    }
                    return None;
                }
            }
        }
        if t != a {
            return None;
        }
    }
    Some(params)
}

struct ResolvedEndpoint {
    project: Value,
    endpoint: Value,
    workflow_id: String,
    path_params: HashMap<String, String>,
}

async fn resolve_endpoint(
    state: &HttpState,
    slug: &str,
    method: &str,
    rest_path: &str,
) -> Option<ResolvedEndpoint> {
    let project = botflow_storage::find_api_project_by_slug(&state.app.db, slug)
        .await
        .ok()
        .flatten()?;
    if project.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
        return None;
    }
    let pid = project_id(&project);
    let path = normalize_path(rest_path);
    let method_upper = method.to_uppercase();
    let endpoints = botflow_storage::list_api_endpoints_for_project(&state.app.db, &pid)
        .await
        .ok()?;

    let mut path_params = HashMap::new();
    let mut endpoint = endpoints.iter().find(|ep| {
        json_str(ep, "method").eq_ignore_ascii_case(&method_upper)
            && normalize_path(&json_str(ep, "path")) == path
    });

    if endpoint.is_none() {
        for cand in &endpoints {
            if !json_str(cand, "method").eq_ignore_ascii_case(&method_upper) {
                continue;
            }
            let template = normalize_path(&json_str(cand, "path"));
            if !template.contains('{') {
                continue;
            }
            if let Some(matched) = match_path_template(&template, &path) {
                path_params = matched;
                endpoint = Some(cand);
                break;
            }
        }
    }

    let endpoint = endpoint?.clone();
    let workflow_id = json_str(&endpoint, "workflowId");
    if workflow_id.is_empty() {
        return None;
    }
    let wf = state.app.get_workflow(&workflow_id).await.ok().flatten()?;
    if !wf.enabled {
        return None;
    }

    Some(ResolvedEndpoint {
        project,
        endpoint,
        workflow_id,
        path_params,
    })
}

fn extract_respond(run_output: Option<&Value>, node_states: &[botflow_workflow_model::NodeRunState]) -> (u16, Value, Option<Map<String, Value>>) {
    let candidate = run_output
        .and_then(unwrap_respond_value)
        .or_else(|| {
            node_states
                .iter()
                .rev()
                .find_map(|n| n.output.as_ref().and_then(unwrap_respond_value))
        });

    if let Some(obj) = candidate {
        let status = obj
            .get("statusCode")
            .or_else(|| obj.get("status"))
            .and_then(|v| v.as_u64())
            .unwrap_or(200) as u16;
        let body = obj.get("body").cloned().unwrap_or(Value::Null);
        if let Some(wrapped) = body.as_object() {
            if wrapped.contains_key("headers") && wrapped.contains_key("body") {
                let headers = wrapped
                    .get("headers")
                    .and_then(|h| h.as_object())
                    .cloned();
                let inner = wrapped.get("body").cloned().unwrap_or(Value::Null);
                return (status, inner, headers);
            }
        }
        return (status, body, None);
    }

    (
        200,
        run_output.cloned().unwrap_or(Value::Null),
        None,
    )
}

fn unwrap_respond_value(v: &Value) -> Option<Value> {
    match v {
        Value::Array(items) => items.iter().rev().find_map(unwrap_respond_value),
        Value::Object(map) => {
            if map.contains_key("statusCode") && map.contains_key("body") {
                Some(Value::Object(map.clone()))
            } else if map.get("respond").and_then(|r| r.as_bool()) == Some(true) {
                Some(Value::Object(map.clone()))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn bearer_from_headers(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            let v = v.trim();
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
}

fn api_key_from_headers(headers: &HeaderMap) -> Option<String> {
    headers.iter().find_map(|(k, v)| {
        if k.as_str().eq_ignore_ascii_case("x-api-key") {
            v.to_str().ok().map(|s| s.trim().to_string())
        } else {
            None
        }
    })
    .filter(|s| !s.is_empty())
}

fn endpoint_doc_id(endpoint: &Value) -> String {
    json_str(endpoint, "id")
}

fn forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "message": "Forbidden" })),
    )
        .into_response()
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "message": "Unauthorized" })),
    )
        .into_response()
}

/// Optional named pilot gate from API project `dataApi.pilotPrincipals` only.
/// Canvas `accessFilter` must not carry / override this list — who may call is
/// Flow user access (roles + mapping); this is an admin project setting.
fn enforce_data_api_pilot_principals(
    project: &Value,
    jwt: Option<&Value>,
) -> Result<(), Response> {
    let data_api = project
        .get("dataApi")
        .or_else(|| project.pointer("/enhancements/dataApi"));
    let pilots = string_list_param(data_api.and_then(|d| d.get("pilotPrincipals")));
    if pilots.is_empty() {
        return Ok(());
    }
    let paths = {
        let configured = string_list_param(data_api.and_then(|d| d.get("principalPaths")));
        if configured.is_empty() {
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
            configured
        }
    };
    let identity = json!({ "jwt": jwt.cloned().unwrap_or(Value::Null) });
    let principal = resolve_principal(&identity, &paths);
    if principal.is_empty()
        || !pilots
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&principal))
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "forbidden: principal not in pilotPrincipals allow-list"
            })),
        )
            .into_response());
    }
    Ok(())
}

/// Enforce `api.invoke` + Level 1–3 project mapping (or legacy apiAccess).
fn enforce_jwt_api_access(
    ctx: &Value,
    project: &Value,
    endpoint: &Value,
    method: &str,
    path: &str,
) -> Result<(), Response> {
    let perms: Vec<String> = ctx
        .get("permissions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if !botflow_storage::permissions_include_api_invoke(&perms) {
        return Err(forbidden());
    }
    let pid = project_id(project);
    let slug = json_str(project, "slug");
    let eid = endpoint_doc_id(endpoint);
    let flow_id = endpoint
        .get("workflowId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    if !botflow_storage::auth_context_allows(
        ctx,
        &pid,
        &slug,
        method,
        path,
        if eid.is_empty() { None } else { Some(eid.as_str()) },
        flow_id,
    ) {
        return Err(forbidden());
    }
    Ok(())
}

/// Caller access used to filter OpenAPI/Swagger to allowed operations.
enum DocsAccess {
    /// No credentials — only `auth: none` endpoints.
    Anonymous,
    /// Instance JWT principal (full auth context).
    Jwt { ctx: Value },
    /// Instance API key / API Integration client document.
    ApiKey { key: Value },
}

fn jwt_permissions(ctx: &Value) -> Vec<String> {
    ctx.get("permissions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

async fn docs_access_from_api_key(state: &HttpState, key: &str) -> Result<DocsAccess, Response> {
    match botflow_storage::verify_instance_api_key(&state.app.db, key).await {
        Ok(Some(verified)) => Ok(DocsAccess::ApiKey { key: verified }),
        Ok(None) => Err(unauthorized()),
        Err(_) => Err(unauthorized()),
    }
}

/// Resolve JWT or API key from docs request headers / query. Invalid creds → 401.
async fn resolve_docs_access(
    state: &HttpState,
    headers: &HeaderMap,
    query_token: Option<&str>,
    query_api_key: Option<&str>,
) -> Result<DocsAccess, Response> {
    let bearer = bearer_from_headers(headers)
        .or_else(|| {
            query_token
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
        });
    let api_key = api_key_from_headers(headers).or_else(|| {
        query_api_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    });

    if let Some(token) = bearer {
        if let Ok(claims) = state.jwt.verify(&token) {
            let ctx = botflow_storage::build_auth_context(
                &state.app.db,
                &claims.sub,
                &claims.role,
            )
            .await
            .unwrap_or_else(|_| {
                json!({
                    "sub": claims.sub,
                    "role": claims.role,
                    "permissions": [],
                    "projectMappings": [],
                    "apiAccess": {}
                })
            });
            return Ok(DocsAccess::Jwt { ctx });
        }
        // Accept API keys pasted into Swagger Bearer (same as MCP / dispatch).
        if let Ok(access) = docs_access_from_api_key(state, &token).await {
            return Ok(access);
        }
        return Err(unauthorized());
    }

    if let Some(key) = api_key {
        return docs_access_from_api_key(state, &key).await;
    }

    Ok(DocsAccess::Anonymous)
}

/// Filter endpoints for OpenAPI: anonymous sees only `auth: none`; authenticated
/// callers see endpoints their access allows (same rules as dispatch).
fn filter_endpoints_for_docs(
    project: &Value,
    endpoints: &[Value],
    docs: &DocsAccess,
) -> Vec<Value> {
    let pid = project_id(project);
    let slug = json_str(project, "slug");
    endpoints
        .iter()
        .filter(|ep| {
            let ep_auth = ep.get("auth").and_then(|a| a.as_str()).unwrap_or("none");
            if ep_auth == "none" || ep_auth.is_empty() {
                return true;
            }
            let method = json_str(ep, "method");
            let path = normalize_path(&json_str(ep, "path"));
            let eid = endpoint_doc_id(ep);
            let eid_opt = if eid.is_empty() {
                None
            } else {
                Some(eid.as_str())
            };
            let flow_id = ep
                .get("workflowId")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            match docs {
                DocsAccess::Anonymous => false,
                DocsAccess::Jwt { ctx } => {
                    let perms = jwt_permissions(ctx);
                    if !botflow_storage::permissions_include_api_invoke(&perms) {
                        return false;
                    }
                    botflow_storage::auth_context_allows(
                        ctx,
                        &pid,
                        &slug,
                        &method,
                        &path,
                        eid_opt,
                        flow_id,
                    )
                }
                DocsAccess::ApiKey { key } => botflow_storage::instance_api_key_allows(
                    key, &pid, &slug, &method, &path, eid_opt,
                ),
            }
        })
        .cloned()
        .collect()
}

/// Build the same caller `jwt` envelope Studio `/run` injects, so accessFilter
/// resolves email/UPN first (EmployeeLookup) instead of Windows `displayUsername`.
fn studio_compatible_jwt(sub: &str, role: &str, ctx: &Value) -> Value {
    let display = ctx
        .get("displayUsername")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| ctx.get("username").and_then(|v| v.as_str()))
        .unwrap_or(sub);
    let email = ctx
        .get("email")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    json!({
        "sub": sub,
        "role": role,
        "preferred_username": display,
        "unique_name": display,
        "upn": email,
        "botflow": ctx,
    })
}

/// Fill missing identity claims on an external/project JWT from auth context.
fn enrich_jwt_identity_claims(payload: &mut Value, ctx: &Value) {
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    let display = ctx
        .get("displayUsername")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| ctx.get("username").and_then(|v| v.as_str()))
        .unwrap_or("");
    let email = ctx
        .get("email")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !email.is_empty() {
        obj.entry("upn".to_string()).or_insert_with(|| json!(email));
    }
    if !display.is_empty() {
        obj.entry("preferred_username".to_string())
            .or_insert_with(|| json!(display));
        obj.entry("unique_name".to_string())
            .or_insert_with(|| json!(display));
    }
    obj.insert("botflow".into(), ctx.clone());
}

async fn authorize_endpoint(
    state: &HttpState,
    project: &Value,
    endpoint: &Value,
    method: &str,
    path: &str,
    headers: &HeaderMap,
) -> Result<Option<Value>, Response> {
    let ep_auth = endpoint.get("auth").and_then(|a| a.as_str()).unwrap_or("none");
    let eid = endpoint_doc_id(endpoint);
    let eid_opt = if eid.is_empty() {
        None
    } else {
        Some(eid.as_str())
    };
    match ep_auth {
        "none" | "" => Ok(None),
        "apiKey" => {
            let key = api_key_from_headers(headers).ok_or_else(unauthorized)?;
            let pid = project_id(project);
            let slug = json_str(project, "slug");
            if let Ok(Some(verified)) =
                botflow_storage::verify_instance_api_key(&state.app.db, &key).await
            {
                if botflow_storage::instance_api_key_allows(
                    &verified, &pid, &slug, method, path, eid_opt,
                ) {
                    return Ok(Some(botflow_storage::api_key_auth_context(&verified)));
                }
                return Err(forbidden());
            }
            Err(unauthorized())
        }
        "headerBearer" => {
            let token = bearer_from_headers(headers).ok_or_else(unauthorized)?;
            let expected = project
                .get("auth")
                .and_then(|a| a.get("jwtSecret"))
                .and_then(|s| s.as_str())
                .unwrap_or("");
            if expected.is_empty() || token != expected {
                return Err(unauthorized());
            }
            Ok(Some(json!({ "bearer": true })))
        }
        "jwt" => {
            let token = bearer_from_headers(headers).ok_or_else(unauthorized)?;
            let secret = project
                .get("auth")
                .and_then(|a| a.get("jwtSecret"))
                .and_then(|s| s.as_str())
                .unwrap_or("botflow-dev-jwt-secret");
            match verify_hs256_jwt(&token, secret) {
                Ok(payload) => {
                    let sub = payload
                        .get("sub")
                        .or_else(|| payload.get("nameid"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let role = payload
                        .get("role")
                        .and_then(|v| v.as_str())
                        .unwrap_or("shell_user");
                    let principal = if sub.is_empty() { "anonymous" } else { sub };
                    let ctx = botflow_storage::build_auth_context(
                        &state.app.db,
                        principal,
                        role,
                    )
                    .await
                    .unwrap_or_else(|_| {
                        json!({
                            "sub": principal,
                            "role": role,
                            "permissions": [],
                            "apiAccess": {}
                        })
                    });
                    enforce_jwt_api_access(&ctx, project, endpoint, method, path)?;
                    let mut merged = payload;
                    enrich_jwt_identity_claims(&mut merged, &ctx);
                    Ok(Some(merged))
                }
                Err(_) => {
                    // Also accept studio-issued Otto1890 Flow JWTs (instance secret).
                    if let Ok(claims) = state.jwt.verify(&token) {
                        let ctx = botflow_storage::build_auth_context(
                            &state.app.db,
                            &claims.sub,
                            &claims.role,
                        )
                        .await
                        .unwrap_or_else(|_| {
                            json!({
                                "sub": claims.sub.clone(),
                                "role": claims.role.clone(),
                                "permissions": [],
                                "apiAccess": {}
                            })
                        });
                        enforce_jwt_api_access(&ctx, project, endpoint, method, path)?;
                        // Match Studio `/run` envelope so accessFilter uses email/UPN.
                        return Ok(Some(studio_compatible_jwt(
                            &claims.sub,
                            &claims.role,
                            &ctx,
                        )));
                    }
                    Err(unauthorized())
                }
            }
        }
        other => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": format!("Unsupported auth mode: {other}") })),
        )
            .into_response()),
    }
}

#[derive(Debug, Default, serde::Deserialize)]
struct DocsQuery {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default, alias = "apiKey")]
    api_key_camel: Option<String>,
}

async fn openapi_json(
    State(state): State<HttpState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Query(query): Query<DocsQuery>,
) -> Response {
    let Some(project) = botflow_storage::find_api_project_by_slug(&state.app.db, &slug)
        .await
        .ok()
        .flatten()
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "API not found" })),
        )
            .into_response();
    };
    let api_key = query
        .api_key
        .as_deref()
        .or(query.api_key_camel.as_deref());
    let docs = match resolve_docs_access(
        &state,
        &headers,
        query.token.as_deref(),
        api_key,
    )
    .await
    {
        Ok(d) => d,
        Err(resp) => return resp,
    };
    let pid = project_id(&project);
    let endpoints = botflow_storage::list_api_endpoints_for_project(&state.app.db, &pid)
        .await
        .unwrap_or_default();
    let filtered = filter_endpoints_for_docs(&project, &endpoints, &docs);
    let mut doc = build_openapi_document(&project, &filtered);
    // Keep Authorize schemes even when protected paths are filtered out.
    apply_docs_security_schemes(&mut doc, &project, &endpoints);
    Json(doc).into_response()
}

async fn swagger_ui(
    State(state): State<HttpState>,
    Path(slug): Path<String>,
) -> Response {
    let Some(project) = botflow_storage::find_api_project_by_slug(&state.app.db, &slug)
        .await
        .ok()
        .flatten()
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "API not found" })),
        )
            .into_response();
    };
    let title = json_str(&project, "name");
    let title = if title.is_empty() { slug.clone() } else { title };
    // Spec URL is same-origin; Swagger page forwards ?token= / ?api_key= and Authorize headers.
    let spec_url = format!("/apis/{slug}/openapi.json");
    Html(swagger_ui_html(&spec_url, &title)).into_response()
}

async fn dispatch(
    State(state): State<HttpState>,
    Path((slug, rest)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let started = Instant::now();
    let rest = normalize_path(&rest);
    if rest == "openapi.json" || rest == "swagger" {
        return with_response_time(
            started,
            (StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" }))).into_response(),
        );
    }

    let Some(resolved) = resolve_endpoint(&state, &slug, method.as_str(), &rest).await else {
        return with_response_time(
            started,
            (
                StatusCode::NOT_FOUND,
                Json(json!({
                    "message": format!("No endpoint {} /{} on API {}", method, rest, slug)
                })),
            )
                .into_response(),
        );
    };

    let jwt = match authorize_endpoint(
        &state,
        &resolved.project,
        &resolved.endpoint,
        method.as_str(),
        &rest,
        &headers,
    )
    .await
    {
        Ok(v) => v,
        Err(resp) => return with_response_time(started, resp),
    };

    if let Err(resp) = enforce_data_api_pilot_principals(&resolved.project, jwt.as_ref()) {
        return with_response_time(started, resp);
    }

    let mut query_obj = Map::new();
    for (k, v) in &query {
        query_obj.insert(k.clone(), Value::String(v.clone()));
    }
    for (k, v) in &resolved.path_params {
        query_obj.insert(k.clone(), Value::String(v.clone()));
    }

    let body_json = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice::<Value>(&body).unwrap_or_else(|_| {
            Value::String(String::from_utf8_lossy(&body).into_owned())
        })
    };

    let mut header_map = Map::new();
    for (k, v) in headers.iter() {
        if let Ok(s) = v.to_str() {
            header_map.insert(k.as_str().to_string(), Value::String(s.to_string()));
        }
    }

    let input = json!({
        "kind": "api",
        "apiProjectId": project_id(&resolved.project),
        "apiSlug": json_str(&resolved.project, "slug"),
        "method": method.as_str(),
        "path": rest,
        "headers": header_map,
        "query": query_obj,
        "params": resolved.path_params,
        "body": body_json,
        "jwt": jwt,
    });

    match state
        .app
        .run_workflow_and_wait(&resolved.workflow_id, input, Duration::from_secs(120))
        .await
    {
        Ok(run) => {
            if run.status == RunStatus::Failed {
                let message = run
                    .error
                    .clone()
                    .unwrap_or_else(|| "An unexpected error occurred.".into());
                error!(
                    slug = %slug,
                    method = %method,
                    path = %rest,
                    run_id = ?run.id,
                    error = %message,
                    "API endpoint run failed"
                );
                return with_response_time(
                    started,
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "message": message })),
                    )
                        .into_response(),
                );
            }

            let (status, body, extra_headers) =
                extract_respond(run.output.as_ref(), &run.node_states);
            let mut response = (StatusCode::from_u16(status).unwrap_or(StatusCode::OK), Json(body))
                .into_response();
            if let Some(hdrs) = extra_headers {
                for (k, v) in hdrs {
                    if let (Ok(name), Some(val)) = (
                        HeaderName::from_bytes(k.as_bytes()),
                        v.as_str().and_then(|s| HeaderValue::from_str(s).ok()),
                    ) {
                        response.headers_mut().insert(name, val);
                    }
                }
            }
            with_response_time(started, response)
        }
        Err(e) => {
            error!(
                slug = %slug,
                method = %method,
                path = %rest,
                error = %e,
                "API endpoint handler error"
            );
            with_response_time(
                started,
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "message": e.to_string() })),
                )
                    .into_response(),
            )
        }
    }
}
