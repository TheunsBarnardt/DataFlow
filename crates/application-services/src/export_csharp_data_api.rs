//! Export Data-Api-shaped API projects as a standalone, runnable ASP.NET Core Web API zip.
//!
//! Parity target (Flow public surface):
//!   `apiEndpoint` → `accessFilter` → `mssqlStoredProc` → optional `popiaScrub` → `apiRespond`
//! served under `/apis/{slug}/…` with HS256 JWT (project secret), pilot allow-list,
//! branch ACL, TVP procs, and POPIA key scrubbing.

use botflow_workflow_model::{WorkflowDoc, WorkflowNode};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;
use zip::ZipWriter;

const EXPECTED_PIPELINE: &str =
    "apiEndpoint → accessFilter → mssqlStoredProc → [popiaScrub] → apiRespond";

#[derive(Debug, Clone)]
pub struct ExportSummary {
    pub slug: String,
    pub project_name: String,
    pub exported: usize,
    pub skipped: usize,
    pub zip_bytes: Vec<u8>,
    pub report_markdown: String,
}

#[derive(Debug, Clone)]
struct ProjectSettings {
    principal_paths: Vec<String>,
    pilot_principals: Vec<String>,
    denied_substrings: Vec<String>,
    allowed_keys: Vec<String>,
    auth_mode: String,
    auth_scheme: String,
    sql_server: String,
    sql_database: String,
}

#[derive(Debug, Clone)]
struct TvpParam {
    name: String,
    type_name: String,
    columns: Vec<String>,
    #[allow(dead_code)]
    rows_source: ParamSource,
}

#[derive(Debug, Clone)]
enum ParamSource {
    Branches,
    Principal,
    Route(String),
    Query {
        name: String,
        default_int: Option<i64>,
    },
    Body {
        name: String,
        default_int: Option<i64>,
    },
    LiteralNull,
    LiteralInt(i64),
    LiteralString(String),
    Unresolved(String),
}

#[derive(Debug, Clone)]
struct ExportedEndpoint {
    name: String,
    method: String,
    path: String,
    tag: String,
    summary: String,
    procedure: String,
    scalar_params: Vec<(String, ParamSource)>,
    tvp_params: Vec<TvpParam>,
    denied_substrings: Vec<String>,
    allowed_keys: Vec<String>,
    scrub: bool,
    pilot_principals: Vec<String>,
    principal_paths: Vec<String>,
    warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct SkippedEndpoint {
    name: String,
    reason: String,
}

/// Build a standalone ASP.NET Core Web API zip for Data-Api-shaped workflows.
pub fn export_data_api_csharp_zip(
    project: &Value,
    workflows: &[WorkflowDoc],
) -> Result<ExportSummary, String> {
    let slug = project
        .get("slug")
        .and_then(|v| v.as_str())
        .unwrap_or("data-api")
        .to_string();
    let project_name = project
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("Data Api")
        .to_string();
    let mut settings = extract_project_settings(project);

    let mut exported = Vec::new();
    let mut skipped = Vec::new();

    for wf in workflows {
        match extract_endpoint(wf, &settings) {
            Ok(ep) => exported.push(ep),
            Err(reason) => skipped.push(SkippedEndpoint {
                name: wf.name.clone(),
                reason,
            }),
        }
    }

    if exported.is_empty() {
        return Err(format!(
            "No Data-Api-shaped endpoints to export. Expected pipeline: {EXPECTED_PIPELINE}. Skipped {} workflow(s).",
            skipped.len()
        ));
    }

    // Union governance lists from nodes (node values win when present).
    let mut pilots: BTreeSet<String> = settings.pilot_principals.iter().cloned().collect();
    let mut paths: Vec<String> = settings.principal_paths.clone();
    let mut denied: BTreeSet<String> = settings.denied_substrings.iter().cloned().collect();
    let mut allowed: BTreeSet<String> = settings.allowed_keys.iter().cloned().collect();
    for ep in &exported {
        for p in &ep.pilot_principals {
            pilots.insert(p.clone());
        }
        if !ep.principal_paths.is_empty() {
            paths = ep.principal_paths.clone();
        }
        for d in &ep.denied_substrings {
            denied.insert(d.clone());
        }
        for a in &ep.allowed_keys {
            allowed.insert(a.clone());
        }
    }
    settings.pilot_principals = pilots.into_iter().collect();
    settings.principal_paths = paths;
    settings.denied_substrings = denied.into_iter().collect();
    settings.allowed_keys = allowed.into_iter().collect();

    let ns = csharp_namespace(&slug);
    let root = format!("{ns}.Api");
    let report = build_report(&project_name, &slug, &exported, &skipped);
    let files = generate_files(&root, &ns, &project_name, &slug, &settings, &exported, &report);
    let zip_bytes = write_zip(&files).map_err(|e| e.to_string())?;

    Ok(ExportSummary {
        slug,
        project_name,
        exported: exported.len(),
        skipped: skipped.len(),
        zip_bytes,
        report_markdown: report,
    })
}

fn extract_project_settings(project: &Value) -> ProjectSettings {
    let data_api = project
        .get("dataApi")
        .or_else(|| project.pointer("/enhancements/dataApi"))
        .cloned()
        .unwrap_or(Value::Null);

    let auth = project.get("auth").cloned().unwrap_or(Value::Null);
    let auth_mode = auth
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("jwt")
        .to_string();
    let auth_scheme = auth
        .get("schemeName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    ProjectSettings {
        principal_paths: string_list(
            data_api.get("principalPaths"),
            &[
                "/jwt/upn",
                "/jwt/botflow/email",
                "/jwt/botflow/username",
                "/jwt/botflow/displayUsername",
                "/jwt/preferred_username",
                "/jwt/unique_name",
                "/jwt/nameid",
                "/jwt/sub",
                "/jwt/botflow/sub",
                "/principal",
                "/username",
            ],
        ),
        pilot_principals: string_list(data_api.get("pilotPrincipals"), &[]),
        denied_substrings: string_list(
            data_api.get("deniedSubstrings"),
            &[
                "identity",
                "passport",
                "crmnumber",
                "counterpart",
                "sourceaccount",
                "email",
                "mobile",
                "phone",
                "address",
                "password",
                "sarstax",
                "taxnumber",
                "registrationnumber",
                "idnumber",
                "uniquenumber",
            ],
        ),
        allowed_keys: string_list(data_api.get("allowedKeys"), &[]),
        auth_mode,
        auth_scheme,
        sql_server: data_api
            .get("server")
            .and_then(|v| v.as_str())
            .unwrap_or("YOUR_SQL_HOST")
            .to_string(),
        sql_database: data_api
            .get("database")
            .and_then(|v| v.as_str())
            .unwrap_or("Otto1890_DataApi")
            .to_string(),
    }
}

fn string_list(v: Option<&Value>, defaults: &[&str]) -> Vec<String> {
    match v {
        Some(Value::Array(a)) if !a.is_empty() => a
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        _ => defaults.iter().map(|s| (*s).to_string()).collect(),
    }
}

fn extract_endpoint(
    wf: &WorkflowDoc,
    project_settings: &ProjectSettings,
) -> Result<ExportedEndpoint, String> {
    let chain = linear_main_chain(wf)?;
    let types: Vec<&str> = chain.iter().map(|n| n.node_type.as_str()).collect();

    let (has_scrub, ok) = match types.as_slice() {
        ["apiEndpoint", "accessFilter", "mssqlStoredProc", "popiaScrub", "apiRespond"] => {
            (true, true)
        }
        ["apiEndpoint", "accessFilter", "mssqlStoredProc", "apiRespond"] => (false, true),
        _ => (false, false),
    };
    if !ok {
        return Err(format!(
            "unsupported graph [{}]; need {EXPECTED_PIPELINE}",
            types.join(" → ")
        ));
    }

    let trigger = &chain[0];
    let access = &chain[1];
    let proc_node = &chain[2];
    let scrub_node = if has_scrub { Some(&chain[3]) } else { None };

    let mode = access
        .parameters
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("principalBranches");
    if mode != "principalBranches" {
        return Err(format!(
            "accessFilter mode '{mode}' not supported (need principalBranches)"
        ));
    }

    let method = trigger
        .parameters
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_uppercase();
    let path = trigger
        .parameters
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches('/')
        .to_string();
    if path.is_empty() {
        return Err("apiEndpoint missing path".into());
    }

    let procedure = proc_node
        .parameters
        .get("procedure")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if procedure.is_empty() {
        return Err("mssqlStoredProc missing procedure".into());
    }

    let mut warnings = Vec::new();
    let scalar_raw = proc_node
        .parameters
        .get("parameters")
        .cloned()
        .unwrap_or(json!({}));
    let mut scalar_params = Vec::new();
    if let Some(obj) = scalar_raw.as_object() {
        for (name, expr) in obj {
            let src = parse_param_source(expr);
            if let ParamSource::Unresolved(ref e) = src {
                warnings.push(format!("scalar param {name}: unresolved expression `{e}`"));
            }
            scalar_params.push((name.clone(), src));
        }
    }

    let mut tvp_params = Vec::new();
    if let Some(tables) = proc_node
        .parameters
        .get("tableParameters")
        .and_then(|v| v.as_object())
    {
        for (name, spec) in tables {
            let type_name = spec
                .get("typeName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if type_name.is_empty() {
                return Err(format!("tableParameters.{name} missing typeName"));
            }
            let columns: Vec<String> = spec
                .get("columns")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|c| c.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if columns.is_empty() {
                return Err(format!("tableParameters.{name} missing columns"));
            }
            let rows_source = parse_param_source(spec.get("rows").unwrap_or(&Value::Null));
            if let ParamSource::Unresolved(ref e) = rows_source {
                warnings.push(format!("TVP {name}.rows: unresolved expression `{e}`"));
            }
            tvp_params.push(TvpParam {
                name: name.clone(),
                type_name,
                columns,
                rows_source,
            });
        }
    }

    let (denied, allowed) = if let Some(scrub) = scrub_node {
        let denied = match scrub.parameters.get("deniedSubstrings") {
            Some(Value::Array(a)) if !a.is_empty() => {
                string_list(Some(&Value::Array(a.clone())), &[])
            }
            _ => project_settings.denied_substrings.clone(),
        };
        let allowed = match scrub.parameters.get("allowedKeys") {
            Some(Value::Array(a)) if !a.is_empty() => {
                string_list(Some(&Value::Array(a.clone())), &[])
            }
            _ => project_settings.allowed_keys.clone(),
        };
        (denied, allowed)
    } else {
        (Vec::new(), Vec::new())
    };

    let access_pilots = match access.parameters.get("pilotPrincipals") {
        Some(Value::Array(a)) if !a.is_empty() => string_list(Some(&Value::Array(a.clone())), &[]),
        _ => project_settings.pilot_principals.clone(),
    };
    let access_paths = match access.parameters.get("principalPaths") {
        Some(Value::Array(a)) if !a.is_empty() => string_list(Some(&Value::Array(a.clone())), &[]),
        _ => project_settings.principal_paths.clone(),
    };

    Ok(ExportedEndpoint {
        name: wf.name.clone(),
        method,
        path,
        tag: trigger
            .parameters
            .get("tag")
            .and_then(|v| v.as_str())
            .unwrap_or("default")
            .to_string(),
        summary: trigger
            .parameters
            .get("summary")
            .and_then(|v| v.as_str())
            .unwrap_or(&wf.name)
            .to_string(),
        procedure,
        scalar_params,
        tvp_params,
        denied_substrings: denied,
        allowed_keys: allowed,
        scrub: has_scrub,
        pilot_principals: access_pilots,
        principal_paths: access_paths,
        warnings,
    })
}

fn linear_main_chain(wf: &WorkflowDoc) -> Result<Vec<&WorkflowNode>, String> {
    let by_id: HashMap<&str, &WorkflowNode> =
        wf.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut outgoing: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in &wf.edges {
        outgoing
            .entry(e.source.as_str())
            .or_default()
            .push(e.target.as_str());
    }

    let start = wf
        .nodes
        .iter()
        .find(|n| n.node_type == "apiEndpoint")
        .ok_or_else(|| "missing apiEndpoint trigger".to_string())?;

    let mut chain = Vec::new();
    let mut cur = start.id.as_str();
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(cur.to_string()) {
            return Err("cycle in workflow graph".into());
        }
        let node = by_id
            .get(cur)
            .copied()
            .ok_or_else(|| format!("missing node {cur}"))?;
        chain.push(node);
        let nexts = outgoing.get(cur).cloned().unwrap_or_default();
        if nexts.is_empty() {
            break;
        }
        if nexts.len() > 1 {
            return Err(format!(
                "branching graph at {} ({} outgoing); only linear pipelines export",
                node.name,
                nexts.len()
            ));
        }
        cur = nexts[0];
    }
    Ok(chain)
}

fn parse_param_source(expr: &Value) -> ParamSource {
    match expr {
        Value::Null => ParamSource::LiteralNull,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                ParamSource::LiteralInt(i)
            } else {
                ParamSource::Unresolved(n.to_string())
            }
        }
        Value::Bool(b) => ParamSource::LiteralString(b.to_string()),
        Value::String(s) => parse_expression(s),
        other => ParamSource::Unresolved(other.to_string()),
    }
}

fn parse_expression(raw: &str) -> ParamSource {
    let s = raw.trim();
    let inner = if let Some(rest) = s.strip_prefix("={{") {
        rest.trim()
            .strip_suffix("}}")
            .unwrap_or(rest)
            .trim()
            .to_string()
    } else if s.starts_with("{{") && s.ends_with("}}") {
        s.trim_start_matches('{')
            .trim_end_matches('}')
            .trim()
            .to_string()
    } else if !s.contains('$') {
        return ParamSource::LiteralString(s.to_string());
    } else {
        s.to_string()
    };

    // Keep spaces only for readability of || parts; strip inside tokens.
    let parts: Vec<&str> = inner.split("||").map(|p| p.trim()).collect();
    let mut default_int: Option<i64> = None;
    for part in parts.iter().rev() {
        let compact = part.replace(' ', "");
        if let Ok(i) = compact.parse::<i64>() {
            default_int = Some(i);
            continue;
        }
        if (compact.starts_with('"') && compact.ends_with('"'))
            || (compact.starts_with('\'') && compact.ends_with('\''))
        {
            continue;
        }
    }

    for part in &parts {
        let p = part.replace(' ', "");
        if p == "$json.branches" || p == "$json.allowedBranches" {
            return ParamSource::Branches;
        }
        if p == "$json.email" || p == "$json.principal" || p == "$json.principalId" {
            return ParamSource::Principal;
        }
        if let Some(rest) = p.strip_prefix("$json.params.") {
            return ParamSource::Route(rest.to_string());
        }
        if let Some(rest) = p.strip_prefix("$json.query.") {
            return ParamSource::Query {
                name: rest.to_string(),
                default_int,
            };
        }
        if let Some(rest) = p.strip_prefix("$json.body.") {
            return ParamSource::Body {
                name: rest.to_string(),
                default_int,
            };
        }
        if let Some(rest) = p.strip_prefix("$json.") {
            if matches!(
                rest,
                "clientRef" | "securityKey" | "securityFilter" | "shareType"
            ) {
                return ParamSource::Route(rest.to_string());
            }
        }
    }

    ParamSource::Unresolved(raw.to_string())
}

fn csharp_namespace(slug: &str) -> String {
    let mut parts = Vec::new();
    let mut cur = String::new();
    for ch in slug.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    if parts.is_empty() {
        return "ExportedDataApi".into();
    }
    parts
        .into_iter()
        .map(|p| {
            let mut c = p.chars();
            match c.next() {
                Some(f) => format!("{}{}", f.to_ascii_uppercase(), c.as_str()),
                None => String::new(),
            }
        })
        .collect::<String>()
}

fn csharp_ident(s: &str) -> String {
    let mut out = String::new();
    let mut cap = true;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            if cap {
                out.push(ch.to_ascii_uppercase());
                cap = false;
            } else {
                out.push(ch);
            }
        } else {
            cap = true;
        }
    }
    if out.is_empty() {
        "Item".into()
    } else if out.chars().next().unwrap().is_ascii_digit() {
        format!("P{out}")
    } else {
        out
    }
}

fn csharp_camel(s: &str) -> String {
    let pascal = csharp_ident(s);
    let mut c = pascal.chars();
    match c.next() {
        Some(f) => format!("{}{}", f.to_ascii_lowercase(), c.as_str()),
        None => "value".into(),
    }
}

fn escape_cs_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn extract_route_params(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in path.split('/') {
        if let Some(inner) = part.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            out.push(inner.to_string());
        }
    }
    out
}

fn build_report(
    project_name: &str,
    slug: &str,
    exported: &[ExportedEndpoint],
    skipped: &[SkippedEndpoint],
) -> String {
    let mut md = String::new();
    md.push_str(&format!("# Export report — {project_name}\n\n"));
    md.push_str(&format!("Slug: `{slug}`\n\n"));
    md.push_str(&format!(
        "Exported **{}** endpoint(s); skipped **{}**.\n\n",
        exported.len(),
        skipped.len()
    ));
    md.push_str("## Exported\n\n");
    for ep in exported {
        md.push_str(&format!(
            "- `{} /apis/{}/{}` → `{}` ({})\n",
            ep.method, slug, ep.path, ep.procedure, ep.name
        ));
        for w in &ep.warnings {
            md.push_str(&format!("  - warning: {w}\n"));
        }
    }
    if !skipped.is_empty() {
        md.push_str("\n## Skipped\n\n");
        for s in skipped {
            md.push_str(&format!("- **{}**: {}\n", s.name, s.reason));
        }
    }
    md.push_str("\n## Runtime parity\n\n");
    md.push_str("- Routes under `/apis/{slug}/…` (same as Flow public API)\n");
    md.push_str("- HS256 JWT (set `DataApi:JwtSecret` to the Flow project JWT secret)\n");
    md.push_str("- Pilot allow-list, branch ACL, stored-proc + TVP, POPIA scrub\n");
    md.push_str("- SQL credentials are **not** exported — set `ConnectionStrings:DataApi`\n");
    md.push_str("- MCP is not included (HTTP + Swagger only)\n");
    md
}

fn generate_files(
    root: &str,
    ns: &str,
    project_name: &str,
    slug: &str,
    settings: &ProjectSettings,
    endpoints: &[ExportedEndpoint],
    report: &str,
) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(format!("{root}/{ns}.Api.csproj"), csproj(ns));
    files.insert(
        format!("{root}/appsettings.json"),
        appsettings_json(settings, slug),
    );
    files.insert(
        format!("{root}/appsettings.Development.json"),
        "{\n  \"Logging\": { \"LogLevel\": { \"Default\": \"Debug\", \"Microsoft.AspNetCore\": \"Information\" } }\n}\n".into(),
    );
    files.insert(
        format!("{root}/Properties/launchSettings.json"),
        launch_settings(ns),
    );
    files.insert(format!("{root}/Program.cs"), program_cs(ns, settings));
    files.insert(
        format!("{root}/Options/DataApiOptions.cs"),
        options_cs(ns),
    );
    files.insert(
        format!("{root}/Security/PrincipalResolver.cs"),
        principal_resolver_cs(ns),
    );
    files.insert(
        format!("{root}/Security/PilotPrincipalFilter.cs"),
        pilot_filter_cs(ns),
    );
    files.insert(
        format!("{root}/Security/BranchAccessService.cs"),
        branch_access_cs(ns),
    );
    files.insert(
        format!("{root}/Security/ApiKeyAuthHandler.cs"),
        api_key_auth_cs(ns),
    );
    files.insert(format!("{root}/Data/SqlProcExecutor.cs"), sql_proc_cs(ns));
    files.insert(format!("{root}/Privacy/PopiaScrubber.cs"), popia_cs(ns));
    files.insert(
        format!("{root}/Services/DataApiPipeline.cs"),
        pipeline_cs(ns),
    );
    files.insert(
        format!("{root}/Controllers/DataApiController.cs"),
        controller_cs(ns, slug, endpoints),
    );
    files.insert(
        format!("{root}/Controllers/DevTokenController.cs"),
        dev_token_cs(ns),
    );
    files.insert(
        format!("{root}/Models/RequestModels.cs"),
        request_models_cs(ns, endpoints),
    );
    files.insert(format!("{root}/EXPORT_REPORT.md"), report.to_string());
    files.insert(
        format!("{root}/README.md"),
        readme_md(project_name, slug, ns, endpoints.len()),
    );
    files
}

fn csproj(ns: &str) -> String {
    format!(
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <Nullable>enable</Nullable>
    <ImplicitUsings>enable</ImplicitUsings>
    <RootNamespace>{ns}.Api</RootNamespace>
    <AssemblyName>{ns}.Api</AssemblyName>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.AspNetCore.Authentication.JwtBearer" Version="10.0.0" />
    <PackageReference Include="Microsoft.Data.SqlClient" Version="6.1.1" />
    <PackageReference Include="Swashbuckle.AspNetCore" Version="9.0.6" />
    <PackageReference Include="System.IdentityModel.Tokens.Jwt" Version="8.14.0" />
  </ItemGroup>
</Project>
"#
    )
}

fn launch_settings(ns: &str) -> String {
    format!(
        r#"{{
  "profiles": {{
    "{ns}.Api": {{
      "commandName": "Project",
      "dotnetRunMessages": true,
      "launchBrowser": true,
      "launchUrl": "swagger",
      "applicationUrl": "http://localhost:5088",
      "environmentVariables": {{
        "ASPNETCORE_ENVIRONMENT": "Development"
      }}
    }}
  }}
}}
"#
    )
}

fn appsettings_json(settings: &ProjectSettings, slug: &str) -> String {
    let use_api_key = settings.auth_scheme.eq_ignore_ascii_case("ApiKey")
        || settings.auth_mode.eq_ignore_ascii_case("apiKey");
    let server = escape_json_str(&settings.sql_server);
    let database = escape_json_str(&settings.sql_database);
    serde_json::to_string_pretty(&json!({
        "Logging": { "LogLevel": { "Default": "Information", "Microsoft.AspNetCore": "Warning" } },
        "AllowedHosts": "*",
        "ConnectionStrings": {
            "DataApi": format!(
                "Server={server};Database={database};User Id=ai_executor;Password=CHANGE_ME;TrustServerCertificate=True;Encrypt=True"
            )
        },
        "DataApi": {
            "Slug": slug,
            "PilotPrincipals": settings.pilot_principals,
            "PrincipalPaths": settings.principal_paths,
            "DeniedSubstrings": settings.denied_substrings,
            "AllowedKeys": settings.allowed_keys,
            "AuthMode": if use_api_key { "ApiKey" } else { "Jwt" },
            "ApiKeyHeader": "X-Api-Key",
            "ApiKey": "",
            "JwtSecret": "CHANGE_ME_MATCH_FLOW_PROJECT_JWT_SECRET",
            "EnableDevTokenEndpoint": true
        }
    }))
    .unwrap_or_else(|_| "{}".into())
        + "\n"
}

fn escape_json_str(s: &str) -> String {
    s.to_string()
}

fn options_cs(ns: &str) -> String {
    format!(
        r#"namespace {ns}.Api.Options;

public sealed class DataApiOptions
{{
    public string Slug {{ get; set; }} = "data-api";
    public List<string> PilotPrincipals {{ get; set; }} = new();
    public List<string> PrincipalPaths {{ get; set; }} = new();
    public List<string> DeniedSubstrings {{ get; set; }} = new();
    public List<string> AllowedKeys {{ get; set; }} = new();
    public string AuthMode {{ get; set; }} = "Jwt";
    public string ApiKeyHeader {{ get; set; }} = "X-Api-Key";
    public string ApiKey {{ get; set; }} = "";
    /// <summary>HS256 secret — must match the Flow API project auth.jwtSecret.</summary>
    public string JwtSecret {{ get; set; }} = "";
    public bool EnableDevTokenEndpoint {{ get; set; }} = true;
}}
"#
    )
}

fn program_cs(ns: &str, settings: &ProjectSettings) -> String {
    let use_api_key = settings.auth_scheme.eq_ignore_ascii_case("ApiKey")
        || settings.auth_mode.eq_ignore_ascii_case("apiKey");
    format!(
        r#"using System.Text;
using {ns}.Api.Data;
using {ns}.Api.Options;
using {ns}.Api.Privacy;
using {ns}.Api.Security;
using {ns}.Api.Services;
using Microsoft.AspNetCore.Authentication.JwtBearer;
using Microsoft.IdentityModel.Tokens;
using Microsoft.OpenApi.Models;

var builder = WebApplication.CreateBuilder(args);

builder.Services.Configure<DataApiOptions>(builder.Configuration.GetSection("DataApi"));
builder.Services.AddSingleton<PrincipalResolver>();
builder.Services.AddSingleton<PopiaScrubber>();
builder.Services.AddScoped<BranchAccessService>();
builder.Services.AddScoped<SqlProcExecutor>();
builder.Services.AddScoped<DataApiPipeline>();
builder.Services.AddScoped<PilotPrincipalFilter>();
builder.Services.AddControllers();
builder.Services.AddEndpointsApiExplorer();
builder.Services.AddSwaggerGen(c =>
{{
    c.SwaggerDoc("v1", new OpenApiInfo
    {{
        Title = "{ns} (Flow export)",
        Version = "v1",
        Description = "Standalone Data Api exported from Otto1890 Flow — branch ACL + POPIA + stored procs."
    }});
    c.AddSecurityDefinition("Bearer", new OpenApiSecurityScheme
    {{
        Description = "HS256 JWT (same secret as Flow project auth.jwtSecret). Example: Bearer eyJhbGciOiJIUzI1NiIs…",
        Name = "Authorization",
        In = ParameterLocation.Header,
        Type = SecuritySchemeType.Http,
        Scheme = "bearer",
        BearerFormat = "JWT"
    }});
    c.AddSecurityRequirement(new OpenApiSecurityRequirement
    {{
        {{
            new OpenApiSecurityScheme
            {{
                Reference = new OpenApiReference {{ Type = ReferenceType.SecurityScheme, Id = "Bearer" }}
            }},
            Array.Empty<string>()
        }}
    }});
}});

var authMode = builder.Configuration["DataApi:AuthMode"] ?? "{auth}";
if (string.Equals(authMode, "ApiKey", StringComparison.OrdinalIgnoreCase))
{{
    builder.Services.AddAuthentication("ApiKey")
        .AddScheme<Microsoft.AspNetCore.Authentication.AuthenticationSchemeOptions, ApiKeyAuthHandler>("ApiKey", _ => {{ }});
}}
else
{{
    var secret = builder.Configuration["DataApi:JwtSecret"]
        ?? "CHANGE_ME_MATCH_FLOW_PROJECT_JWT_SECRET";
    var key = new SymmetricSecurityKey(Encoding.UTF8.GetBytes(secret));
    builder.Services.AddAuthentication(JwtBearerDefaults.AuthenticationScheme)
        .AddJwtBearer(options =>
        {{
            options.TokenValidationParameters = new TokenValidationParameters
            {{
                ValidateIssuer = false,
                ValidateAudience = false,
                ValidateIssuerSigningKey = true,
                IssuerSigningKey = key,
                ValidateLifetime = false,
                NameClaimType = "sub",
                RoleClaimType = "role"
            }};
        }});
}}
builder.Services.AddAuthorization();

var app = builder.Build();
app.UseSwagger();
app.UseSwaggerUI();
app.UseAuthentication();
app.UseAuthorization();
app.MapControllers();
app.Run();
"#,
        ns = ns,
        auth = if use_api_key { "ApiKey" } else { "Jwt" },
    )
}

fn principal_resolver_cs(ns: &str) -> String {
    format!(
        r#"using System.Security.Claims;
using {ns}.Api.Options;
using Microsoft.Extensions.Options;

namespace {ns}.Api.Security;

/// Resolves caller principal the same way Flow accessFilter does (claim / path order).
public sealed class PrincipalResolver
{{
    private readonly DataApiOptions _options;

    public PrincipalResolver(IOptions<DataApiOptions> options) => _options = options.Value;

    public string? Resolve(ClaimsPrincipal user, HttpRequest request)
    {{
        var bag = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var claim in user.Claims)
        {{
            if (!string.IsNullOrWhiteSpace(claim.Value))
                bag[claim.Type] = claim.Value.Trim();
        }}

        void Put(string key, string? value)
        {{
            if (!string.IsNullOrWhiteSpace(value))
                bag[key] = value.Trim();
        }}

        Put("upn", user.FindFirst("upn")?.Value ?? user.FindFirst(ClaimTypes.Upn)?.Value);
        Put("preferred_username", user.FindFirst("preferred_username")?.Value);
        Put("unique_name", user.FindFirst("unique_name")?.Value);
        Put("email", user.FindFirst(ClaimTypes.Email)?.Value ?? user.FindFirst("email")?.Value);
        Put("nameid", user.FindFirst("nameid")?.Value ?? user.FindFirst(ClaimTypes.NameIdentifier)?.Value);
        Put("sub", user.FindFirst("sub")?.Value ?? user.FindFirst(ClaimTypes.NameIdentifier)?.Value);
        Put("username", user.FindFirst("username")?.Value ?? user.Identity?.Name);
        Put("displayUsername", user.FindFirst("displayUsername")?.Value);
        // botflow.* envelope keys flattened
        Put("botflow/email", bag.GetValueOrDefault("email"));
        Put("botflow/username", bag.GetValueOrDefault("username"));
        Put("botflow/displayUsername", bag.GetValueOrDefault("displayUsername"));
        Put("botflow/sub", bag.GetValueOrDefault("sub"));

        foreach (var path in _options.PrincipalPaths)
        {{
            var key = path.Trim().TrimStart('/');
            // /jwt/upn → upn ; /jwt/botflow/username → botflow/username then username
            if (key.StartsWith("jwt/", StringComparison.OrdinalIgnoreCase))
                key = key["jwt/".Length..];
            if (bag.TryGetValue(key, out var v) && !string.IsNullOrWhiteSpace(v))
                return v;
            var leaf = key.Contains('/') ? key[(key.LastIndexOf('/') + 1)..] : key;
            if (bag.TryGetValue(leaf, out v) && !string.IsNullOrWhiteSpace(v))
                return v;
        }}

        if (!string.IsNullOrWhiteSpace(user.Identity?.Name))
            return user.Identity!.Name!.Trim();

        if (request.Headers.TryGetValue("X-Principal", out var hdr) && !string.IsNullOrWhiteSpace(hdr))
            return hdr.ToString().Trim();

        return null;
    }}
}}
"#
    )
}

fn api_key_auth_cs(ns: &str) -> String {
    format!(
        r#"using System.Security.Claims;
using System.Text.Encodings.Web;
using {ns}.Api.Options;
using Microsoft.AspNetCore.Authentication;
using Microsoft.Extensions.Options;

namespace {ns}.Api.Security;

public sealed class ApiKeyAuthHandler : AuthenticationHandler<AuthenticationSchemeOptions>
{{
    private readonly DataApiOptions _options;

    public ApiKeyAuthHandler(
        IOptionsMonitor<AuthenticationSchemeOptions> options,
        ILoggerFactory logger,
        UrlEncoder encoder,
        IOptions<DataApiOptions> dataApiOptions)
        : base(options, logger, encoder)
    {{
        _options = dataApiOptions.Value;
    }}

    protected override Task<AuthenticateResult> HandleAuthenticateAsync()
    {{
        var header = string.IsNullOrWhiteSpace(_options.ApiKeyHeader) ? "X-Api-Key" : _options.ApiKeyHeader;
        if (!Request.Headers.TryGetValue(header, out var key) || string.IsNullOrWhiteSpace(key))
            return Task.FromResult(AuthenticateResult.Fail("Missing API key"));

        if (string.IsNullOrEmpty(_options.ApiKey) ||
            !string.Equals(_options.ApiKey, key.ToString(), StringComparison.Ordinal))
            return Task.FromResult(AuthenticateResult.Fail("Invalid API key"));

        var identity = new ClaimsIdentity(new[]
        {{
            new Claim(ClaimTypes.Name, "api-key"),
            new Claim("sub", "api-key"),
        }}, "ApiKey");
        var ticket = new AuthenticationTicket(new ClaimsPrincipal(identity), "ApiKey");
        return Task.FromResult(AuthenticateResult.Success(ticket));
    }}
}}
"#
    )
}

fn pilot_filter_cs(ns: &str) -> String {
    format!(
        r#"using {ns}.Api.Options;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.Mvc.Filters;
using Microsoft.Extensions.Options;

namespace {ns}.Api.Security;

/// Fail closed when PilotPrincipals is non-empty and caller is not listed (Flow accessFilter).
public sealed class PilotPrincipalFilter : IAsyncActionFilter
{{
    private readonly DataApiOptions _options;
    private readonly PrincipalResolver _resolver;

    public PilotPrincipalFilter(IOptions<DataApiOptions> options, PrincipalResolver resolver)
    {{
        _options = options.Value;
        _resolver = resolver;
    }}

    public async Task OnActionExecutionAsync(ActionExecutingContext context, ActionExecutionDelegate next)
    {{
        var pilots = _options.PilotPrincipals;
        if (pilots is {{ Count: > 0 }})
        {{
            var principal = _resolver.Resolve(context.HttpContext.User, context.HttpContext.Request);
            if (string.IsNullOrWhiteSpace(principal) ||
                !pilots.Any(p => string.Equals(p, principal, StringComparison.OrdinalIgnoreCase)))
            {{
                context.Result = new ObjectResult(new {{ error = "forbidden: principal not in pilotPrincipals allow-list" }})
                {{ StatusCode = StatusCodes.Status403Forbidden }};
                return;
            }}
        }}
        await next();
    }}
}}
"#
    )
}

fn branch_access_cs(ns: &str) -> String {
    format!(
        r#"using Microsoft.Data.SqlClient;

namespace {ns}.Api.Security;

public sealed class BranchAccessService
{{
    private readonly IConfiguration _config;

    public BranchAccessService(IConfiguration config) => _config = config;

    public async Task<IReadOnlyList<string>> LoadAllowedBranchesAsync(string principal, CancellationToken ct)
    {{
        var cs = _config.GetConnectionString("DataApi")
            ?? throw new InvalidOperationException("ConnectionStrings:DataApi is required");
        var safe = principal.Replace("'", "''");

        await using var conn = new SqlConnection(cs);
        await conn.OpenAsync(ct);

        var selectSql = $@"
SELECT DISTINCT BranchCode
FROM security.vw_PrincipalBranches
WHERE Email = N'{{safe}}'
   OR Partner = N'{{safe}}'
   OR Email LIKE N'%' + N'{{safe}}' + N'%'
   OR Partner LIKE N'%' + N'{{safe}}' + N'%'
ORDER BY BranchCode";

        try
        {{
            var fromView = await ReadBranchesAsync(conn, selectSql, ct);
            if (fromView.Count > 0) return fromView;
        }}
        catch
        {{
            // fall through to proc (ai_executor often has EXEC only)
        }}

        var execSql = $"EXEC ai.ListBranchesForEmail @Email=N'{{safe}}'";
        return await ReadBranchesAsync(conn, execSql, ct);
    }}

    public IReadOnlyList<string> Narrow(IReadOnlyList<string> allowed, IEnumerable<string>? requested)
    {{
        if (requested is null) return allowed.ToList();
        var req = requested.Where(s => !string.IsNullOrWhiteSpace(s)).Select(s => s.Trim()).ToList();
        if (req.Count == 0) return allowed.ToList();
        var narrowed = req
            .Where(r => allowed.Any(a => string.Equals(a, r, StringComparison.OrdinalIgnoreCase)))
            .ToList();
        if (narrowed.Count == 0 || narrowed.Count != req.Count)
            throw new UnauthorizedAccessException("forbidden: requested branches outside allow-list");
        return narrowed;
    }}

    static async Task<List<string>> ReadBranchesAsync(SqlConnection conn, string sql, CancellationToken ct)
    {{
        var list = new List<string>();
        await using var cmd = new SqlCommand(sql, conn);
        await using var reader = await cmd.ExecuteReaderAsync(ct);
        while (await reader.ReadAsync(ct))
        {{
            if (!reader.IsDBNull(0))
            {{
                var v = reader.GetValue(0)?.ToString()?.Trim();
                if (!string.IsNullOrEmpty(v)) list.Add(v);
            }}
        }}
        return list;
    }}
}}
"#
    )
}

fn sql_proc_cs(ns: &str) -> String {
    format!(
        r#"using System.Text;
using System.Text.Json;
using Microsoft.Data.SqlClient;

namespace {ns}.Api.Data;

public sealed class SqlProcExecutor
{{
    private readonly IConfiguration _config;

    public SqlProcExecutor(IConfiguration config) => _config = config;

    public async Task<JsonElement> ExecuteAsync(
        string procedure,
        IReadOnlyDictionary<string, object?> scalars,
        IReadOnlyList<TvpArgument>? tvps,
        CancellationToken ct)
    {{
        var cs = _config.GetConnectionString("DataApi")
            ?? throw new InvalidOperationException("ConnectionStrings:DataApi is required");

        await using var conn = new SqlConnection(cs);
        await conn.OpenAsync(ct);
        await using var cmd = new SqlCommand {{ Connection = conn, CommandTimeout = 120 }};

        var execArgs = new List<string>();
        foreach (var (name, value) in scalars)
        {{
            var p = "@" + name;
            cmd.Parameters.AddWithValue(p, value ?? DBNull.Value);
            execArgs.Add(name + "=" + p);
        }}

        if (tvps is {{ Count: > 0 }})
        {{
            var sb = new StringBuilder();
            foreach (var tvp in tvps)
            {{
                var varName = "@" + tvp.Name;
                sb.AppendLine("DECLARE " + varName + " " + tvp.TypeName + ";");
                var rowIdx = 0;
                foreach (var row in tvp.Rows)
                {{
                    var placeholders = new List<string>();
                    for (var c = 0; c < tvp.Columns.Count; c++)
                    {{
                        var pName = "@tvp_" + tvp.Name + "_" + rowIdx + "_" + c;
                        var val = c < row.Count ? row[c] : null;
                        cmd.Parameters.AddWithValue(pName, (object?)val ?? DBNull.Value);
                        placeholders.Add(pName);
                    }}
                    sb.AppendLine(
                        "INSERT INTO " + varName + " (" + string.Join(", ", tvp.Columns) +
                        ") VALUES (" + string.Join(", ", placeholders) + ");");
                    rowIdx++;
                }}
                execArgs.Add(tvp.Name + "=" + varName);
            }}
            sb.Append("EXEC " + procedure);
            if (execArgs.Count > 0)
                sb.Append(' ').Append(string.Join(", ", execArgs));
            sb.Append(';');
            cmd.CommandText = sb.ToString();
        }}
        else
        {{
            cmd.CommandText = execArgs.Count == 0
                ? "EXEC " + procedure
                : "EXEC " + procedure + " " + string.Join(", ", execArgs);
        }}

        await using var reader = await cmd.ExecuteReaderAsync(ct);
        var rows = new List<Dictionary<string, object?>>();
        do
        {{
            while (await reader.ReadAsync(ct))
            {{
                var row = new Dictionary<string, object?>(StringComparer.OrdinalIgnoreCase);
                for (var i = 0; i < reader.FieldCount; i++)
                    row[reader.GetName(i)] = reader.IsDBNull(i) ? null : Coerce(reader.GetValue(i));
                rows.Add(row);
            }}
        }} while (await reader.NextResultAsync(ct));

        // Match Flow apiRespond firstEntryJson when a single row is returned.
        object payload = rows.Count == 1 ? rows[0] : rows;
        var json = JsonSerializer.Serialize(payload);
        using var doc = JsonDocument.Parse(json);
        return doc.RootElement.Clone();
    }}

    static object? Coerce(object value) => value switch
    {{
        DateTime dt => dt,
        DateTimeOffset dto => dto,
        byte[] bytes => Convert.ToBase64String(bytes),
        _ => value
    }};
}}

public sealed class TvpArgument
{{
    public required string Name {{ get; init; }}
    public required string TypeName {{ get; init; }}
    public required IReadOnlyList<string> Columns {{ get; init; }}
    public required IReadOnlyList<IReadOnlyList<object?>> Rows {{ get; init; }}
}}
"#
    )
}

fn popia_cs(ns: &str) -> String {
    format!(
        r#"using System.Text.Json;
using System.Text.Json.Nodes;
using {ns}.Api.Options;
using Microsoft.Extensions.Options;

namespace {ns}.Api.Privacy;

/// Flow popiaScrub parity: fold keys (lowercase, strip underscores) then deny-substring / allowlist.
public sealed class PopiaScrubber
{{
    private readonly DataApiOptions _options;

    public PopiaScrubber(IOptions<DataApiOptions> options) => _options = options.Value;

    public JsonElement Scrub(JsonElement input, IReadOnlyList<string>? denied = null, IReadOnlyList<string>? allowed = null)
    {{
        var deniedList = denied ?? (IReadOnlyList<string>)_options.DeniedSubstrings;
        var allowedList = allowed ?? (IReadOnlyList<string>)_options.AllowedKeys;
        var node = JsonNode.Parse(input.GetRawText());
        var scrubbed = ScrubNode(node, deniedList, allowedList);
        using var doc = JsonDocument.Parse(scrubbed?.ToJsonString() ?? "null");
        return doc.RootElement.Clone();
    }}

    static JsonNode? ScrubNode(JsonNode? node, IReadOnlyList<string> denied, IReadOnlyList<string> allowed)
    {{
        if (node is JsonObject obj)
        {{
            foreach (var key in obj.Select(kv => kv.Key).ToList())
            {{
                if (!IsAllowed(key, allowed, denied))
                {{
                    obj.Remove(key);
                    continue;
                }}
                obj[key] = ScrubNode(obj[key], denied, allowed);
            }}
            return obj;
        }}
        if (node is JsonArray arr)
        {{
            for (var i = 0; i < arr.Count; i++)
                arr[i] = ScrubNode(arr[i], denied, allowed);
            return arr;
        }}
        return node;
    }}

    static bool IsAllowed(string key, IReadOnlyList<string> allowed, IReadOnlyList<string> denied)
    {{
        if (IsDenied(key, denied)) return false;
        if (allowed.Count == 0) return true;
        var folded = Fold(key);
        return allowed.Any(a => Fold(a) == folded);
    }}

    static bool IsDenied(string key, IReadOnlyList<string> denied)
    {{
        if (denied.Count == 0) return false;
        var folded = Fold(key);
        return denied.Any(d =>
        {{
            var needle = Fold(d);
            return needle.Length > 0 && folded.Contains(needle, StringComparison.Ordinal);
        }});
    }}

    static string Fold(string key) => key.ToLowerInvariant().Replace("_", "", StringComparison.Ordinal);
}}
"#
    )
}

fn pipeline_cs(ns: &str) -> String {
    format!(
        r#"using System.Text.Json;
using {ns}.Api.Data;
using {ns}.Api.Privacy;
using {ns}.Api.Security;
using Microsoft.AspNetCore.Mvc;

namespace {ns}.Api.Services;

/// Shared Flow pipeline: principal → branches → proc(+TVP) → optional POPIA scrub.
public sealed class DataApiPipeline
{{
    private readonly PrincipalResolver _principals;
    private readonly BranchAccessService _branches;
    private readonly SqlProcExecutor _sql;
    private readonly PopiaScrubber _scrubber;

    public DataApiPipeline(
        PrincipalResolver principals,
        BranchAccessService branches,
        SqlProcExecutor sql,
        PopiaScrubber scrubber)
    {{
        _principals = principals;
        _branches = branches;
        _sql = sql;
        _scrubber = scrubber;
    }}

    public async Task<IActionResult> ExecuteAsync(
        HttpContext http,
        string procedure,
        IReadOnlyDictionary<string, object?> scalars,
        bool useBranchTvp,
        string? tvpName,
        string? tvpTypeName,
        IReadOnlyList<string>? tvpColumns,
        IEnumerable<string>? requestedBranches,
        bool scrub,
        IReadOnlyList<string>? denied,
        IReadOnlyList<string>? allowed,
        CancellationToken ct)
    {{
        var principal = _principals.Resolve(http.User, http.Request);
        if (string.IsNullOrWhiteSpace(principal))
            return new ObjectResult(new {{ error = "accessFilter: could not resolve principal from identity / principalPaths" }})
            {{ StatusCode = StatusCodes.Status403Forbidden }};

        var allowedBranches = await _branches.LoadAllowedBranchesAsync(principal, ct);
        if (allowedBranches.Count == 0)
            return new ObjectResult(new {{ error = $"forbidden: no branches allowed for principal '{{principal}}'" }})
            {{ StatusCode = StatusCodes.Status403Forbidden }};

        IReadOnlyList<string> branches;
        try {{ branches = _branches.Narrow(allowedBranches, requestedBranches); }}
        catch (UnauthorizedAccessException ex)
        {{
            return new ObjectResult(new {{ error = ex.Message }}) {{ StatusCode = StatusCodes.Status403Forbidden }};
        }}

        var scalarMap = new Dictionary<string, object?>(scalars, StringComparer.OrdinalIgnoreCase);
        // Common Flow bindings
        if (!scalarMap.ContainsKey("Email"))
            scalarMap["Email"] = principal;
        // Replace sentinel values
        foreach (var key in scalarMap.Keys.ToList())
        {{
            if (scalarMap[key] is string s && s == "__PRINCIPAL__")
                scalarMap[key] = principal;
        }}

        List<TvpArgument>? tvps = null;
        if (useBranchTvp)
        {{
            tvps = new List<TvpArgument>
            {{
                new()
                {{
                    Name = tvpName ?? "Branches",
                    TypeName = tvpTypeName ?? "ai.BranchList",
                    Columns = tvpColumns ?? new[] {{ "BranchCode" }},
                    Rows = branches.Select(br => (IReadOnlyList<object?>)new object?[] {{ br }}).ToList()
                }}
            }};
        }}

        JsonElement result;
        try
        {{
            result = await _sql.ExecuteAsync(procedure, scalarMap, tvps, ct);
        }}
        catch (Exception ex)
        {{
            return new ObjectResult(new {{ error = ex.Message }}) {{ StatusCode = StatusCodes.Status500InternalServerError }};
        }}

        if (scrub)
            result = _scrubber.Scrub(result, denied, allowed);

        return new OkObjectResult(JsonSerializer.Deserialize<object>(result.GetRawText()));
    }}
}}
"#
    )
}

fn request_models_cs(ns: &str, endpoints: &[ExportedEndpoint]) -> String {
    let mut models = String::new();
    let mut seen = BTreeSet::new();

    for ep in endpoints {
        let body_fields: Vec<_> = ep
            .scalar_params
            .iter()
            .filter_map(|(_, src)| match src {
                ParamSource::Body { name, default_int } => Some((name.clone(), *default_int)),
                _ => None,
            })
            .collect();
        // Also allow branches narrowing on POST bodies
        let needs_body = ep.method == "POST"
            || ep.method == "PUT"
            || ep.method == "PATCH"
            || !body_fields.is_empty();
        if !needs_body {
            continue;
        }
        let model_name = format!("{}Request", csharp_ident(&ep.name));
        if !seen.insert(model_name.clone()) {
            continue;
        }
        let mut props = String::new();
        props.push_str("    public List<string>? Branches { get; set; }\n");
        let mut added = BTreeSet::from(["Branches".to_string()]);
        for (name, def) in &body_fields {
            let prop = csharp_ident(name);
            if !added.insert(prop.clone()) {
                continue;
            }
            if def.is_some() || matches!(name.as_str(), "page" | "pageSize") {
                props.push_str(&format!("    public int? {prop} {{ get; set; }}\n"));
            } else {
                props.push_str(&format!("    public string? {prop} {{ get; set; }}\n"));
            }
        }
        // Common extras
        for extra in ["Query", "Ticker", "Isin", "ShareType"] {
            if !added.contains(extra) {
                // only add if referenced
                let lower = extra.to_ascii_lowercase();
                if body_fields.iter().any(|(n, _)| n.eq_ignore_ascii_case(extra) || n == &lower)
                {
                    // already handled
                }
            }
        }
        models.push_str(&format!(
            "\npublic sealed class {model_name}\n{{\n{props}}}\n"
        ));
    }

    // Always include a generic body for branch narrowing
    if !seen.contains("DataApiBranchBody") {
        models.push_str(
            "\npublic sealed class DataApiBranchBody\n{\n    public List<string>? Branches { get; set; }\n}\n",
        );
    }

    format!("namespace {ns}.Api.Models;\n{models}")
}

fn controller_cs(ns: &str, slug: &str, endpoints: &[ExportedEndpoint]) -> String {
    let mut actions = String::new();
    let mut used_names: BTreeSet<String> = BTreeSet::new();

    for ep in endpoints {
        let mut action = csharp_ident(&ep.name);
        if !used_names.insert(action.clone()) {
            action = format!(
                "{}{}",
                action,
                csharp_ident(&ep.path.replace(['/', '{', '}'], "_"))
            );
            used_names.insert(action.clone());
        }

        let route = ep.path.trim_start_matches('/');
        let http_attr = match ep.method.as_str() {
            "POST" => "HttpPost",
            "PUT" => "HttpPut",
            "PATCH" => "HttpPatch",
            "DELETE" => "HttpDelete",
            _ => "HttpGet",
        };

        let route_params = extract_route_params(&ep.path);
        let (sig, body_model, query_params) = action_signature(ep, &route_params);

        let mut scalar_init = String::from("        var scalars = new Dictionary<string, object?>();\n");
        for (name, src) in &ep.scalar_params {
            scalar_init.push_str(&format!(
                "        scalars[\"{}\"] = {};\n",
                name,
                csharp_value_expr(src, &route_params, body_model.as_deref())
            ));
        }

        let use_tvp = !ep.tvp_params.is_empty();
        let (tvp_name, tvp_type, tvp_cols) = if let Some(tvp) = ep.tvp_params.first() {
            let cols = tvp
                .columns
                .iter()
                .map(|c| format!("\"{}\"", escape_cs_string(c)))
                .collect::<Vec<_>>()
                .join(", ");
            (
                tvp.name.clone(),
                tvp.type_name.clone(),
                format!("new[] {{ {cols} }}"),
            )
        } else {
            (String::new(), String::new(), "null".into())
        };

        let requested = if body_model.is_some() {
            "body?.Branches"
        } else {
            "null"
        };

        let denied_arr = if ep.scrub {
            if ep.denied_substrings.is_empty() {
                "Array.Empty<string>()".into()
            } else {
                let items = ep
                    .denied_substrings
                    .iter()
                    .map(|s| format!("\"{}\"", escape_cs_string(s)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("new string[] {{ {items} }}")
            }
        } else {
            "null".into()
        };
        let allowed_arr = if ep.scrub {
            if ep.allowed_keys.is_empty() {
                "Array.Empty<string>()".into()
            } else {
                let items = ep
                    .allowed_keys
                    .iter()
                    .map(|s| format!("\"{}\"", escape_cs_string(s)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("new string[] {{ {items} }}")
            }
        } else {
            "null".into()
        };

        let query_sig: String = query_params
            .iter()
            .map(|(ty, name, def)| {
                if let Some(d) = def {
                    format!("        [FromQuery] {ty}? {name} = {d},\n")
                } else {
                    format!("        [FromQuery] {ty}? {name} = null,\n")
                }
            })
            .collect();

        actions.push_str(&format!(
            r#"
    /// <summary>{summary}</summary>
    [{http}("{route}")]
    [Tags("{tag}")]
    public Task<IActionResult> {action}(
{sig}{query}        CancellationToken ct = default)
    {{
{scalars}
        return _pipeline.ExecuteAsync(
            HttpContext,
            "{proc}",
            scalars,
            useBranchTvp: {use_tvp},
            tvpName: {tvp_name_lit},
            tvpTypeName: {tvp_type_lit},
            tvpColumns: {tvp_cols},
            requestedBranches: {requested},
            scrub: {scrub},
            denied: {denied},
            allowed: {allowed},
            ct);
    }}
"#,
            summary = escape_cs_string(&ep.summary),
            http = http_attr,
            route = route,
            tag = escape_cs_string(&ep.tag),
            action = action,
            query = query_sig,
            sig = sig,
            scalars = scalar_init,
            proc = escape_cs_string(&ep.procedure),
            use_tvp = if use_tvp { "true" } else { "false" },
            tvp_name_lit = if use_tvp {
                format!("\"{}\"", escape_cs_string(&tvp_name))
            } else {
                "null".into()
            },
            tvp_type_lit = if use_tvp {
                format!("\"{}\"", escape_cs_string(&tvp_type))
            } else {
                "null".into()
            },
            tvp_cols = tvp_cols,
            requested = requested,
            scrub = if ep.scrub { "true" } else { "false" },
            denied = denied_arr,
            allowed = allowed_arr,
        ));
    }

    format!(
        r#"using {ns}.Api.Models;
using {ns}.Api.Security;
using {ns}.Api.Services;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;

namespace {ns}.Api.Controllers;

[ApiController]
[Route("apis/{slug}")]
[Authorize]
[ServiceFilter(typeof(PilotPrincipalFilter))]
public sealed class DataApiController : ControllerBase
{{
    private readonly DataApiPipeline _pipeline;

    public DataApiController(DataApiPipeline pipeline) => _pipeline = pipeline;
{actions}}}
"#,
        ns = ns,
        slug = slug,
        actions = actions,
    )
}

fn action_signature(
    ep: &ExportedEndpoint,
    route_params: &[String],
) -> (String, Option<String>, Vec<(String, String, Option<i64>)>) {
    let mut sig = String::new();
    for rp in route_params {
        sig.push_str(&format!(
            "        [FromRoute] string {rp},\n",
            rp = csharp_camel(rp)
        ));
    }

    let mut query_fields: Vec<(String, String, Option<i64>)> = Vec::new();
    let mut seen_q = BTreeSet::new();
    let mut need_body = matches!(ep.method.as_str(), "POST" | "PUT" | "PATCH");

    for (_, src) in &ep.scalar_params {
        match src {
            ParamSource::Query { name, default_int } => {
                if seen_q.insert(name.clone()) {
                    let ty = if default_int.is_some()
                        || matches!(name.as_str(), "page" | "pageSize" | "maxAgeBusinessDays")
                    {
                        "int"
                    } else {
                        "string"
                    };
                    query_fields.push((ty.into(), csharp_camel(name), *default_int));
                }
            }
            ParamSource::Body { .. } => need_body = true,
            _ => {}
        }
    }

    let body_model = if need_body {
        let model = format!("{}Request", csharp_ident(&ep.name));
        sig.push_str(&format!("        [FromBody] {model}? body = null,\n"));
        Some(model)
    } else {
        None
    };

    (sig, body_model, query_fields)
}

fn csharp_value_expr(
    src: &ParamSource,
    route_params: &[String],
    _body_model: Option<&str>,
) -> String {
    match src {
        ParamSource::Branches => "null /* filled via TVP */".into(),
        ParamSource::Principal => "\"__PRINCIPAL__\"".into(),
        ParamSource::LiteralNull => "null".into(),
        ParamSource::LiteralInt(i) => i.to_string(),
        ParamSource::LiteralString(s) => format!("\"{}\"", escape_cs_string(s)),
        ParamSource::Route(r) => {
            let camel = csharp_camel(r);
            if route_params
                .iter()
                .any(|p| p == r || csharp_camel(p) == camel)
            {
                camel
            } else {
                format!("{camel}")
            }
        }
        ParamSource::Query { name, default_int } => {
            let camel = csharp_camel(name);
            if let Some(d) = default_int {
                format!("(object?){camel} ?? {d}")
            } else if matches!(name.as_str(), "page" | "pageSize") {
                format!("(object?){camel} ?? 1")
            } else {
                format!("(object?){camel}")
            }
        }
        ParamSource::Body { name, default_int } => {
            let prop = csharp_ident(name);
            // isin → Isin already via csharp_ident
            let prop = if name.eq_ignore_ascii_case("isin") {
                "Isin".to_string()
            } else {
                prop
            };
            if let Some(d) = default_int {
                format!("(object?)body?.{prop} ?? {d}")
            } else if matches!(name.as_str(), "page" | "pageSize") {
                format!("(object?)body?.{prop} ?? 1")
            } else {
                format!("(object?)body?.{prop}")
            }
        }
        ParamSource::Unresolved(e) => {
            format!("null /* TODO unresolved: {} */", escape_cs_string(e))
        }
    }
}

fn dev_token_cs(ns: &str) -> String {
    format!(
        r#"using System.IdentityModel.Tokens.Jwt;
using System.Security.Claims;
using System.Text;
using {ns}.Api.Options;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.Extensions.Options;
using Microsoft.IdentityModel.Tokens;

namespace {ns}.Api.Controllers;

/// Development helper to mint HS256 JWTs compatible with Flow project auth.
[ApiController]
[Route("apis/dev")]
public sealed class DevTokenController : ControllerBase
{{
    private readonly DataApiOptions _options;

    public DevTokenController(IOptions<DataApiOptions> options) => _options = options.Value;

    public sealed class MintRequest
    {{
        public string Principal {{ get; set; }} = "";
        public string? Role {{ get; set; }}
        public string? Upn {{ get; set; }}
        public string? Email {{ get; set; }}
    }}

    [HttpPost("token")]
    [AllowAnonymous]
    public IActionResult Mint([FromBody] MintRequest body)
    {{
        if (!_options.EnableDevTokenEndpoint)
            return NotFound();
        if (string.IsNullOrWhiteSpace(_options.JwtSecret) ||
            _options.JwtSecret.StartsWith("CHANGE_ME", StringComparison.OrdinalIgnoreCase))
            return BadRequest(new {{ error = "Set DataApi:JwtSecret to the Flow project jwtSecret first." }});
        if (string.IsNullOrWhiteSpace(body.Principal))
            return BadRequest(new {{ error = "principal is required" }});

        var claims = new List<Claim>
        {{
            new("sub", body.Principal),
            new("nameid", body.Principal),
            new("role", body.Role ?? "shell_user"),
        }};
        if (!string.IsNullOrWhiteSpace(body.Upn)) claims.Add(new Claim("upn", body.Upn));
        if (!string.IsNullOrWhiteSpace(body.Email)) claims.Add(new Claim("email", body.Email));
        // Prefer principal as upn when not supplied (matches EmployeeLookup / pilot lists).
        if (string.IsNullOrWhiteSpace(body.Upn))
            claims.Add(new Claim("upn", body.Principal));

        var key = new SymmetricSecurityKey(Encoding.UTF8.GetBytes(_options.JwtSecret));
        var creds = new SigningCredentials(key, SecurityAlgorithms.HmacSha256);
        var token = new JwtSecurityToken(
            claims: claims,
            expires: DateTime.UtcNow.AddHours(8),
            signingCredentials: creds);
        var jwt = new JwtSecurityTokenHandler().WriteToken(token);
        return Ok(new {{ access_token = jwt, token_type = "Bearer", expires_in = 28800 }});
    }}
}}
"#
    )
}

fn readme_md(project_name: &str, slug: &str, ns: &str, count: usize) -> String {
    format!(
        r#"# {project_name} — standalone ASP.NET Core Web API

Fully functional export of Otto1890 Flow API project `{slug}` ({count} Data-Api endpoint(s)).

Routes match Flow: **`/apis/{slug}/…`**

## 1. Configure

```bash
cd {ns}.Api
dotnet user-secrets init
dotnet user-secrets set "ConnectionStrings:DataApi" "Server=…;Database=Otto1890_DataApi;User Id=ai_executor;Password=…;TrustServerCertificate=True"
dotnet user-secrets set "DataApi:JwtSecret" "<same value as Flow project auth.jwtSecret>"
```

Or edit `appsettings.json` / `appsettings.Development.json`.

## 2. Run

```bash
dotnet run
```

Swagger: http://localhost:5088/swagger

## 3. Call an endpoint

Mint a JWT (Development only — disable with `DataApi:EnableDevTokenEndpoint=false`):

```bash
curl -s -X POST http://localhost:5088/apis/dev/token ^
  -H "Content-Type: application/json" ^
  -d "{{\"principal\":\"Rossouw.Steyn@otto1890.com\"}}"
```

Then:

```bash
curl -s http://localhost:5088/apis/{slug}/v1/branches ^
  -H "Authorization: Bearer <token>"
```

## Included Flow rules

| Flow | Standalone |
|---|---|
| Project JWT (HS256) | `DataApi:JwtSecret` |
| `pilotPrincipals` | Fail closed allow-list |
| `accessFilter` principalPaths | `PrincipalResolver` |
| Branch ACL + narrow | `BranchAccessService` |
| `mssqlStoredProc` + TVP | `SqlProcExecutor` |
| `popiaScrub` | `PopiaScrubber` (folded keys) |
| `/apis/{{slug}}/…` | Same route prefix |

## Not included

- Decrypted SQL / Flow credentials (set them locally)
- MCP Streamable HTTP (Flow remains the MCP control plane)
- Non–Data-Api-shaped workflows (see `EXPORT_REPORT.md`)
"#
    )
}

fn write_zip(files: &BTreeMap<String, String>) -> Result<Vec<u8>, std::io::Error> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (path, content) in files {
            zip.start_file(path, opts)?;
            zip.write_all(content.as_bytes())?;
        }
        zip.finish()?;
    }
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use botflow_workflow_model::{Position, WorkflowEdge, WorkflowNode};
    use serde_json::json;
    use std::io::Read;

    fn node(id: &str, ty: &str, params: Value) -> WorkflowNode {
        WorkflowNode {
            id: id.into(),
            name: ty.into(),
            node_type: ty.into(),
            position: Position { x: 0.0, y: 0.0 },
            parameters: params,
            settings: None,
        }
    }

    fn edge(id: &str, source: &str, target: &str) -> WorkflowEdge {
        WorkflowEdge {
            id: id.into(),
            source: source.into(),
            target: target.into(),
            source_handle: None,
            target_handle: None,
        }
    }

    fn sample_workflow() -> WorkflowDoc {
        WorkflowDoc {
            id: Some("w1".into()),
            name: "Search clients".into(),
            description: None,
            enabled: true,
            version: 1,
            schema_version: 1,
            nodes: vec![
                node(
                    "t",
                    "apiEndpoint",
                    json!({
                        "method": "POST",
                        "path": "v1/clients/search",
                        "tag": "Clients",
                        "summary": "Search clients"
                    }),
                ),
                node(
                    "a",
                    "accessFilter",
                    json!({
                        "mode": "principalBranches",
                        "principalPaths": ["/jwt/upn"],
                        "pilotPrincipals": ["advisor@example.com"]
                    }),
                ),
                node(
                    "p",
                    "mssqlStoredProc",
                    json!({
                        "procedure": "ai.SearchClients",
                        "parameters": {
                            "Query": "={{ $json.body.query }}",
                            "Page": "={{ $json.body.page || 1 }}",
                            "PageSize": "={{ $json.body.pageSize || 50 }}"
                        },
                        "tableParameters": {
                            "Branches": {
                                "typeName": "ai.BranchList",
                                "columns": ["BranchCode"],
                                "rows": "={{ $json.branches }}"
                            }
                        }
                    }),
                ),
                node(
                    "s",
                    "popiaScrub",
                    json!({
                        "deniedSubstrings": ["email", "mobile"],
                        "allowedKeys": []
                    }),
                ),
                node("r", "apiRespond", json!({ "statusCode": 200 })),
            ],
            edges: vec![
                edge("e1", "t", "a"),
                edge("e2", "a", "p"),
                edge("e3", "p", "s"),
                edge("e4", "s", "r"),
            ],
            tags: None,
            folder_id: None,
            time_saved_minutes: None,
            kind: Some("apiEndpoint".into()),
            api_project_id: Some("proj".into()),
            available_in_mcp: None,
            created_by: None,
            updated_by: None,
            owner_id: None,
            visibility: None,
            created_at: None,
            updated_at: None,
        }
    }

    fn holdings_workflow() -> WorkflowDoc {
        WorkflowDoc {
            id: Some("w2".into()),
            name: "Client holdings".into(),
            description: None,
            enabled: true,
            version: 1,
            schema_version: 1,
            nodes: vec![
                node(
                    "t",
                    "apiEndpoint",
                    json!({
                        "method": "GET",
                        "path": "v1/clients/{clientRef}/holdings",
                        "tag": "Holdings",
                        "summary": "Paginated holdings"
                    }),
                ),
                node(
                    "a",
                    "accessFilter",
                    json!({ "mode": "principalBranches" }),
                ),
                node(
                    "p",
                    "mssqlStoredProc",
                    json!({
                        "procedure": "ai.GetClientHoldings",
                        "parameters": {
                            "ClientRef": "={{ $json.params.clientRef || $json.clientRef }}",
                            "SecurityFilter": "={{ $json.query.securityFilter }}",
                            "Page": "={{ $json.query.page || 1 }}",
                            "PageSize": "={{ $json.query.pageSize || 250 }}"
                        },
                        "tableParameters": {
                            "Branches": {
                                "typeName": "ai.BranchList",
                                "columns": ["BranchCode"],
                                "rows": "={{ $json.branches }}"
                            }
                        }
                    }),
                ),
                node(
                    "s",
                    "popiaScrub",
                    json!({ "deniedSubstrings": ["email"], "allowedKeys": [] }),
                ),
                node("r", "apiRespond", json!({})),
            ],
            edges: vec![
                edge("e1", "t", "a"),
                edge("e2", "a", "p"),
                edge("e3", "p", "s"),
                edge("e4", "s", "r"),
            ],
            tags: None,
            folder_id: None,
            time_saved_minutes: None,
            kind: Some("apiEndpoint".into()),
            api_project_id: Some("proj".into()),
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
    fn exports_fully_functional_project_shape() {
        let project = json!({
            "name": "Otto1890 Data Api",
            "slug": "otto1890-data-api",
            "kind": "dataApi",
            "auth": { "mode": "jwt" },
            "dataApi": {
                "pilotPrincipals": ["advisor@example.com"],
                "deniedSubstrings": ["email", "mobile", "identity"],
                "principalPaths": ["/jwt/upn", "/jwt/botflow/username"],
                "server": "JNBUT-SQL04\\\\I01",
                "database": "Otto1890_DataApi"
            }
        });
        let summary =
            export_data_api_csharp_zip(&project, &[sample_workflow(), holdings_workflow()]).unwrap();
        assert_eq!(summary.exported, 2);
        assert_eq!(&summary.zip_bytes[0..2], b"PK");

        let mut zip = zip::ZipArchive::new(Cursor::new(summary.zip_bytes.clone())).unwrap();
        let mut names = Vec::new();
        for i in 0..zip.len() {
            names.push(zip.by_index(i).unwrap().name().to_string());
        }
        assert!(names.iter().any(|n| n.ends_with("Program.cs")));
        assert!(names.iter().any(|n| n.ends_with("DataApiController.cs")));
        assert!(names.iter().any(|n| n.ends_with("DataApiPipeline.cs")));
        assert!(names.iter().any(|n| n.ends_with("DevTokenController.cs")));

        let mut ctrl = String::new();
        zip.by_name("Otto1890DataApi.Api/Controllers/DataApiController.cs")
            .unwrap()
            .read_to_string(&mut ctrl)
            .unwrap();
        assert!(ctrl.contains("Route(\"apis/otto1890-data-api\")"));
        assert!(ctrl.contains("v1/clients/search"));
        assert!(ctrl.contains("ai.SearchClients"));
        assert!(ctrl.contains("v1/clients/{clientRef}/holdings"));
        assert!(ctrl.contains("ai.GetClientHoldings"));
        assert!(ctrl.contains("PilotPrincipalFilter"));
        assert!(ctrl.contains("_pipeline.ExecuteAsync"));

        let mut appsettings = String::new();
        zip.by_name("Otto1890DataApi.Api/appsettings.json")
            .unwrap()
            .read_to_string(&mut appsettings)
            .unwrap();
        assert!(appsettings.contains("Otto1890_DataApi"));
        assert!(appsettings.contains("advisor@example.com"));
        assert!(appsettings.contains("JwtSecret"));
        assert!(!appsettings.contains("18ed2065")); // never bake live secrets
    }

    #[test]
    fn skips_unsupported_graph() {
        let project = json!({
            "name": "X",
            "slug": "x",
            "auth": { "mode": "jwt" }
        });
        let bad = WorkflowDoc {
            id: Some("w2".into()),
            name: "Bad".into(),
            description: None,
            enabled: true,
            version: 1,
            schema_version: 1,
            nodes: vec![
                node("t", "apiEndpoint", json!({"method":"GET","path":"v1/x"})),
                node("m", "mssql", json!({"query":"select 1"})),
                node("r", "apiRespond", json!({})),
            ],
            edges: vec![edge("e1", "t", "m"), edge("e2", "m", "r")],
            tags: None,
            folder_id: None,
            time_saved_minutes: None,
            kind: Some("apiEndpoint".into()),
            api_project_id: Some("proj".into()),
            available_in_mcp: None,
            created_by: None,
            updated_by: None,
            owner_id: None,
            visibility: None,
            created_at: None,
            updated_at: None,
        };
        let err = export_data_api_csharp_zip(&project, &[bad]).unwrap_err();
        assert!(err.contains("No Data-Api-shaped"));
    }

    #[test]
    fn parses_common_expressions_with_defaults() {
        assert!(matches!(
            parse_expression("={{ $json.branches }}"),
            ParamSource::Branches
        ));
        assert!(matches!(
            parse_expression("={{ $json.body.query }}"),
            ParamSource::Body { name, default_int: None } if name == "query"
        ));
        assert!(matches!(
            parse_expression("={{ $json.params.clientRef || $json.clientRef }}"),
            ParamSource::Route(r) if r == "clientRef"
        ));
        assert!(matches!(
            parse_expression("={{ $json.query.page || 1 }}"),
            ParamSource::Query { name, default_int: Some(1) } if name == "page"
        ));
        assert!(matches!(
            parse_expression("={{ $json.body.pageSize || 50 }}"),
            ParamSource::Body { name, default_int: Some(50) } if name == "pageSize"
        ));
    }

    fn workflow_from_endpoint_map_row(ep: &Value, i: usize) -> WorkflowDoc {
        let method = ep.get("method").and_then(|v| v.as_str()).unwrap_or("GET");
        let path = ep.get("path").and_then(|v| v.as_str()).unwrap_or("x");
        let name = ep.get("name").and_then(|v| v.as_str()).unwrap_or("ep");
        let tag = ep.get("tag").and_then(|v| v.as_str()).unwrap_or("default");
        let summary = ep.get("summary").and_then(|v| v.as_str()).unwrap_or(name);
        let procedure = ep.get("procedure").and_then(|v| v.as_str()).unwrap_or("");
        let skip_popia = ep.get("skipPopia").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut nodes = vec![
            node(
                "t",
                "apiEndpoint",
                json!({
                    "method": method,
                    "path": path,
                    "tag": tag,
                    "summary": summary
                }),
            ),
            node(
                "a",
                "accessFilter",
                json!({
                    "mode": "principalBranches",
                    "principalPaths": ["/jwt/upn", "/jwt/botflow/username"],
                    "pilotPrincipals": []
                }),
            ),
            node(
                "p",
                "mssqlStoredProc",
                json!({
                    "procedure": procedure,
                    "parameters": ep.get("parameters").cloned().unwrap_or(json!({})),
                    "tableParameters": ep.get("tableParameters").cloned().unwrap_or(Value::Null)
                }),
            ),
        ];
        let mut edges = vec![edge("e1", "t", "a"), edge("e2", "a", "p")];
        if skip_popia {
            nodes.push(node("r", "apiRespond", json!({})));
            edges.push(edge("e3", "p", "r"));
        } else {
            nodes.push(node(
                "s",
                "popiaScrub",
                json!({
                    "deniedSubstrings": ["email", "mobile", "identity", "idnumber"],
                    "allowedKeys": []
                }),
            ));
            edges.push(edge("e3", "p", "s"));
            nodes.push(node("r", "apiRespond", json!({})));
            edges.push(edge("e4", "s", "r"));
        }
        WorkflowDoc {
            id: Some(format!("w{i}")),
            name: name.into(),
            description: None,
            enabled: true,
            version: 1,
            schema_version: 1,
            nodes,
            edges,
            tags: None,
            folder_id: None,
            time_saved_minutes: None,
            kind: Some("apiEndpoint".into()),
            api_project_id: Some("proj".into()),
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
    fn exports_full_data_api_map_unzipped_for_dotnet_build() {
        let map_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/data-api-endpoint-map.json");
        let map: Value =
            serde_json::from_str(&std::fs::read_to_string(&map_path).expect("endpoint map"))
                .expect("json");
        let eps = map.as_array().expect("array");
        let wfs: Vec<_> = eps
            .iter()
            .enumerate()
            .map(|(i, ep)| workflow_from_endpoint_map_row(ep, i))
            .collect();
        let project = json!({
            "name": "Otto1890 Data Api",
            "slug": "otto1890-data-api",
            "kind": "dataApi",
            "auth": { "mode": "jwt" },
            "dataApi": {
                "pilotPrincipals": ["Rossouw.Steyn@otto1890.com"],
                "deniedSubstrings": ["email", "mobile", "identity", "idnumber"],
                "principalPaths": ["/jwt/upn", "/jwt/botflow/username"],
                "server": "JNBUT-SQL04\\\\I01",
                "database": "Otto1890_DataApi"
            }
        });
        let summary = export_data_api_csharp_zip(&project, &wfs).unwrap();
        assert_eq!(summary.exported, eps.len());
        assert_eq!(summary.skipped, 0);

        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/csharp-export-smoke");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(summary.zip_bytes)).unwrap();
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).unwrap();
            let name = file.name().to_string();
            let dest = out.join(&name);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            let mut outfile = std::fs::File::create(&dest).unwrap();
            std::io::copy(&mut file, &mut outfile).unwrap();
        }
        assert!(out
            .join("Otto1890DataApi.Api/Otto1890DataApi.Api.csproj")
            .is_file());
    }
}
