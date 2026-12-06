use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeRegistry, NodeResult, PortDef,
};
use botflow_security::JwtAuth;
use serde_json::{json, Value};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("reqwest client")
});

fn meta(ty: &str, name: &str, description: &str) -> NodeMetadata {
    NodeMetadata {
        type_name: ty.into(),
        display_name: name.into(),
        category: "api".into(),
        description: description.into(),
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

/// Strip n8n-style `{ json, pairedItem?, binary? }` envelope so API bodies are plain row objects.
fn unwrap_item_envelope(item: &Value) -> Value {
    let Some(obj) = item.as_object() else {
        return item.clone();
    };
    if !obj.contains_key("json") || !obj.get("json").map(|v| v.is_object()).unwrap_or(false) {
        return item.clone();
    }
    let envelope_only = obj.contains_key("pairedItem")
        || obj.contains_key("binary")
        || obj
            .keys()
            .all(|k| matches!(k.as_str(), "json" | "pairedItem" | "binary"));
    if !envelope_only {
        return item.clone();
    }
    obj.get("json").cloned().unwrap_or_else(|| item.clone())
}

fn unwrap_items_for_response(items: &[Value]) -> Vec<Value> {
    items.iter().map(unwrap_item_envelope).collect()
}

pub struct WebhookRespondNode;
#[async_trait]
impl NodeExecutor for WebhookRespondNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "webhookRespond",
            "Respond to Webhook",
            "Send an HTTP response back to a webhook caller",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let status = ctx
            .node
            .parameters
            .get("statusCode")
            .and_then(|v| v.as_u64())
            .unwrap_or(200);
        let body = ctx
            .node
            .parameters
            .get("body")
            .cloned()
            .unwrap_or(json!({ "ok": true }));
        Ok(NodeResult::single(vec![json!({
            "respond": true,
            "statusCode": status,
            "body": body,
            "items": ctx.input_items,
        })]))
    }
}

pub struct ApiRespondNode;
#[async_trait]
impl NodeExecutor for ApiRespondNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "apiRespond",
            "Respond to API",
            "Return a response for an API endpoint request",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let status = ctx
            .node
            .parameters
            .get("statusCode")
            .and_then(|v| v.as_u64())
            .unwrap_or(200);
        let mode = ctx
            .node
            .parameters
            .get("responseData")
            .and_then(|v| v.as_str())
            .unwrap_or("firstEntryJson");
        let body = ctx
            .node
            .parameters
            .get("body")
            .cloned()
            .unwrap_or_else(|| match mode {
                "allEntries" => Value::Array(unwrap_items_for_response(&ctx.input_items)),
                _ => ctx
                    .input_items
                    .first()
                    .map(unwrap_item_envelope)
                    .unwrap_or_else(|| json!({})),
            });
        // Always emit `status` (alongside legacy `statusCode`) and `body`.
        Ok(NodeResult::single(vec![json!({
            "respond": true,
            "status": status,
            "statusCode": status,
            "body": body,
        })]))
    }
}

pub struct GraphqlNode;
#[async_trait]
impl NodeExecutor for GraphqlNode {
    fn metadata(&self) -> NodeMetadata {
        meta("graphql", "GraphQL", "Run a GraphQL query or mutation")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let url = ctx
            .node
            .parameters
            .get("url")
            .or_else(|| ctx.node.parameters.get("endpoint"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("url required".into()))?;
        let query = ctx
            .node
            .parameters
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("{ __typename }");
        let variables = ctx
            .node
            .parameters
            .get("variables")
            .cloned()
            .unwrap_or(json!({}));
        let mut req = HTTP
            .post(url)
            .json(&json!({ "query": query, "variables": variables }));
        if let Ok(token) = std::env::var("GRAPHQL_TOKEN") {
            req = req.bearer_auth(token);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        let body: serde_json::Value = resp.json().await.map_err(|e| NodeError::msg(e.to_string()))?;
        Ok(NodeResult::single(vec![body]))
    }
}

pub struct JwtNode;
#[async_trait]
impl NodeExecutor for JwtNode {
    fn metadata(&self) -> NodeMetadata {
        meta("jwt", "JWT", "Sign or verify JSON Web Tokens")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("sign");
        let secret = ctx
            .node
            .parameters
            .get("secret")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| std::env::var("BOTFLOW_JWT_SECRET").ok())
            .unwrap_or_else(|| "botflow-dev-jwt-secret".into());
        let auth = JwtAuth::new(&secret, 24);
        match op {
            "verify" => {
                let token = ctx
                    .node
                    .parameters
                    .get("token")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| NodeError::Config("token required".into()))?;
                let claims = auth
                    .verify(token)
                    .map_err(|e| NodeError::msg(e.to_string()))?;
                Ok(NodeResult::single(vec![json!({
                    "sub": claims.sub,
                    "role": claims.role,
                    "exp": claims.exp,
                })]))
            }
            _ => {
                let sub = ctx
                    .node
                    .parameters
                    .get("sub")
                    .and_then(|v| v.as_str())
                    .unwrap_or("botflow");
                let role = ctx
                    .node
                    .parameters
                    .get("role")
                    .and_then(|v| v.as_str())
                    .unwrap_or("user");
                let token = auth
                    .issue(sub, role)
                    .map_err(|e| NodeError::msg(e.to_string()))?;
                Ok(NodeResult::single(vec![json!({ "token": token })]))
            }
        }
    }
}

pub struct RssReadNode;
#[async_trait]
impl NodeExecutor for RssReadNode {
    fn metadata(&self) -> NodeMetadata {
        meta("rssRead", "RSS Read", "Fetch and read an RSS or Atom feed")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let url = ctx
            .node
            .parameters
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("url required".into()))?;
        let text = HTTP
            .get(url)
            .send()
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?
            .text()
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        Ok(NodeResult::single(vec![json!({ "feedXml": text })]))
    }
}

fn cred_str(cred: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = cred.get(*k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
    }
    None
}

fn file_root() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("BOTFLOW_FILE_ROOT").unwrap_or_else(|_| ".".into()))
}

pub struct FormNode;
#[async_trait]
impl NodeExecutor for FormNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "form",
            "Form",
            "n8n Form — next page or form ending after On form submission",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("page");

        // Pass through n8n-shaped items (json + binary) and merge page field defaults.
        let mut out_items = Vec::new();
        for item in &ctx.input_items {
            let mut json_obj = serde_json::Map::new();
            let mut binary = item.get("binary").cloned();

            let source_json = item
                .get("json")
                .cloned()
                .unwrap_or_else(|| item.clone());
            if let Value::Object(m) = source_json {
                for (k, v) in m {
                    json_obj.insert(k, v);
                }
            }
            if let Some(Value::Object(form)) = item.get("form") {
                for (k, v) in form {
                    json_obj.insert(k.clone(), v.clone());
                }
            }
            // Legacy flat values/fields
            if let Some(Value::Object(vals)) = ctx.node.parameters.get("values") {
                for (k, v) in vals {
                    json_obj.insert(k.clone(), v.clone());
                }
            }

            if op == "page" {
                json_obj.insert("formPage".into(), json!("next"));
                let page_title = ctx
                    .node
                    .parameters
                    .get("formTitle")
                    .or_else(|| {
                        ctx.node
                            .parameters
                            .get("options")
                            .and_then(|o| o.get("formTitle"))
                    })
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !page_title.is_empty() {
                    json_obj.insert("formPageTitle".into(), json!(page_title));
                }
                json_obj.insert(
                    "_formPage".into(),
                    json!({
                        "operation": "page",
                        "formFields": ctx.node.parameters.get("formFields").cloned().unwrap_or(json!([])),
                        "buttonLabel": ctx.node.parameters.get("buttonLabel").cloned().unwrap_or(json!("Submit")),
                    }),
                );
            } else {
                // Form Ending / completion
                let respond_with = ctx
                    .node
                    .parameters
                    .get("respondWith")
                    .and_then(|v| v.as_str())
                    .unwrap_or("text");
                let completion = json!({
                    "operation": "completion",
                    "respondWith": respond_with,
                    "redirectUrl": ctx.node.parameters.get("redirectUrl").cloned().unwrap_or(json!("")),
                    "completionTitle": ctx.node.parameters.get("completionTitle").cloned().unwrap_or(json!("Form submitted")),
                    "completionMessage": ctx.node.parameters.get("completionMessage").cloned().unwrap_or(json!("")),
                    "responseText": ctx.node.parameters.get("responseText").cloned().unwrap_or(json!("")),
                    "inputDataFieldName": ctx.node.parameters.get("inputDataFieldName").cloned().unwrap_or(json!("data")),
                    "appendAttribution": ctx.node.parameters.get("appendAttribution").cloned().unwrap_or(json!(true)),
                });
                json_obj.insert("_formCompletion".into(), completion);
            }

            let mut wrapped = serde_json::Map::new();
            wrapped.insert("json".into(), Value::Object(json_obj));
            if let Some(b) = binary.take() {
                wrapped.insert("binary".into(), b);
            } else if let Some(b) = item.get("binary") {
                wrapped.insert("binary".into(), b.clone());
            }
            out_items.push(Value::Object(wrapped));
        }
        if out_items.is_empty() {
            out_items.push(json!({
                "json": {
                    "_formCompletion": {
                        "operation": "completion",
                        "respondWith": ctx.node.parameters.get("respondWith").cloned().unwrap_or(json!("text")),
                        "completionTitle": "Form submitted",
                        "completionMessage": "",
                        "inputDataFieldName": "data",
                    }
                }
            }));
        }
        Ok(NodeResult::single(out_items))
    }
}

pub struct FtpNode;
#[async_trait]
impl NodeExecutor for FtpNode {
    fn metadata(&self) -> NodeMetadata {
        meta("ftp", "FTP", "Upload or download files over FTP/SFTP")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("list");
        let remote = ctx
            .node
            .parameters
            .get("remotePath")
            .or_else(|| ctx.node.parameters.get("path"))
            .and_then(|v| v.as_str())
            .unwrap_or("/");
        let local = ctx
            .node
            .parameters
            .get("localPath")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let (host, port, user, pass) = if let Some(cid) = ctx
            .node
            .parameters
            .get("credentialId")
            .and_then(|v| v.as_str())
        {
            let cred = ctx
                .credentials
                .get(cid)
                .ok_or_else(|| NodeError::Config("FTP credential not found".into()))?;
            (
                cred_str(cred, &["host", "ftpHost"]).unwrap_or_else(|| "127.0.0.1".into()),
                cred.get("port")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(21) as u16,
                cred_str(cred, &["user", "username"]).unwrap_or_else(|| "anonymous".into()),
                cred_str(cred, &["password", "pass"]).unwrap_or_default(),
            )
        } else {
            (
                ctx.node
                    .parameters
                    .get("host")
                    .and_then(|v| v.as_str())
                    .unwrap_or("127.0.0.1")
                    .to_string(),
                ctx.node
                    .parameters
                    .get("port")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(21) as u16,
                ctx.node
                    .parameters
                    .get("user")
                    .and_then(|v| v.as_str())
                    .unwrap_or("anonymous")
                    .to_string(),
                ctx.node
                    .parameters
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            )
        };

        let op = op.to_string();
        let remote = remote.to_string();
        let local = local.to_string();
        let root = file_root();
        tokio::task::spawn_blocking(move || -> Result<NodeResult, String> {
            use suppaftp::FtpStream;
            let addr = format!("{host}:{port}");
            let mut ftp = FtpStream::connect(&addr).map_err(|e| format!("FTP connect: {e}"))?;
            ftp.login(&user, &pass)
                .map_err(|e| format!("FTP login: {e}"))?;
            match op.as_str() {
                "download" => {
                    let cursor = ftp
                        .retr_as_buffer(&remote)
                        .map_err(|e| format!("FTP download: {e}"))?;
                    let bytes = cursor.into_inner();
                    if !local.is_empty() {
                        let dest = root.join(&local);
                        if let Some(parent) = dest.parent() {
                            std::fs::create_dir_all(parent).ok();
                        }
                        std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
                    }
                    let b64 = base64::Engine::encode(
                        &base64::engine::general_purpose::STANDARD,
                        &bytes,
                    );
                    Ok::<NodeResult, String>(NodeResult::single(vec![json!({
                        "operation": "download",
                        "remotePath": remote,
                        "localPath": local,
                        "binary": {
                            "data": b64,
                            "mimeType": "application/octet-stream",
                            "fileName": remote.rsplit('/').next().unwrap_or("file"),
                        }
                    })]))
                }
                "upload" => {
                    if local.is_empty() {
                        return Err("localPath required for upload".to_string());
                    }
                    let src = root.join(&local);
                    let data = std::fs::read(&src).map_err(|e| e.to_string())?;
                    let mut cursor = std::io::Cursor::new(data);
                    ftp.put_file(&remote, &mut cursor)
                        .map_err(|e| format!("FTP upload: {e}"))?;
                    Ok(NodeResult::single(vec![json!({
                        "operation": "upload",
                        "remotePath": remote,
                        "localPath": local,
                        "ok": true,
                    })]))
                }
                _ => {
                    let list = ftp
                        .list(Some(&remote))
                        .map_err(|e| format!("FTP list: {e}"))?;
                    Ok(NodeResult::single(
                        list.into_iter()
                            .map(|line| json!({ "entry": line }))
                            .collect(),
                    ))
                }
            }
        })
        .await
        .map_err(|e| NodeError::msg(e.to_string()))?
        .map_err(NodeError::msg)
    }
}

pub struct SshNode;
#[async_trait]
impl NodeExecutor for SshNode {
    fn metadata(&self) -> NodeMetadata {
        meta("ssh", "SSH", "Run a command on a remote host over SSH")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let command = ctx
            .node
            .parameters
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("command is required".into()))?;
        let (host, port, user) = if let Some(cid) = ctx
            .node
            .parameters
            .get("credentialId")
            .and_then(|v| v.as_str())
        {
            let cred = ctx
                .credentials
                .get(cid)
                .ok_or_else(|| NodeError::Config("SSH credential not found".into()))?;
            (
                cred_str(cred, &["host", "sshHost"]).unwrap_or_else(|| "127.0.0.1".into()),
                cred.get("port")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(22),
                cred_str(cred, &["user", "username"]).unwrap_or_else(|| "root".into()),
            )
        } else {
            (
                ctx.node
                    .parameters
                    .get("host")
                    .and_then(|v| v.as_str())
                    .unwrap_or("127.0.0.1")
                    .to_string(),
                ctx.node
                    .parameters
                    .get("port")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(22),
                ctx.node
                    .parameters
                    .get("user")
                    .and_then(|v| v.as_str())
                    .unwrap_or("root")
                    .to_string(),
            )
        };
        let target = format!("{user}@{host}");
        let mut cmd = tokio::process::Command::new("ssh");
        cmd.args([
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-p",
            &port.to_string(),
            &target,
            command,
        ]);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .await
            .map_err(|e| NodeError::msg(format!("ssh spawn failed: {e}")))?;
        Ok(NodeResult::single(vec![json!({
            "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr),
            "code": output.status.code(),
            "host": host,
        })]))
    }
}

pub struct GitNode;
#[async_trait]
impl NodeExecutor for GitNode {
    fn metadata(&self) -> NodeMetadata {
        meta("git", "Git", "Run Git operations on a repository")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("status");
        let repo = ctx
            .node
            .parameters
            .get("path")
            .or_else(|| ctx.node.parameters.get("repoPath"))
            .and_then(|v| v.as_str())
            .unwrap_or(".");
        let cwd = file_root().join(repo);
        let args: Vec<String> = match op {
            "clone" => {
                let url = ctx
                    .node
                    .parameters
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| NodeError::Config("url required for clone".into()))?;
                vec!["clone".into(), url.into(), cwd.to_string_lossy().into()]
            }
            "pull" => vec!["pull".into()],
            "push" => vec!["push".into()],
            "commit" => {
                let msg = ctx
                    .node
                    .parameters
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("botflow commit");
                vec!["commit".into(), "-am".into(), msg.into()]
            }
            _ => vec!["status".into(), "--porcelain".into()],
        };
        let mut cmd = tokio::process::Command::new("git");
        if op != "clone" {
            cmd.current_dir(&cwd);
        }
        cmd.args(&args);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .await
            .map_err(|e| NodeError::msg(format!("git failed: {e}")))?;
        Ok(NodeResult::single(vec![json!({
            "operation": op,
            "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr),
            "code": output.status.code(),
            "path": cwd.to_string_lossy(),
        })]))
    }
}

pub struct LdapNode;
#[async_trait]
impl NodeExecutor for LdapNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "ldap",
            "LDAP",
            "Search or update directory entries via LDAP",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let filter = ctx
            .node
            .parameters
            .get("filter")
            .and_then(|v| v.as_str())
            .unwrap_or("(objectClass=*)")
            .to_string();
        let base = ctx
            .node
            .parameters
            .get("baseDn")
            .or_else(|| ctx.node.parameters.get("base"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let (url, bind_dn, password) = if let Some(cid) = ctx
            .node
            .parameters
            .get("credentialId")
            .and_then(|v| v.as_str())
        {
            let cred = ctx
                .credentials
                .get(cid)
                .ok_or_else(|| NodeError::Config("LDAP credential not found".into()))?;
            (
                cred_str(cred, &["url", "host", "ldapUrl"]).unwrap_or_else(|| "ldap://127.0.0.1:389".into()),
                cred_str(cred, &["bindDn", "username", "user"]).unwrap_or_default(),
                cred_str(cred, &["password", "pass"]).unwrap_or_default(),
            )
        } else {
            (
                ctx.node
                    .parameters
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ldap://127.0.0.1:389")
                    .to_string(),
                ctx.node
                    .parameters
                    .get("bindDn")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                ctx.node
                    .parameters
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            )
        };

        let result = tokio::task::spawn_blocking(move || {
            use ldap3::{Scope, SearchEntry};
            let mut ldap = ldap3::LdapConn::new(&url).map_err(|e| e.to_string())?;
            if !bind_dn.is_empty() {
                ldap.simple_bind(&bind_dn, &password)
                    .map_err(|e| e.to_string())?
                    .success()
                    .map_err(|e| e.to_string())?;
            }
            let (rs, _res) = ldap
                .search(&base, Scope::Subtree, &filter, vec!["*"])
                .map_err(|e| e.to_string())?
                .success()
                .map_err(|e| e.to_string())?;
            let mut items = Vec::new();
            for entry in rs {
                let se = SearchEntry::construct(entry);
                items.push(json!({
                    "dn": se.dn,
                    "attrs": se.attrs,
                }));
            }
            Ok::<_, String>(items)
        })
        .await
        .map_err(|e| NodeError::msg(e.to_string()))?
        .map_err(NodeError::msg)?;

        Ok(NodeResult::single(result))
    }
}

pub fn register(registry: &mut NodeRegistry) {
    registry.register(Arc::new(WebhookRespondNode));
    registry.register(Arc::new(ApiRespondNode));
    registry.register(Arc::new(GraphqlNode));
    registry.register(Arc::new(JwtNode));
    registry.register(Arc::new(RssReadNode));
    registry.register(Arc::new(FormNode));
    registry.register(Arc::new(FtpNode));
    registry.register(Arc::new(SshNode));
    registry.register(Arc::new(GitNode));
    registry.register(Arc::new(LdapNode));
}
