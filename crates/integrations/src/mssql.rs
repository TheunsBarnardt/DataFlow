use async_trait::async_trait;
use bb8::{Pool, RunError};
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeResult, PortDef,
};
use serde_json::json;
use std::collections::HashMap;
use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, Row, SqlBrowser};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

/// MSSQL node — Tiberius client with pooled TCP connections (no per-query sqlcmd spawn).
pub struct MssqlNode;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(5);
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(2);
/// SQL Browser is often blocked cross-host; keep this short before sqlcmd port discovery.
const BROWSER_RESOLVE_TIMEOUT: Duration = Duration::from_millis(400);

/// Remember which transport works for a given server/db/auth so we don't
/// re-pay Tiberius TCP timeouts on every call when only sqlcmd works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransportPref {
    Unknown,
    Tiberius,
    Sqlcmd,
}

static TRANSPORT_PREF: LazyLock<Mutex<HashMap<String, TransportPref>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Cached TCP ports for `host\INSTANCE` when SQL Browser UDP is unavailable.
static INSTANCE_PORTS: LazyLock<Mutex<HashMap<String, u16>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

async fn get_transport_pref(cfg: &MssqlConfig) -> TransportPref {
    let key = pool_key(cfg);
    let map = TRANSPORT_PREF.lock().await;
    map.get(&key).copied().unwrap_or(TransportPref::Unknown)
}

async fn set_transport_pref(cfg: &MssqlConfig, pref: TransportPref) {
    let key = pool_key(cfg);
    let mut map = TRANSPORT_PREF.lock().await;
    map.insert(key, pref);
}

fn instance_key(cfg: &MssqlConfig) -> Option<String> {
    cfg.parsed
        .instance
        .as_ref()
        .map(|inst| format!("{}\\{}", cfg.parsed.host.to_ascii_lowercase(), inst.to_ascii_lowercase()))
}

fn with_direct_port(cfg: &MssqlConfig, port: u16) -> MssqlConfig {
    let mut out = cfg.clone();
    out.parsed.port = port;
    out.parsed.instance = None;
    out.server = format!("{},{}", out.parsed.host, port);
    out
}

async fn cached_instance_port(cfg: &MssqlConfig) -> Option<u16> {
    let key = instance_key(cfg)?;
    let map = INSTANCE_PORTS.lock().await;
    map.get(&key).copied()
}

async fn store_instance_port(cfg: &MssqlConfig, port: u16) {
    if let Some(key) = instance_key(cfg) {
        let mut map = INSTANCE_PORTS.lock().await;
        map.insert(key, port);
    }
}

async fn invalidate_instance_port(cfg: &MssqlConfig) {
    if let Some(key) = instance_key(cfg) {
        let mut map = INSTANCE_PORTS.lock().await;
        map.remove(&key);
    }
}

/// Ask SQL Browser (UDP 1434) for the instance TCP port. Often blocked off-box.
async fn resolve_port_via_browser(cfg: &MssqlConfig) -> Result<u16, String> {
    let Some(ref instance) = cfg.parsed.instance else {
        return Ok(cfg.parsed.port);
    };
    let mut config = build_tiberius_config(cfg, cfg.encrypt, true);
    config.instance_name(instance);
    // connect_named resolves via browser then opens TCP; we only need the resolved addr.
    match tokio::time::timeout(BROWSER_RESOLVE_TIMEOUT, TcpStream::connect_named(&config)).await
    {
        Ok(Ok(stream)) => {
            let port = stream
                .peer_addr()
                .map_err(|e| format!("peer addr after browser resolve: {e}"))?
                .port();
            drop(stream);
            Ok(port)
        }
        Ok(Err(e)) => Err(format!("SQL Browser resolve failed: {e}")),
        Err(_) => Err(format!(
            "SQL Browser resolve timed out after {}ms",
            BROWSER_RESOLVE_TIMEOUT.as_millis()
        )),
    }
}

/// One-shot sqlcmd against the named instance to read the live TCP port.
async fn resolve_port_via_sqlcmd(cfg: &MssqlConfig) -> Result<u16, String> {
    let sql = "SET NOCOUNT ON; SELECT CAST(local_tcp_port AS nvarchar(16)) FROM sys.dm_exec_connections WHERE session_id = @@SPID;";
    let stdout = run_sqlcmd(cfg, sql, &["-h", "-1", "-W"], Duration::from_secs(20)).await?;
    for line in stdout.lines() {
        let t = line.trim();
        if t.is_empty() || is_rows_affected_line(t) {
            continue;
        }
        if let Ok(port) = t.parse::<u16>() {
            if port > 0 {
                return Ok(port);
            }
        }
    }
    Err(format!(
        "sqlcmd port discovery returned no TCP port (stdout={})",
        stdout.trim()
    ))
}

/// Rewrite `host\\INSTANCE` to `host,port` so Tiberius can use pooled TCP without SQL Browser.
async fn effective_tcp_config(cfg: &MssqlConfig) -> Result<MssqlConfig, String> {
    if cfg.parsed.instance.is_none() {
        return Ok(cfg.clone());
    }

    if let Some(port) = cached_instance_port(cfg).await {
        return Ok(with_direct_port(cfg, port));
    }

    // Prefer sqlcmd discovery when Browser is blocked (common on corporate networks).
    let port = match resolve_port_via_sqlcmd(cfg).await {
        Ok(port) => {
            tracing::info!(
                server = %cfg.server,
                host = %cfg.parsed.host,
                instance = ?cfg.parsed.instance,
                port,
                "mssql resolved named instance port via sqlcmd"
            );
            port
        }
        Err(sqlcmd_err) => match resolve_port_via_browser(cfg).await {
            Ok(port) => {
                tracing::info!(
                    server = %cfg.server,
                    host = %cfg.parsed.host,
                    instance = ?cfg.parsed.instance,
                    port,
                    "mssql resolved named instance port via SQL Browser"
                );
                port
            }
            Err(browser_err) => {
                return Err(format!(
                    "named instance {} could not be resolved to a TCP port ({sqlcmd_err} | {browser_err})",
                    cfg.server
                ));
            }
        },
    };

    store_instance_port(cfg, port).await;
    Ok(with_direct_port(cfg, port))
}

#[derive(Clone)]
enum MssqlAuth {
    Windows,
    Sql { user: String, password: String },
}

#[derive(Clone)]
struct ParsedServer {
    host: String,
    port: u16,
    instance: Option<String>,
}

#[derive(Clone)]
pub(crate) struct MssqlConfig {
    server: String,
    database: String,
    auth: MssqlAuth,
    encrypt: bool,
    trust_cert: bool,
    parsed: ParsedServer,
}

/// Result of probing a Microsoft SQL credential (connection + optional DB list).
#[derive(Debug, Clone)]
pub struct MssqlTestResult {
    pub ok: bool,
    pub message: String,
    pub databases: Vec<String>,
}

type TiberiusClient = Client<Compat<TcpStream>>;

#[derive(Debug)]
struct MssqlPoolError(String);

impl std::fmt::Display for MssqlPoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MssqlPoolError {}

struct TiberiusManager {
    recipe: MssqlConfig,
}

impl bb8::ManageConnection for TiberiusManager {
    type Connection = TiberiusClient;
    type Error = MssqlPoolError;

    fn connect(&self) -> impl Future<Output = Result<Self::Connection, Self::Error>> + Send {
        let recipe = self.recipe.clone();
        async move {
            // Hard timeout inside connect so hung TCP/TLS/browser attempts release pool slots.
            match tokio::time::timeout(CONNECT_TIMEOUT, connect_with_fallbacks(&recipe)).await {
                Ok(Ok(client)) => Ok(client),
                Ok(Err(e)) => Err(MssqlPoolError(e)),
                Err(_) => Err(MssqlPoolError(format!(
                    "connect timed out after {}s to {} (host={} port={} instance={:?}). Enable TCP/IP for the instance, or set Server to host,port",
                    CONNECT_TIMEOUT.as_secs(),
                    recipe.server,
                    recipe.parsed.host,
                    recipe.parsed.port,
                    recipe.parsed.instance
                ))),
            }
        }
    }

    fn is_valid(
        &self,
        conn: &mut Self::Connection,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        async move {
            conn.simple_query("SELECT 1")
                .await
                .map_err(|e| MssqlPoolError(e.to_string()))?
                .into_row()
                .await
                .map_err(|e| MssqlPoolError(e.to_string()))?;
            Ok(())
        }
    }

    fn has_broken(&self, _conn: &mut Self::Connection) -> bool {
        false
    }
}

static POOLS: LazyLock<Mutex<HashMap<String, Pool<TiberiusManager>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn param_str(ctx: &ExecutionContext, key: &str) -> Option<String> {
    ctx.node
        .parameters
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn cred_str(cred: &serde_json::Value, key: &str) -> Option<String> {
    let raw = match cred.get(key)? {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn cred_bool(cred: &serde_json::Value, key: &str, default: bool) -> bool {
    match cred.get(key) {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => {
            let s = s.trim().to_lowercase();
            matches!(s.as_str(), "1" | "true" | "yes" | "y")
        }
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => default,
    }
}

fn parse_conn_part(cs: &str, keys: &[&str]) -> Option<String> {
    for part in cs.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if keys.iter().any(|want| k.eq_ignore_ascii_case(want)) {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn parse_conn_bool(cs: &str, keys: &[&str], default: bool) -> bool {
    parse_conn_part(cs, keys)
        .map(|v| {
            let v = v.to_lowercase();
            matches!(v.as_str(), "true" | "yes" | "sspi" | "1")
        })
        .unwrap_or(default)
}

/// Parse SSMS-style server names: `host`, `host,1433`, `host\INSTANCE`, `.\SQLEXPRESS`.
fn parse_server(server: &str) -> ParsedServer {
    let mut s = server.trim();
    if let Some(rest) = s.strip_prefix("tcp:") {
        s = rest.trim();
    }

    let mut host_part = s.to_string();
    let mut instance = None;

    if let Some((host, inst)) = s.split_once('\\') {
        host_part = host.trim().to_string();
        let inst = inst.trim();
        if !inst.is_empty() {
            instance = Some(inst.to_string());
        }
    }

    if host_part.is_empty()
        || host_part == "."
        || host_part.eq_ignore_ascii_case("(local)")
        || host_part.eq_ignore_ascii_case("local")
    {
        host_part = "localhost".into();
    }

    let mut port = 1433u16;
    if instance.is_none() {
        if let Some((host, port_str)) = host_part.rsplit_once(',') {
            if let Ok(p) = port_str.trim().parse::<u16>() {
                host_part = host.trim().to_string();
                port = p;
            }
        } else if let Some((host, port_str)) = host_part.rsplit_once(':') {
            // Avoid treating IPv6 as host:port; only plain hostname:port.
            if !host_part.starts_with('[') && host.parse::<std::net::Ipv6Addr>().is_err() {
                if let Ok(p) = port_str.trim().parse::<u16>() {
                    host_part = host.trim().to_string();
                    port = p;
                }
            }
        }
    }

    ParsedServer {
        host: host_part,
        port,
        instance,
    }
}

fn resolve_from_maps(
    parameters: &serde_json::Value,
    cred: &serde_json::Value,
    cred_id: Option<&str>,
) -> Result<MssqlConfig, String> {
    let connection_string = cred_str(cred, "connectionString").or_else(|| {
        parameters
            .get("connectionString")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    });

    let mut server = parameters
        .get("server")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| cred_str(cred, "server"))
        .or_else(|| {
            std::env::var("MSSQL_SERVER")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_default();

    let mut database = parameters
        .get("database")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| cred_str(cred, "database"))
        .or_else(|| {
            std::env::var("MSSQL_DATABASE")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "master".into());

    if server.is_empty() {
        if let Some(ref cs) = connection_string {
            if let Some(s) = parse_conn_part(
                cs,
                &[
                    "Server",
                    "Data Source",
                    "Address",
                    "Addr",
                    "Network Address",
                ],
            ) {
                server = s;
            }
            if database == "master" {
                if let Some(d) = parse_conn_part(cs, &["Database", "Initial Catalog"]) {
                    database = d;
                }
            }
        }
    }

    if server.is_empty() {
        let hint = if cred_id.is_some() {
            "open the Microsoft SQL credential and set Server name (or MSSQL_SERVER)"
        } else {
            "pick a Microsoft SQL credential, or set parameters.server / MSSQL_SERVER"
        };
        return Err(format!("mssql server not configured ({hint})"));
    }

    let auth_mode = cred_str(cred, "authentication")
        .unwrap_or_else(|| "windows".into())
        .to_lowercase();

    let auth = if auth_mode == "sql" || auth_mode == "sqlserver" {
        let user = cred_str(cred, "user")
            .or_else(|| cred_str(cred, "username"))
            .unwrap_or_default();
        let password = cred_str(cred, "password").unwrap_or_default();
        if user.is_empty() {
            return Err("mssql SQL auth requires Login (user) on the credential".into());
        }
        MssqlAuth::Sql { user, password }
    } else if auth_mode == "connectionstring" {
        let cs = connection_string.as_deref().unwrap_or("");
        let has_trusted = parse_conn_bool(cs, &["Trusted_Connection", "Integrated Security"], false);
        let user = parse_conn_part(cs, &["User Id", "UID", "User"]).unwrap_or_default();
        let password = parse_conn_part(cs, &["Password", "PWD"]).unwrap_or_default();
        if !has_trusted && !user.is_empty() {
            MssqlAuth::Sql { user, password }
        } else {
            MssqlAuth::Windows
        }
    } else if let Some(ref cs) = connection_string {
        let has_trusted = parse_conn_bool(cs, &["Trusted_Connection", "Integrated Security"], false);
        let user = parse_conn_part(cs, &["User Id", "UID", "User"]).unwrap_or_default();
        let password = parse_conn_part(cs, &["Password", "PWD"]).unwrap_or_default();
        if !has_trusted && !user.is_empty() {
            MssqlAuth::Sql { user, password }
        } else {
            MssqlAuth::Windows
        }
    } else {
        MssqlAuth::Windows
    };

    let mut encrypt = cred_bool(cred, "encrypt", true);
    let mut trust_cert = cred_bool(cred, "trustServerCertificate", true);
    if let Some(ref cs) = connection_string {
        encrypt = parse_conn_bool(cs, &["Encrypt"], encrypt);
        trust_cert = parse_conn_bool(cs, &["TrustServerCertificate"], trust_cert);
    }

    let parsed = parse_server(&server);
    Ok(MssqlConfig {
        server,
        database,
        auth,
        encrypt,
        trust_cert,
        parsed,
    })
}

pub(crate) fn resolve_config(ctx: &ExecutionContext) -> Result<MssqlConfig, NodeError> {
    let cred_id = param_str(ctx, "credentialId");
    let cred = cred_id
        .as_ref()
        .and_then(|id| ctx.credentials.get(id))
        .cloned()
        .unwrap_or(json!({}));
    resolve_from_maps(&ctx.node.parameters, &cred, cred_id.as_deref())
        .map_err(NodeError::Config)
}

fn build_tiberius_config(cfg: &MssqlConfig, encrypt: bool, with_instance: bool) -> Config {
    let mut config = Config::new();
    config.host(&cfg.parsed.host);
    config.port(cfg.parsed.port);
    if with_instance {
        if let Some(ref instance) = cfg.parsed.instance {
            config.instance_name(instance);
        }
    }
    config.database(&cfg.database);
    match &cfg.auth {
        MssqlAuth::Windows => {
            config.authentication(AuthMethod::Integrated);
        }
        MssqlAuth::Sql { user, password } => {
            config.authentication(AuthMethod::sql_server(user, password));
        }
    }
    if encrypt {
        // Required + trust_cert matches sqlcmd -C / TrustServerCertificate.
        config.encryption(EncryptionLevel::Required);
    } else {
        // Many local Express installs accept login-only / no TLS.
        config.encryption(EncryptionLevel::Off);
    }
    if cfg.trust_cert || !encrypt {
        config.trust_cert();
    }
    config
}

async fn tcp_connect(
    config: &Config,
    use_browser: bool,
) -> Result<TcpStream, tiberius::error::Error> {
    if use_browser {
        TcpStream::connect_named(config).await
    } else {
        TcpStream::connect(config.get_addr())
            .await
            .map_err(tiberius::error::Error::from)
    }
}

async fn connect_one(
    cfg: &MssqlConfig,
    encrypt: bool,
    use_browser: bool,
) -> Result<TiberiusClient, String> {
    let config = build_tiberius_config(cfg, encrypt, use_browser);
    let tcp = tcp_connect(&config, use_browser)
        .await
        .map_err(|e| format!("tcp {e}"))?;
    tcp.set_nodelay(true).map_err(|e| format!("nodelay {e}"))?;
    Client::connect(config, tcp.compat_write())
        .await
        .map_err(|e| format!("handshake {e}"))
}

/// Try configured settings, then common local-SQL fallbacks (encrypt off / no SQL Browser).
/// Callers should pass `effective_tcp_config` so named instances are already `host,port`.
async fn connect_with_fallbacks(cfg: &MssqlConfig) -> Result<TiberiusClient, String> {
    let want_browser = cfg.parsed.instance.is_some();
    let mut errors = Vec::new();

    // Keep this short — failed TCP must not dominate request latency before sqlcmd fallback.
    let attempts: &[(bool, bool, &str)] = if want_browser {
        // Last-resort path if port resolution was skipped; prefer Browser then a useless
        // default-port attempt is avoided — only Browser (+ encrypt off + Browser).
        &[
            (cfg.encrypt, true, "configured+browser"),
            (false, true, "encrypt=off+browser"),
        ]
    } else {
        &[
            (cfg.encrypt, false, "configured"),
            (false, false, "encrypt=off"),
        ]
    };

    for &(encrypt, browser, label) in attempts {
        // Per-attempt budget so we can try fallbacks inside CONNECT_TIMEOUT.
        match tokio::time::timeout(ATTEMPT_TIMEOUT, connect_one(cfg, encrypt, browser)).await {
            Ok(Ok(client)) => {
                if label != "configured" && label != "configured+browser" {
                    tracing::info!(
                        server = %cfg.server,
                        strategy = label,
                        "mssql connected via fallback"
                    );
                }
                return Ok(client);
            }
            Ok(Err(e)) => errors.push(format!("{label}: {e}")),
            Err(_) => errors.push(format!("{label}: timed out")),
        }
    }

    Err(format!(
        "all connect strategies failed for {} ({})",
        cfg.server,
        errors.join(" | ")
    ))
}

fn pool_key(cfg: &MssqlConfig) -> String {
    let auth = match &cfg.auth {
        MssqlAuth::Windows => "windows".to_string(),
        MssqlAuth::Sql { user, password } => format!("sql:{user}:{password}"),
    };
    format!(
        "{}|{}|{}|enc={}|trust={}",
        cfg.server, cfg.database, auth, cfg.encrypt, cfg.trust_cert
    )
}

async fn evict_pool(cfg: &MssqlConfig) {
    let key = pool_key(cfg);
    let mut pools = POOLS.lock().await;
    pools.remove(&key);
}

async fn get_pool(cfg: &MssqlConfig) -> Result<Pool<TiberiusManager>, String> {
    let key = pool_key(cfg);
    {
        let pools = POOLS.lock().await;
        if let Some(pool) = pools.get(&key) {
            return Ok(pool.clone());
        }
    }

    let manager = TiberiusManager {
        recipe: cfg.clone(),
    };
    // Don't wait for min connections during build — first get() creates them.
    let pool = Pool::builder()
        .max_size(8)
        .connection_timeout(CHECKOUT_TIMEOUT)
        .test_on_check_out(false)
        .build_unchecked(manager);

    let mut pools = POOLS.lock().await;
    Ok(pools.entry(key).or_insert_with(|| pool).clone())
}

async fn map_checkout_err(cfg: &MssqlConfig, err: RunError<MssqlPoolError>) -> String {
    evict_pool(cfg).await;
    match err {
        RunError::TimedOut => format!(
            "mssql checkout timed out after {}s connecting to {} (host={} port={} instance={:?}). Ensure TCP/IP is enabled; for named instances use host,port or start SQL Browser",
            CHECKOUT_TIMEOUT.as_secs(),
            cfg.server,
            cfg.parsed.host,
            cfg.parsed.port,
            cfg.parsed.instance
        ),
        RunError::User(e) => format!("mssql connect failed: {e}"),
    }
}

fn column_to_json(row: &Row, idx: usize) -> serde_json::Value {
    // Probe concrete FromSql impls. Ok(None) means SQL NULL (any matching null TDS variant).
    if let Ok(v) = row.try_get::<bool, _>(idx) {
        return match v {
            Some(x) => json!(x),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<i16, _>(idx) {
        return match v {
            Some(x) => json!(x),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<i32, _>(idx) {
        return match v {
            Some(x) => json!(x),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<i64, _>(idx) {
        return match v {
            Some(x) => json!(x),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<f32, _>(idx) {
        return match v {
            Some(x) => json!(x),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<f64, _>(idx) {
        return match v {
            Some(x) => json!(x),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<&str, _>(idx) {
        return match v {
            Some(x) => json!(x),
            None => serde_json::Value::Null,
        };
    }
    // UNIQUEIDENTIFIER — required for client_ref and similar opaque keys
    if let Ok(v) = row.try_get::<tiberius::Uuid, _>(idx) {
        return match v {
            Some(x) => json!(x.to_string()),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<chrono::NaiveDateTime, _>(idx) {
        return match v {
            Some(x) => json!(x.format("%Y-%m-%dT%H:%M:%S%.f").to_string()),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<chrono::NaiveDate, _>(idx) {
        return match v {
            Some(x) => json!(x.format("%Y-%m-%d").to_string()),
            None => serde_json::Value::Null,
        };
    }
    if let Ok(v) = row.try_get::<&[u8], _>(idx) {
        return match v {
            Some(_) => json!("[binary]"),
            None => serde_json::Value::Null,
        };
    }
    serde_json::Value::Null
}

fn row_to_json(row: &Row) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        obj.insert(col.name().to_string(), column_to_json(row, i));
    }
    serde_json::Value::Object(obj)
}

async fn run_sqlcmd(
    cfg: &MssqlConfig,
    query: &str,
    extra_args: &[&str],
    timeout: Duration,
) -> Result<String, String> {
    use std::process::Stdio;

    let mut cmd = tokio::process::Command::new("sqlcmd");
    // -b: treat SQL errors (e.g. Msg 916) as non-zero exit so we don't parse them as empty rows.
    cmd.args(["-S", &cfg.server, "-d", &cfg.database, "-C", "-b"]);
    match &cfg.auth {
        MssqlAuth::Windows => {
            cmd.arg("-E");
        }
        MssqlAuth::Sql { user, password } => {
            cmd.args(["-U", user, "-P", password]);
        }
    }
    cmd.args(["-Q", query]);
    cmd.args(extra_args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // sqlcmd is a console app — without this, Windows briefly flashes a cmd window.
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("sqlcmd failed to start: {e}"))?;
    let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Err(format!("sqlcmd failed: {e}")),
        Err(_) => {
            return Err(format!(
                "sqlcmd timed out after {}s",
                timeout.as_secs()
            ));
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let detail = if stderr.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            stderr.trim().to_string()
        };
        return Err(format!("sqlcmd exited: {detail}"));
    }
    // Defense in depth: some sqlcmd builds still exit 0 while printing Msg … to stdout.
    if stdout.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("Msg ") && t.contains("Level")
    }) {
        return Err(format!("sqlcmd sql error: {}", stdout.trim()));
    }
    Ok(stdout)
}

fn is_separator_line(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| c == '-' || c == '\t' || c == ' ')
}

fn is_rows_affected_line(line: &str) -> bool {
    let lower = line.trim().to_lowercase();
    lower.starts_with('(') && lower.contains("rows affected")
}

fn parse_tsv_rows(stdout: &str) -> Vec<serde_json::Value> {
    let mut lines = stdout.lines().filter_map(|line| {
        let t = line.trim_end();
        if t.is_empty() || is_separator_line(t) || is_rows_affected_line(t) {
            None
        } else {
            Some(t)
        }
    });
    let Some(header) = lines.next() else {
        return Vec::new();
    };
    let cols: Vec<String> = header.split('\t').map(|c| c.trim().to_string()).collect();
    if cols.is_empty() || cols.iter().all(|c| c.is_empty()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line in lines {
        let vals: Vec<&str> = line.split('\t').collect();
        let mut obj = serde_json::Map::new();
        for (i, col) in cols.iter().enumerate() {
            if col.is_empty() {
                continue;
            }
            let raw = vals.get(i).map(|s| s.trim()).unwrap_or("");
            let value = if raw.is_empty() || raw.eq_ignore_ascii_case("NULL") {
                serde_json::Value::Null
            } else if let Ok(n) = raw.parse::<i64>() {
                json!(n)
            } else if let Ok(n) = raw.parse::<f64>() {
                json!(n)
            } else if raw.eq_ignore_ascii_case("true") {
                json!(true)
            } else if raw.eq_ignore_ascii_case("false") {
                json!(false)
            } else {
                json!(raw)
            };
            obj.insert(col.clone(), value);
        }
        out.push(serde_json::Value::Object(obj));
    }
    out
}

fn parse_database_names(stdout: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in stdout.lines() {
        let name = line.trim().trim_matches(',').trim();
        if name.is_empty() {
            continue;
        }
        let lower = name.to_lowercase();
        if lower.starts_with('(') && lower.contains("rows affected") {
            continue;
        }
        if lower == "name" {
            continue;
        }
        names.push(name.to_string());
    }
    names.sort();
    names.dedup();
    names
}

async fn run_query_tiberius(cfg: &MssqlConfig, query: &str) -> Result<Vec<serde_json::Value>, String> {
    let sql = query.trim().trim_end_matches(';').trim();
    let sql = format!("SET NOCOUNT ON; {sql};");
    let pool = get_pool(cfg).await?;
    let mut client = match pool.get().await {
        Ok(c) => c,
        Err(e) => return Err(map_checkout_err(cfg, e).await),
    };
    let stream = client
        .simple_query(sql)
        .await
        .map_err(|e| format!("mssql query failed: {e}"))?;
    let results = stream
        .into_results()
        .await
        .map_err(|e| format!("mssql result failed: {e}"))?;
    for set in results {
        if !set.is_empty() {
            return Ok(set.iter().map(row_to_json).collect());
        }
    }
    Ok(Vec::new())
}

async fn run_query_sqlcmd(cfg: &MssqlConfig, query: &str) -> Result<Vec<serde_json::Value>, String> {
    let sql = query.trim().trim_end_matches(';').trim();
    let sql = format!("SET NOCOUNT ON; {sql};");
    let stdout = run_sqlcmd(cfg, &sql, &["-s", "\t", "-y", "8000"], Duration::from_secs(60)).await?;
    Ok(parse_tsv_rows(&stdout))
}

async fn run_query_tiberius_resolved(
    named_cfg: &MssqlConfig,
    query: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let tcp_cfg = effective_tcp_config(named_cfg).await?;
    match run_query_tiberius(&tcp_cfg, query).await {
        Ok(rows) => Ok(rows),
        Err(e) => {
            // Dynamic instance ports move after SQL restart — rediscover once.
            if named_cfg.parsed.instance.is_some() {
                invalidate_instance_port(named_cfg).await;
                evict_pool(&tcp_cfg).await;
                let tcp_cfg = effective_tcp_config(named_cfg).await?;
                return run_query_tiberius(&tcp_cfg, query).await;
            }
            Err(e)
        }
    }
}

/// Prefer pooled Tiberius when it works; otherwise use sqlcmd and remember that choice.
pub(crate) async fn run_query(cfg: &MssqlConfig, query: &str) -> Result<Vec<serde_json::Value>, String> {
    // Resolve named instances to host,port before transport preference so we don't
    // sticky-fallback to sqlcmd merely because SQL Browser UDP is blocked.
    let tcp_cfg = match effective_tcp_config(cfg).await {
        Ok(c) => c,
        Err(resolve_err) => {
            tracing::warn!(
                error = %resolve_err,
                server = %cfg.server,
                "mssql named-instance TCP resolve failed; using sqlcmd"
            );
            set_transport_pref(cfg, TransportPref::Sqlcmd).await;
            return run_query_sqlcmd(cfg, query).await;
        }
    };

    match get_transport_pref(&tcp_cfg).await {
        TransportPref::Sqlcmd => return run_query_sqlcmd(cfg, query).await,
        TransportPref::Tiberius => {
            return match run_query_tiberius_resolved(cfg, query).await {
                Ok(rows) => Ok(rows),
                Err(e) => {
                    set_transport_pref(&tcp_cfg, TransportPref::Unknown).await;
                    Err(e)
                }
            };
        }
        TransportPref::Unknown => {}
    }

    match run_query_tiberius_resolved(cfg, query).await {
        Ok(rows) => {
            set_transport_pref(&tcp_cfg, TransportPref::Tiberius).await;
            Ok(rows)
        }
        Err(tiberius_err) => {
            tracing::warn!(
                error = %tiberius_err,
                "mssql Tiberius unavailable; using sqlcmd for this server"
            );
            set_transport_pref(&tcp_cfg, TransportPref::Sqlcmd).await;
            run_query_sqlcmd(cfg, query)
                .await
                .map_err(|sqlcmd_err| format!("{tiberius_err} | sqlcmd fallback: {sqlcmd_err}"))
        }
    }
}

async fn run_non_query_tiberius(cfg: &MssqlConfig, sql: &str) -> Result<(), String> {
    let tcp_cfg = effective_tcp_config(cfg).await?;
    let pool = get_pool(&tcp_cfg).await?;
    let mut client = match pool.get().await {
        Ok(c) => c,
        Err(e) => return Err(map_checkout_err(&tcp_cfg, e).await),
    };
    let stream = client
        .simple_query(sql.to_string())
        .await
        .map_err(|e| format!("mssql query failed: {e}"))?;
    let _ = stream
        .into_results()
        .await
        .map_err(|e| format!("mssql result failed: {e}"))?;
    Ok(())
}

async fn run_non_query(cfg: &MssqlConfig, query: &str) -> Result<(), String> {
    let sql = query.trim().trim_end_matches(';').trim();
    let sql = format!("SET NOCOUNT ON; {sql};");

    let tcp_cfg = match effective_tcp_config(cfg).await {
        Ok(c) => c,
        Err(resolve_err) => {
            tracing::warn!(
                error = %resolve_err,
                server = %cfg.server,
                "mssql named-instance TCP resolve failed; using sqlcmd"
            );
            set_transport_pref(cfg, TransportPref::Sqlcmd).await;
            return run_sqlcmd(cfg, &sql, &[], Duration::from_secs(60))
                .await
                .map(|_| ());
        }
    };

    match get_transport_pref(&tcp_cfg).await {
        TransportPref::Sqlcmd => {
            return run_sqlcmd(cfg, &sql, &[], Duration::from_secs(60))
                .await
                .map(|_| ());
        }
        TransportPref::Tiberius => match run_non_query_tiberius(cfg, &sql).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                if cfg.parsed.instance.is_some() {
                    invalidate_instance_port(cfg).await;
                    evict_pool(&tcp_cfg).await;
                    if run_non_query_tiberius(cfg, &sql).await.is_ok() {
                        return Ok(());
                    }
                }
                set_transport_pref(&tcp_cfg, TransportPref::Unknown).await;
                return Err(e);
            }
        },
        TransportPref::Unknown => {}
    }

    match run_non_query_tiberius(cfg, &sql).await {
        Ok(()) => {
            set_transport_pref(&tcp_cfg, TransportPref::Tiberius).await;
            Ok(())
        }
        Err(tiberius_err) => {
            if cfg.parsed.instance.is_some() {
                invalidate_instance_port(cfg).await;
                evict_pool(&tcp_cfg).await;
                if run_non_query_tiberius(cfg, &sql).await.is_ok() {
                    set_transport_pref(&tcp_cfg, TransportPref::Tiberius).await;
                    return Ok(());
                }
            }
            tracing::warn!(
                error = %tiberius_err,
                "mssql Tiberius unavailable; using sqlcmd for this server"
            );
            set_transport_pref(&tcp_cfg, TransportPref::Sqlcmd).await;
            run_sqlcmd(cfg, &sql, &[], Duration::from_secs(60))
                .await
                .map(|_| ())
                .map_err(|sqlcmd_err| format!("{tiberius_err} | sqlcmd fallback: {sqlcmd_err}"))
        }
    }
}

/// Probe a Microsoft SQL credential payload (form / stored `data` object).
/// Tries Tiberius (TCP) first, then sqlcmd (shared memory / named pipes friendly).
pub async fn test_mssql_connection(data: &serde_json::Value) -> MssqlTestResult {
    let cfg = match resolve_from_maps(&json!({}), data, None) {
        Ok(c) => c,
        Err(message) => {
            return MssqlTestResult {
                ok: false,
                message,
                databases: vec![],
            };
        }
    };

    let list_cfg = MssqlConfig {
        server: cfg.server.clone(),
        database: "master".into(),
        auth: cfg.auth.clone(),
        encrypt: cfg.encrypt,
        trust_cert: cfg.trust_cert,
        parsed: cfg.parsed.clone(),
    };

    // Fast Tiberius probe — resolve named instances to host,port first.
    let tiberius_ok = matches!(
        tokio::time::timeout(CONNECT_TIMEOUT, async {
            let tcp_cfg = effective_tcp_config(&cfg).await?;
            let mut client = connect_with_fallbacks(&tcp_cfg).await?;
            let _ = client
                .simple_query("SELECT 1")
                .await
                .map_err(|e| e.to_string())?
                .into_row()
                .await
                .map_err(|e| e.to_string())?;
            Ok::<(), String>(())
        })
        .await,
        Ok(Ok(()))
    );

    // sqlcmd probe — works with local shared memory / named pipes.
    let sqlcmd_timeout = Duration::from_secs(20);
    let sqlcmd_err = match run_sqlcmd(
        &cfg,
        "SET NOCOUNT ON; SELECT 1;",
        &["-h", "-1", "-W"],
        sqlcmd_timeout,
    )
    .await
    {
        Ok(_) => None,
        Err(e) => {
            if cfg.database != "master" {
                match run_sqlcmd(
                    &list_cfg,
                    "SET NOCOUNT ON; SELECT 1;",
                    &["-h", "-1", "-W"],
                    sqlcmd_timeout,
                )
                .await
                {
                    Ok(_) => None,
                    Err(master_err) => Some(format!("{e} (master: {master_err})")),
                }
            } else {
                Some(e)
            }
        }
    };

    if sqlcmd_err.is_some() && !tiberius_ok {
        return MssqlTestResult {
            ok: false,
            message: sqlcmd_err.unwrap_or_else(|| "mssql connect failed".into()),
            databases: vec![],
        };
    }

    let databases = match run_sqlcmd(
        &list_cfg,
        "SET NOCOUNT ON; SELECT name FROM sys.databases ORDER BY name;",
        &["-h", "-1", "-W"],
        sqlcmd_timeout,
    )
    .await
    {
        Ok(stdout) => parse_database_names(&stdout),
        Err(_) => Vec::new(),
    };

    if tiberius_ok {
        set_transport_pref(&cfg, TransportPref::Tiberius).await;
    } else {
        set_transport_pref(&cfg, TransportPref::Sqlcmd).await;
    }

    let via = if tiberius_ok { "tiberius" } else { "sqlcmd" };
    MssqlTestResult {
        ok: true,
        message: format!(
            "Connected to {} / {} via {via} ({} databases visible)",
            cfg.server,
            if cfg.database.trim().is_empty() {
                "master"
            } else {
                cfg.database.as_str()
            },
            databases.len()
        ),
        databases,
    }
}

/// Format a SQL Server type the way SSMS shows it (varchar(50), nvarchar(max), decimal(18,2), …).
pub fn format_mssql_type_display(
    base_type: &str,
    max_length: i32,
    precision: u8,
    scale: u8,
) -> String {
    let t = base_type.trim().to_ascii_lowercase();
    match t.as_str() {
        "varchar" | "nvarchar" | "varbinary" | "char" | "nchar" | "binary" => {
            if max_length < 0 {
                format!("{t}(max)")
            } else if t.starts_with('n') && (t == "nvarchar" || t == "nchar") {
                // nvarchar/nchar max_length is in bytes (2 per char)
                let chars = if max_length == 0 {
                    0
                } else {
                    max_length / 2
                };
                if chars <= 0 {
                    t
                } else {
                    format!("{t}({chars})")
                }
            } else if max_length <= 0 {
                t
            } else {
                format!("{t}({max_length})")
            }
        }
        "decimal" | "numeric" => format!("{t}({precision},{scale})"),
        "datetime2" | "datetimeoffset" | "time" => {
            if scale > 0 {
                format!("{t}({scale})")
            } else {
                t
            }
        }
        "float" if precision > 0 => format!("float({precision})"),
        other => other.to_string(),
    }
}

fn sql_ident_ok(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

fn row_get<'a>(row: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    let Some(obj) = row.as_object() else {
        return None;
    };
    if let Some(v) = obj.get(key) {
        return Some(v);
    }
    let want = key.to_ascii_lowercase();
    obj.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&want))
        .map(|(_, v)| v)
}

fn row_i32(row: &serde_json::Value, key: &str) -> i32 {
    row_get(row, key)
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_f64().map(|f| f as i64))
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .unwrap_or(0) as i32
}

fn row_u8(row: &serde_json::Value, key: &str) -> u8 {
    row_i32(row, key).clamp(0, 255) as u8
}

fn row_bool(row: &serde_json::Value, key: &str) -> bool {
    match row_get(row, key) {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(serde_json::Value::String(s)) => {
            matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        }
        _ => false,
    }
}

fn row_str(row: &serde_json::Value, key: &str) -> String {
    row_get(row, key)
        .map(|v| match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Null => String::new(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

/// sqlcmd / Tiberius may return a JSON payload as a string, or already-parsed value.
#[allow(dead_code)]
fn row_json_payload(row: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    let v = row_get(row, key)?;
    match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => {
            let t = s.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("null") {
                None
            } else {
                serde_json::from_str(t).ok()
            }
        }
        other => Some(other.clone()),
    }
}

/// One `@Name type [= default] [OUTPUT] [READONLY]` clause from a CREATE PROCEDURE header.
#[derive(Debug, Clone, Default, PartialEq)]
struct ProcHeaderParam {
    name: String,
    type_raw: String,
    default: Option<String>,
    is_output: bool,
    readonly: bool,
}

/// Replace `-- …` and `/* … */` comments with a space (string / [bracket] aware).
fn strip_sql_comments(src: &str) -> String {
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\'' => {
                out.push(b'\'');
                i += 1;
                while i < b.len() {
                    out.push(b[i]);
                    if b[i] == b'\'' {
                        if i + 1 < b.len() && b[i + 1] == b'\'' {
                            out.push(b'\'');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'[' => {
                out.push(b'[');
                i += 1;
                while i < b.len() {
                    out.push(b[i]);
                    if b[i] == b']' {
                        if i + 1 < b.len() && b[i + 1] == b']' {
                            out.push(b']');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'-' if i + 1 < b.len() && b[i + 1] == b'-' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                out.push(b' ');
            }
            b'/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                let mut depth = 1;
                i += 2;
                while i < b.len() && depth > 0 {
                    if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if b[i] == b'*' && i + 1 < b.len() && b[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                out.push(b' ');
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Same-length copy of `src` (already comment-free) where every `'string'` and `[ident]`
/// byte is replaced with `_`, so structural scans never see commas / `@` / parens inside them.
fn mask_sql_literals(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = b.to_vec();
    let mut i = 0;
    while i < b.len() {
        let close = match b[i] {
            b'\'' => b'\'',
            b'[' => b']',
            _ => {
                i += 1;
                continue;
            }
        };
        out[i] = b'_';
        i += 1;
        while i < b.len() {
            let c = b[i];
            out[i] = b'_';
            i += 1;
            if c == close {
                if i < b.len() && b[i] == close {
                    out[i] = b'_';
                    i += 1;
                    continue;
                }
                break;
            }
        }
    }
    // Only ASCII bytes were written over; multi-byte chars inside literals become `_` per byte.
    out.iter().map(|&c| if c.is_ascii() { c as char } else { '_' }).collect()
}

fn is_word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'@' | b'#' | b'$')
}

/// Find `word` (upper-case) in `upper` at/after `from` on word boundaries.
fn find_word(upper: &str, word: &str, from: usize) -> Option<usize> {
    let b = upper.as_bytes();
    let w = word.as_bytes();
    let mut i = from;
    while i + w.len() <= b.len() {
        if &b[i..i + w.len()] == w
            && (i == 0 || !is_word_byte(b[i - 1]))
            && (i + w.len() == b.len() || !is_word_byte(b[i + w.len()]))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Strip trailing `OUT` / `OUTPUT` / `READONLY` keywords; returns (rest, is_output, readonly).
fn strip_param_modifiers(raw: &str) -> (String, bool, bool) {
    let mut s = raw.trim().to_string();
    let mut is_output = false;
    let mut readonly = false;
    loop {
        let upper = s.to_ascii_uppercase();
        let mut changed = false;
        for (kw, out_flag) in [("READONLY", false), ("OUTPUT", true), ("OUT", true)] {
            if upper.ends_with(kw) {
                let cut = upper.len() - kw.len();
                let boundary_ok = cut == 0
                    || upper.as_bytes()[cut - 1].is_ascii_whitespace()
                    || upper.as_bytes()[cut - 1] == b')';
                if boundary_ok {
                    s = s[..cut].trim_end().to_string();
                    if out_flag {
                        is_output = true;
                    } else {
                        readonly = true;
                    }
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    (s, is_output, readonly)
}

/// Parse the parameter list of a CREATE [OR ALTER] PROCEDURE definition.
///
/// Works on the *header only* (name … first top-level `AS`) so `@vars` used in the procedure
/// body can never be mistaken for parameters or defaults. Newlines are not required, so it
/// also handles definitions that were flattened to a single line.
fn parse_proc_header_params(definition: &str) -> Vec<ProcHeaderParam> {
    let clean = strip_sql_comments(definition);
    let masked = mask_sql_literals(&clean);
    let upper = masked.to_ascii_uppercase();

    let Some((kw_at, kw_len)) = find_word(&upper, "PROCEDURE", 0)
        .map(|p| (p, "PROCEDURE".len()))
        .or_else(|| find_word(&upper, "PROC", 0).map(|p| (p, "PROC".len())))
    else {
        return Vec::new();
    };
    let kw_end = kw_at + kw_len;

    // Header ends at the first `AS` that is not part of `WITH EXECUTE AS …`.
    let mut header_end = clean.len();
    let mut from = kw_end;
    while let Some(p) = find_word(&upper, "AS", from) {
        let prev = upper[..p].split_whitespace().next_back().unwrap_or("");
        if prev == "EXECUTE" || prev == "EXEC" {
            from = p + 2;
            continue;
        }
        header_end = p;
        break;
    }

    let Some(first_at) = masked[kw_end..header_end].find('@').map(|i| kw_end + i) else {
        return Vec::new();
    };
    // `CREATE PROC x (@a int, @b int) AS` wraps the list in parentheses.
    let base_depth: i32 = masked[kw_end..first_at]
        .bytes()
        .map(|c| match c {
            b'(' => 1,
            b')' => -1,
            _ => 0,
        })
        .sum();

    let mb = masked.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut depth = base_depth;
    let mut piece_start = first_at;
    let mut i = first_at;
    let mut closed = false;
    while i < header_end {
        match mb[i] {
            b'(' => depth += 1,
            b')' => {
                if depth == base_depth {
                    ranges.push((piece_start, i));
                    closed = true;
                    break;
                }
                depth -= 1;
            }
            b',' if depth == base_depth => {
                ranges.push((piece_start, i));
                piece_start = i + 1;
            }
            b'W' | b'F' if depth == base_depth && (i == 0 || !is_word_byte(mb[i - 1])) => {
                let is_with = upper[i..].starts_with("WITH")
                    && (i + 4 >= mb.len() || !is_word_byte(mb[i + 4]));
                let is_for = upper[i..].starts_with("FOR")
                    && (i + 3 >= mb.len() || !is_word_byte(mb[i + 3]));
                if is_with || is_for {
                    ranges.push((piece_start, i));
                    closed = true;
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if !closed {
        ranges.push((piece_start, header_end));
    }

    let mut out = Vec::new();
    for (s, e) in ranges {
        let piece = clean[s..e].trim();
        let pm = masked[s..e].trim();
        if !piece.starts_with('@') {
            continue;
        }
        let pb = piece.as_bytes();
        let mut name_end = 1;
        while name_end < pb.len() && is_word_byte(pb[name_end]) && pb[name_end] != b'@' {
            name_end += 1;
        }
        let name = piece[1..name_end].to_string();
        if name.is_empty() {
            continue;
        }
        let rest = &piece[name_end..];
        let rest_m = &pm[name_end..];
        let (type_part, default_part) = match rest_m.find('=') {
            Some(eq) => (&rest[..eq], Some(&rest[eq + 1..])),
            None => (rest, None),
        };
        let (mut type_raw, mut is_output, mut readonly) = strip_param_modifiers(type_part);
        let without_as = type_raw
            .strip_prefix("AS ")
            .or_else(|| type_raw.strip_prefix("as "))
            .map(|s| s.trim().to_string());
        if let Some(t) = without_as {
            type_raw = t;
        }
        let default = default_part.and_then(|d| {
            let (d, o, r) = strip_param_modifiers(d);
            is_output |= o;
            readonly |= r;
            if d.is_empty() {
                None
            } else {
                Some(d)
            }
        });
        out.push(ProcHeaderParam {
            name,
            type_raw,
            default,
            is_output,
            readonly,
        });
    }
    out
}

/// `@Name -> default expression` for parameters that declare `= default` in the header.
fn parse_proc_param_defaults(definition: &str) -> HashMap<String, String> {
    parse_proc_header_params(definition)
        .into_iter()
        .filter_map(|p| p.default.map(|d| (p.name, d)))
        .collect()
}

/// List schema-qualified stored procedures visible with the given MSSQL credential data.
pub async fn list_mssql_procedures(
    data: &serde_json::Value,
    schema_filter: Option<&str>,
) -> Result<Vec<String>, String> {
    let cfg = resolve_from_maps(&json!({}), data, None)?;
    let schema_filter = schema_filter.map(str::trim).filter(|s| !s.is_empty());
    if let Some(s) = schema_filter {
        if !sql_ident_ok(s) || s.contains('.') {
            return Err(format!("invalid schema filter: {s}"));
        }
    }
    let sql = if let Some(schema) = schema_filter {
        format!(
            r#"SET NOCOUNT ON;
SELECT s.name + N'.' + p.name AS full_name
FROM sys.procedures p
INNER JOIN sys.schemas s ON s.schema_id = p.schema_id
WHERE s.name NOT IN (N'sys', N'INFORMATION_SCHEMA')
  AND s.name = N'{schema}'
ORDER BY s.name, p.name;"#
        )
    } else {
        r#"SET NOCOUNT ON;
SELECT s.name + N'.' + p.name AS full_name
FROM sys.procedures p
INNER JOIN sys.schemas s ON s.schema_id = p.schema_id
WHERE s.name NOT IN (N'sys', N'INFORMATION_SCHEMA')
ORDER BY s.name, p.name;"#
            .to_string()
    };
    let rows = run_query(&cfg, &sql).await?;
    let mut out = Vec::new();
    for row in rows {
        let name = row_str(&row, "full_name");
        if !name.is_empty() {
            out.push(name);
        }
    }
    Ok(out)
}

fn map_tvp_column_row(row: &serde_json::Value) -> Option<serde_json::Value> {
    let name = row_str(row, "column_name");
    let name = if name.is_empty() {
        row_str(row, "name")
    } else {
        name
    };
    if name.is_empty() {
        return None;
    }
    let base = row_str(row, "base_type");
    let type_name = row_str(row, "type_name");
    let base_type = if base.is_empty() { type_name } else { base };
    let max_length = row_i32(row, "max_length");
    let precision = row_u8(row, "precision");
    let scale = row_u8(row, "scale");
    let sql_type = format_mssql_type_display(&base_type, max_length, precision, scale);
    Some(json!({
        "name": name,
        "sqlType": sql_type,
        "baseType": base_type.to_ascii_lowercase(),
        "maxLength": max_length,
        "precision": precision,
        "scale": scale,
    }))
}

async fn load_tvp_columns(
    cfg: &MssqlConfig,
    type_table_object_id: i32,
) -> Result<Vec<serde_json::Value>, String> {
    if type_table_object_id <= 0 {
        return Ok(vec![]);
    }
    let sql = format!(
        r#"SET NOCOUNT ON;
SELECT c.name AS column_name,
       TYPE_NAME(c.user_type_id) AS type_name,
       TYPE_NAME(c.system_type_id) AS base_type,
       c.max_length,
       c.precision,
       c.scale
FROM sys.columns c
WHERE c.object_id = {type_table_object_id}
ORDER BY c.column_id;"#
    );
    let rows = run_query(cfg, &sql).await?;
    Ok(rows.iter().filter_map(map_tvp_column_row).collect())
}

#[allow(dead_code)]
fn parse_columns_json_field(row: &serde_json::Value) -> Vec<serde_json::Value> {
    let Some(payload) = row_json_payload(row, "columns_json")
        .or_else(|| row_json_payload(row, "columnsJson"))
    else {
        return Vec::new();
    };
    match payload {
        serde_json::Value::Array(arr) => arr.iter().filter_map(map_tvp_column_row).collect(),
        _ => Vec::new(),
    }
}

/// Fallback when catalog rows are empty: synthesize params from CREATE PROCEDURE text.
fn parameters_from_definition(definition: &str) -> Vec<serde_json::Value> {
    parse_proc_header_params(definition)
        .into_iter()
        .map(|p| {
            if p.readonly {
                json!({
                    "name": p.name,
                    "kind": "tvp",
                    "sqlType": p.type_raw,
                    "baseType": "table",
                    "typeName": p.type_raw,
                    "columns": [],
                    "hasDefault": false,
                    "isOutput": false,
                })
            } else {
                let mut param = json!({
                    "name": p.name,
                    "kind": "scalar",
                    "sqlType": p.type_raw,
                    "baseType": p
                        .type_raw
                        .split('(')
                        .next()
                        .unwrap_or("nvarchar")
                        .trim()
                        .to_ascii_lowercase(),
                    "hasDefault": p.default.is_some(),
                    "isOutput": p.is_output,
                });
                if let (Some(dv), Some(obj)) = (p.default, param.as_object_mut()) {
                    obj.insert("defaultValue".into(), json!(dv));
                }
                param
            }
        })
        .collect()
}

/// Introspect procedure parameters (scalars + TVPs) including SQL types and defaults.
pub async fn get_mssql_procedure_signature(
    data: &serde_json::Value,
    procedure: &str,
) -> Result<serde_json::Value, String> {
    let procedure = procedure.trim();
    if !sql_ident_ok(procedure) {
        return Err(format!("invalid procedure name: {procedure}"));
    }
    let cfg = resolve_from_maps(&json!({}), data, None)?;
    let escaped = procedure.replace('\'', "''");

    // Encode newlines with a sentinel so sqlcmd TSV does not split the definition across rows,
    // yet `--` comments still end at the right place once we restore real newlines.
    const NL_SENTINEL: &str = "<<BF_NL>>";
    let def_sql = format!(
        r#"SET NOCOUNT ON;
SELECT REPLACE(REPLACE(ISNULL(OBJECT_DEFINITION(OBJECT_ID(N'{escaped}')), N''), CHAR(13), N''), CHAR(10), N'{NL_SENTINEL}') AS def;"#
    );
    let def_rows = run_query(&cfg, &def_sql).await.unwrap_or_default();
    let definition = def_rows
        .first()
        .map(|r| row_str(r, "def"))
        .unwrap_or_default()
        .replace(NL_SENTINEL, "\n");
    let parsed_defaults = parse_proc_param_defaults(&definition);

    // Confirm the object exists even when it has zero parameters.
    let exists_sql = format!(
        r#"SET NOCOUNT ON; SELECT CASE WHEN OBJECT_ID(N'{escaped}') IS NULL THEN 0 ELSE 1 END AS ok;"#
    );
    let exists = run_query(&cfg, &exists_sql)
        .await?
        .first()
        .map(|r| row_i32(r, "ok") == 1)
        .unwrap_or(false);
    if !exists {
        return Err(format!(
            "procedure '{procedure}' not found (use schema-qualified name)"
        ));
    }

    // Primary path: same simple catalog query SSMS uses (proven on Otto1890_DataApi).
    let simple_sql = format!(
        r#"SET NOCOUNT ON;
SELECT
  p.parameter_id AS Position,
  p.name AS ParameterName,
  t.name AS DataType,
  TYPE_NAME(p.system_type_id) AS BaseType,
  p.max_length AS MaxBytes,
  CAST(p.precision AS int) AS Precision,
  CAST(p.scale AS int) AS Scale,
  CAST(p.is_output AS int) AS IsOutput,
  CAST(p.has_default_value AS int) AS HasDefault,
  CAST(ISNULL(t.is_table_type, 0) AS int) AS IsTableType,
  SCHEMA_NAME(t.schema_id) AS TypeSchema
FROM sys.parameters p
INNER JOIN sys.types t ON p.user_type_id = t.user_type_id
WHERE p.object_id = OBJECT_ID(N'{escaped}')
  AND p.parameter_id > 0
ORDER BY p.parameter_id;"#
    );

    let rows = match run_query(&cfg, &simple_sql).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "mssql signature simple query failed");
            Vec::new()
        }
    };

    let mut parameters = Vec::new();
    for row in &rows {
        let raw_name = row_str(row, "ParameterName");
        let raw_name = if raw_name.is_empty() {
            let n = row_str(row, "name");
            if n.is_empty() {
                row_str(row, "param_name")
            } else {
                n
            }
        } else {
            raw_name
        };
        let name = raw_name.trim().trim_start_matches('@').to_string();
        if name.is_empty() {
            continue;
        }

        let data_type = {
            let d = row_str(row, "DataType");
            if d.is_empty() {
                row_str(row, "type_name")
            } else {
                d
            }
        };
        let base = {
            let b = row_str(row, "BaseType");
            if b.is_empty() {
                row_str(row, "base_type")
            } else {
                b
            }
        };
        let is_table = row_bool(row, "IsTableType")
            || row_bool(row, "is_table_type")
            || base.eq_ignore_ascii_case("table type")
            || data_type.eq_ignore_ascii_case("table type");
        let max_length = {
            let m = row_i32(row, "MaxBytes");
            if m == 0 {
                row_i32(row, "max_length")
            } else {
                m
            }
        };
        let precision = {
            let p = row_u8(row, "Precision");
            if p == 0 {
                row_u8(row, "precision")
            } else {
                p
            }
        };
        let scale = {
            let s = row_u8(row, "Scale");
            if s == 0 {
                row_u8(row, "scale")
            } else {
                s
            }
        };
        // sys.parameters.has_default_value is only populated for CLR procs; T-SQL defaults
        // come from the parsed header (`parsed_default`).
        let has_default_flag =
            row_bool(row, "HasDefault") || row_bool(row, "has_default_value");
        let is_output = row_bool(row, "IsOutput") || row_bool(row, "is_output");
        let parsed_default = parsed_defaults.get(&name).cloned();
        let has_default = has_default_flag || parsed_default.is_some();
        let default_value = parsed_default.filter(|s| !s.is_empty());

        if is_table {
            let type_schema = {
                let s = row_str(row, "TypeSchema");
                if s.is_empty() {
                    row_str(row, "type_schema")
                } else {
                    s
                }
            };
            let udt = if data_type.is_empty() {
                "table".into()
            } else {
                data_type.clone()
            };
            let type_name_full = if !type_schema.is_empty()
                && !type_schema.eq_ignore_ascii_case("sys")
            {
                format!("{type_schema}.{udt}")
            } else {
                udt.clone()
            };

            // Resolve TVP columns via sys.table_types (type_table_object_id is there, not sys.types).
            let oid_sql = format!(
                r#"SET NOCOUNT ON;
SELECT ISNULL(tt.type_table_object_id, 0) AS oid
FROM sys.table_types tt
WHERE tt.user_type_id = TYPE_ID(N'{type_name_full}');"#
            );
            let oid = run_query(&cfg, &oid_sql)
                .await
                .ok()
                .and_then(|r| r.first().map(|row| row_i32(row, "oid")))
                .unwrap_or(0);
            let columns = load_tvp_columns(&cfg, oid).await.unwrap_or_default();
            let col_summary: Vec<String> = columns
                .iter()
                .filter_map(|c| {
                    let n = c.get("name")?.as_str()?;
                    let t = c.get("sqlType")?.as_str()?;
                    Some(format!("{n} {t}"))
                })
                .collect();
            let sql_type = if col_summary.is_empty() {
                type_name_full.clone()
            } else {
                format!("{type_name_full} ({})", col_summary.join(", "))
            };
            parameters.push(json!({
                "name": name,
                "kind": "tvp",
                "sqlType": sql_type,
                "baseType": "table",
                "typeName": type_name_full,
                "columns": columns,
                "hasDefault": false,
                "isOutput": false,
            }));
        } else {
            let base_type = if base.is_empty() || base.eq_ignore_ascii_case("table type") {
                data_type.clone()
            } else {
                base
            };
            let sql_type = format_mssql_type_display(&base_type, max_length, precision, scale);
            let mut param = json!({
                "name": name,
                "kind": "scalar",
                "sqlType": sql_type,
                "baseType": base_type.to_ascii_lowercase(),
                "maxLength": max_length,
                "precision": precision,
                "scale": scale,
                "hasDefault": has_default,
                "isOutput": is_output,
            });
            if let Some(dv) = default_value {
                if let Some(obj) = param.as_object_mut() {
                    obj.insert("defaultValue".into(), json!(dv));
                }
            }
            parameters.push(param);
        }
    }

    // Last resort: parse CREATE PROCEDURE text (covers strict metadata ACL).
    if parameters.is_empty() && !definition.trim().is_empty() {
        parameters = parameters_from_definition(&definition);
    }

    if parameters.is_empty() && definition.trim().is_empty() {
        return Err(format!(
            "procedure '{procedure}' was found but parameter metadata is not visible to this login (need VIEW DEFINITION / EXECUTE). Try a higher-privilege credential."
        ));
    }

    Ok(json!({
        "procedure": procedure,
        "parameters": parameters,
    }))
}

#[async_trait]
impl NodeExecutor for MssqlNode {
    fn metadata(&self) -> NodeMetadata {
        NodeMetadata {
            type_name: "mssql".into(),
            display_name: "MSSQL".into(),
            category: "database".into(),
            description: "Execute business SQL against Microsoft SQL Server".into(),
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
        let cfg = resolve_config(&ctx)?;

        let lower = query.trim().to_lowercase();
        let is_result_set = lower.starts_with("select") || lower.starts_with("with");

        let work = async {
            if is_result_set {
                let mut out = run_query(&cfg, query).await?;
                if out.is_empty() {
                    out.push(json!({ "rowCount": 0 }));
                }
                Ok::<_, String>(NodeResult::single(out))
            } else {
                run_non_query(&cfg, query).await?;
                Ok(NodeResult::single(vec![json!({
                    "ok": true,
                    "output": serde_json::Value::Null,
                })]))
            }
        };

        match tokio::time::timeout(ctx.timeout, work).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(e)) => Err(NodeError::msg(e)),
            Err(_) => Err(NodeError::msg(format!(
                "mssql timed out after {}s (server unreachable or query too slow)",
                ctx.timeout.as_secs()
            ))),
        }
    }
}

/// Reject MCP/AI runs that try to override authored SQL via input items.
pub fn enforce_mcp_sql_policy(ctx: &ExecutionContext, authored_query: &str) -> Result<(), NodeError> {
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

fn validate_sql_ident(name: &str, what: &str) -> Result<String, NodeError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NodeError::Config(format!("{what} is required")));
    }
    if name.contains(';')
        || name.contains("--")
        || name.contains("/*")
        || name.contains('\'')
        || name.contains('"')
    {
        return Err(NodeError::Config(format!("invalid {what}")));
    }
    let bare = name.replace(['[', ']'], "");
    if !bare
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '@' || c == '#')
    {
        return Err(NodeError::Config(format!("invalid {what}")));
    }
    Ok(name.to_string())
}

fn validate_proc_name(name: &str) -> Result<String, NodeError> {
    validate_sql_ident(name, "procedure name")
}

fn validate_param_name(name: &str) -> Result<String, NodeError> {
    let key = name.trim().trim_start_matches('@');
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(NodeError::Config(format!("invalid parameter name: {name}")));
    }
    Ok(key.to_string())
}

fn validate_type_name(name: &str) -> Result<String, NodeError> {
    validate_sql_ident(name, "table type name")
}

fn validate_column_name(name: &str) -> Result<String, NodeError> {
    let name = name.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(NodeError::Config(format!("invalid column name: {name}")));
    }
    Ok(name.to_string())
}

#[allow(dead_code)]
fn sql_literal(v: &serde_json::Value) -> String {
    sql_literal_typed(v, None)
}

fn base_type_is_unicode(base: &str) -> bool {
    matches!(
        base.to_ascii_lowercase().as_str(),
        "nvarchar" | "nchar" | "ntext" | "xml" | "sysname"
    )
}

fn base_type_is_numeric(base: &str) -> bool {
    matches!(
        base.to_ascii_lowercase().as_str(),
        "int"
            | "bigint"
            | "smallint"
            | "tinyint"
            | "decimal"
            | "numeric"
            | "float"
            | "real"
            | "money"
            | "smallmoney"
            | "bit"
    )
}

fn base_type_is_binary(base: &str) -> bool {
    matches!(
        base.to_ascii_lowercase().as_str(),
        "binary" | "varbinary" | "image" | "timestamp" | "rowversion"
    )
}

fn base_type_is_temporal(base: &str) -> bool {
    matches!(
        base.to_ascii_lowercase().as_str(),
        "date"
            | "time"
            | "datetime"
            | "datetime2"
            | "datetimeoffset"
            | "smalldatetime"
    )
}

/// Emit a SQL literal, optionally guided by the parameter's MSSQL base type.
fn sql_literal_typed(v: &serde_json::Value, base_type: Option<&str>) -> String {
    let base = base_type.map(|s| s.trim().to_ascii_lowercase());
    match v {
        serde_json::Value::Null => "NULL".to_string(),
        serde_json::Value::Bool(b) => {
            if base.as_deref() == Some("bit") || base.as_ref().map(|b| base_type_is_numeric(b)).unwrap_or(true) {
                if *b { "1" } else { "0" }.to_string()
            } else {
                format!("N'{}'", if *b { "true" } else { "false" })
            }
        }
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => {
            let t = s.trim();
            if let Some(ref b) = base {
                if base_type_is_numeric(b) {
                    if t.eq_ignore_ascii_case("true") {
                        return "1".into();
                    }
                    if t.eq_ignore_ascii_case("false") {
                        return "0".into();
                    }
                    if let Ok(n) = t.parse::<i64>() {
                        return n.to_string();
                    }
                    if let Ok(n) = t.parse::<f64>() {
                        return n.to_string();
                    }
                }
                if base_type_is_binary(b) {
                    let hex = t.strip_prefix("0x").unwrap_or(t);
                    if !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                        return format!("0x{}", hex.to_ascii_uppercase());
                    }
                }
                if base_type_is_unicode(b)
                    || base_type_is_temporal(b)
                    || b == "uniqueidentifier"
                    || b == "sql_variant"
                    || b == "text"
                    || b == "varchar"
                    || b == "char"
                {
                    let prefix = if base_type_is_unicode(b) || b == "xml" || b == "sysname" {
                        "N"
                    } else {
                        ""
                    };
                    return format!("{prefix}'{}'", s.replace('\'', "''"));
                }
            }
            // Heuristic when type unknown: numeric-looking strings unquoted for INT params.
            if let Ok(n) = t.parse::<i64>() {
                return n.to_string();
            }
            if let Ok(n) = t.parse::<f64>() {
                if t.contains('.') || t.contains('e') || t.contains('E') {
                    return n.to_string();
                }
            }
            format!("N'{}'", s.replace('\'', "''"))
        }
        other => format!("N'{}'", other.to_string().replace('\'', "''")),
    }
}

fn meta_base_type(parameter_meta: &serde_json::Value, param_name: &str) -> Option<String> {
    parameter_meta
        .get(param_name)
        .and_then(|m| m.get("baseType"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn meta_has_default(parameter_meta: &serde_json::Value, param_name: &str) -> bool {
    parameter_meta
        .get(param_name)
        .and_then(|m| m.get("hasDefault"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn value_is_empty_for_default(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => true,
        serde_json::Value::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

/// Strip a whole-value `={{ … }}` / `{{ … }}` expression wrapper.
fn strip_expression_wrapper(s: &str) -> Option<&str> {
    let t = s.trim();
    let inner = if let Some(rest) = t.strip_prefix("={{") {
        rest
    } else if let Some(rest) = t.strip_prefix("{{") {
        rest
    } else {
        return None;
    };
    let inner = inner.trim();
    let inner = inner.strip_suffix("}}")?.trim();
    if inner.is_empty() {
        None
    } else {
        Some(inner)
    }
}

fn js_truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(o) => !o.is_empty(),
    }
}

fn parse_json_literal(tok: &str) -> Option<serde_json::Value> {
    let t = tok.trim();
    if t.eq_ignore_ascii_case("null") {
        return Some(serde_json::Value::Null);
    }
    if t.eq_ignore_ascii_case("true") {
        return Some(json!(true));
    }
    if t.eq_ignore_ascii_case("false") {
        return Some(json!(false));
    }
    if let Ok(n) = t.parse::<i64>() {
        return Some(json!(n));
    }
    if let Ok(n) = t.parse::<f64>() {
        return Some(json!(n));
    }
    if (t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')) {
        let inner = &t[1..t.len() - 1];
        return Some(json!(inner));
    }
    None
}

/// Resolve `$json.a.b` / `$json.a?.b` against the current item (`$json` = item root).
fn resolve_json_path(item: &serde_json::Value, expr: &str) -> serde_json::Value {
    let t = expr.trim();
    let rest = if let Some(r) = t.strip_prefix("$json") {
        r
    } else if let Some(r) = t.strip_prefix("$input.item") {
        r
    } else if let Some(r) = t.strip_prefix("$input.first()") {
        r
    } else {
        return serde_json::Value::Null;
    };
    let rest = rest.trim_start_matches('?');
    if rest.is_empty() {
        return item.clone();
    }
    if !rest.starts_with('.') {
        return serde_json::Value::Null;
    }
    let mut cur = item;
    for seg in rest.trim_start_matches('.').split('.') {
        let key = seg.trim().trim_start_matches('?').trim();
        if key.is_empty() {
            continue;
        }
        match cur {
            serde_json::Value::Object(map) => {
                cur = match map.get(key) {
                    Some(v) => v,
                    None => {
                        // case-insensitive fallback (query vs Query)
                        match map
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(key))
                            .map(|(_, v)| v)
                        {
                            Some(v) => v,
                            None => return serde_json::Value::Null,
                        }
                    }
                };
            }
            serde_json::Value::Array(arr) => {
                let Ok(idx) = key.parse::<usize>() else {
                    return serde_json::Value::Null;
                };
                cur = match arr.get(idx) {
                    Some(v) => v,
                    None => return serde_json::Value::Null,
                };
            }
            _ => return serde_json::Value::Null,
        }
    }
    cur.clone()
}

/// Evaluate a minimal Flow expression: `$json…` paths, literals, and `||` defaults.
fn eval_flow_expr(expr: &str, item: &serde_json::Value) -> serde_json::Value {
    let parts: Vec<&str> = expr.split("||").collect();
    for part in parts {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let v = if p.starts_with("$json")
            || p.starts_with("$input.item")
            || p.starts_with("$input.first()")
        {
            resolve_json_path(item, p)
        } else if let Some(lit) = parse_json_literal(p) {
            lit
        } else {
            // Unknown token — treat as missing so later `||` defaults can apply.
            serde_json::Value::Null
        };
        if js_truthy(&v) {
            return v;
        }
    }
    serde_json::Value::Null
}

/// Recursively resolve `={{ … }}` strings in a JSON value against the input item.
pub fn resolve_flow_expressions(
    value: &serde_json::Value,
    item: &serde_json::Value,
) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => {
            if let Some(inner) = strip_expression_wrapper(s) {
                eval_flow_expr(inner, item)
            } else {
                value.clone()
            }
        }
        serde_json::Value::Array(arr) => serde_json::Value::Array(
            arr.iter()
                .map(|v| resolve_flow_expressions(v, item))
                .collect(),
        ),
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                out.insert(k.clone(), resolve_flow_expressions(v, item));
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}


/// Normalize table-parameter rows: array of objects, array of arrays, or array of scalars (single column).
fn normalize_tvp_rows(
    rows: &serde_json::Value,
    columns: &[String],
) -> Result<Vec<Vec<serde_json::Value>>, NodeError> {
    let Some(arr) = rows.as_array() else {
        return Err(NodeError::Config(
            "tableParameters.rows must be a JSON array".into(),
        ));
    };
    if columns.is_empty() {
        return Err(NodeError::Config(
            "tableParameters.columns must be a non-empty array".into(),
        ));
    }
    let mut out = Vec::with_capacity(arr.len());
    for (i, row) in arr.iter().enumerate() {
        if let Some(obj) = row.as_object() {
            let mut vals = Vec::with_capacity(columns.len());
            for col in columns {
                vals.push(
                    obj.get(col)
                        .cloned()
                        .or_else(|| {
                            // case-insensitive fallback
                            obj.iter()
                                .find(|(k, _)| k.eq_ignore_ascii_case(col))
                                .map(|(_, v)| v.clone())
                        })
                        .unwrap_or(serde_json::Value::Null),
                );
            }
            out.push(vals);
        } else if let Some(cells) = row.as_array() {
            if cells.len() != columns.len() {
                return Err(NodeError::Config(format!(
                    "tableParameters row {i} has {} cells, expected {}",
                    cells.len(),
                    columns.len()
                )));
            }
            out.push(cells.clone());
        } else if columns.len() == 1 {
            // e.g. branches: ["JHB","CPT"] with columns: ["BranchCode"]
            out.push(vec![row.clone()]);
        } else {
            return Err(NodeError::Config(format!(
                "tableParameters row {i} must be an object or array"
            )));
        }
    }
    Ok(out)
}

/// Build a batch that declares real SQL Server table variables (UDTs) then EXECs the proc.
/// Tiberius 0.12 has no native TVP RPC bind — DECLARE + INSERT into the UDT + EXEC @tvp=@tvp
/// is the supported way to pass real table types.
pub fn build_mssql_exec_batch(
    procedure: &str,
    params: &serde_json::Value,
    table_parameters: &serde_json::Value,
) -> Result<String, NodeError> {
    build_mssql_exec_batch_with_meta(procedure, params, table_parameters, &serde_json::Value::Null)
}

/// Like [`build_mssql_exec_batch`], with optional `parameterMeta` for typed literals and
/// omitting empty scalars that have SQL defaults.
pub fn build_mssql_exec_batch_with_meta(
    procedure: &str,
    params: &serde_json::Value,
    table_parameters: &serde_json::Value,
    parameter_meta: &serde_json::Value,
) -> Result<String, NodeError> {
    let procedure = validate_proc_name(procedure)?;
    let mut preamble = String::new();
    let mut parts: Vec<String> = Vec::new();

    if let Some(tables) = table_parameters.as_object() {
        for (raw_name, spec) in tables {
            let key = validate_param_name(raw_name)?;
            let type_name = spec
                .get("typeName")
                .or_else(|| spec.get("type"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    NodeError::Config(format!(
                        "tableParameters.{raw_name}.typeName is required (e.g. ai.BranchList)"
                    ))
                })?;
            let type_name = validate_type_name(type_name)?;
            let columns_val = spec
                .get("columns")
                .ok_or_else(|| {
                    NodeError::Config(format!("tableParameters.{raw_name}.columns is required"))
                })?;
            // columns may be string names or { name, sqlType, baseType } objects
            let columns: Vec<String> = columns_val
                .as_array()
                .ok_or_else(|| {
                    NodeError::Config(format!(
                        "tableParameters.{raw_name}.columns must be an array"
                    ))
                })?
                .iter()
                .map(|c| {
                    if let Some(s) = c.as_str() {
                        validate_column_name(s)
                    } else if let Some(n) = c.get("name").and_then(|v| v.as_str()) {
                        validate_column_name(n)
                    } else {
                        Err(NodeError::Config(format!(
                            "tableParameters.{raw_name}.columns entries must be strings or {{name}}"
                        )))
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;

            let col_base_types: Vec<Option<String>> = columns_val
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|c| {
                            c.get("baseType")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string())
                        })
                        .collect()
                })
                .unwrap_or_default();

            let rows_val = spec.get("rows").unwrap_or(&serde_json::Value::Null);
            // Allow expression-resolved arrays already in place; also accept string JSON.
            let rows_parsed: Option<serde_json::Value> = if let Some(s) = rows_val.as_str() {
                let t = s.trim();
                if t.is_empty() {
                    Some(serde_json::Value::Array(vec![]))
                } else {
                    Some(serde_json::from_str(t).map_err(|e| {
                        NodeError::Config(format!(
                            "tableParameters.{raw_name}.rows JSON parse failed: {e}"
                        ))
                    })?)
                }
            } else {
                None
            };
            let rows_ref = rows_parsed.as_ref().unwrap_or(rows_val);

            let normalized = normalize_tvp_rows(rows_ref, &columns)?;
            preamble.push_str(&format!("DECLARE @{key} {type_name};\n"));
            for row in &normalized {
                let values: Vec<String> = row
                    .iter()
                    .enumerate()
                    .map(|(i, cell)| {
                        let bt = col_base_types.get(i).and_then(|o| o.as_deref());
                        sql_literal_typed(cell, bt)
                    })
                    .collect();
                preamble.push_str(&format!(
                    "INSERT INTO @{key} ({cols}) VALUES ({vals});\n",
                    cols = columns.join(", "),
                    vals = values.join(", ")
                ));
            }
            parts.push(format!("@{key}=@{key}"));
        }
    } else if !table_parameters.is_null() {
        return Err(NodeError::Config(
            "tableParameters must be an object of {{ name: {{ typeName, columns, rows }} }}".into(),
        ));
    }

    if let Some(obj) = params.as_object() {
        for (k, v) in obj {
            let key = validate_param_name(k)?;
            // Skip scalars that collide with TVP names (TVP wins).
            if table_parameters
                .as_object()
                .map(|t| {
                    t.keys().any(|tk| {
                        tk.trim().trim_start_matches('@').eq_ignore_ascii_case(&key)
                    })
                })
                .unwrap_or(false)
            {
                continue;
            }
            // Omit empty values when the proc declares a SQL default.
            if value_is_empty_for_default(v) && meta_has_default(parameter_meta, &key) {
                continue;
            }
            let bt = meta_base_type(parameter_meta, &key);
            parts.push(format!(
                "@{key}={}",
                sql_literal_typed(v, bt.as_deref())
            ));
        }
    } else if !params.is_null() {
        return Err(NodeError::Config("parameters must be an object".into()));
    }

    let exec = if parts.is_empty() {
        format!("EXEC {procedure}")
    } else {
        format!("EXEC {procedure} {}", parts.join(", "))
    };
    if preamble.is_empty() {
        Ok(exec)
    } else {
        Ok(format!("{preamble}{exec}"))
    }
}

/// Call a named SQL Server stored procedure with typed parameters (no freeform SQL).
pub struct MssqlStoredProcNode;

#[async_trait]
impl NodeExecutor for MssqlStoredProcNode {
    fn metadata(&self) -> NodeMetadata {
        NodeMetadata {
            type_name: "mssqlStoredProc".into(),
            display_name: "MSSQL Stored Procedure".into(),
            category: "database".into(),
            description: "Execute an approved SQL Server stored procedure with typed parameters (preferred for MCP/AI)".into(),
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

        // Merge node params with first input item params (values only — not procedure name from AI unless allowlisted).
        let mut params = ctx
            .node
            .parameters
            .get("parameters")
            .cloned()
            .unwrap_or(json!({}));
        let mut table_parameters = ctx
            .node
            .parameters
            .get("tableParameters")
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
            if let Some(obj) = item.get("tableParameters").and_then(|v| v.as_object()) {
                if let Some(base) = table_parameters.as_object_mut() {
                    for (k, v) in obj {
                        base.insert(k.clone(), v.clone());
                    }
                }
            }
            // Convenience: if Branches TVP rows still look like an expression placeholder
            // was not resolved, fill from item.branches (filter node output).
            if let Some(branches) = item.get("branches") {
                if let Some(base) = table_parameters.as_object_mut() {
                    for (_name, spec) in base.iter_mut() {
                        if let Some(obj) = spec.as_object_mut() {
                            let rows_empty = match obj.get("rows") {
                                None => true,
                                Some(serde_json::Value::Null) => true,
                                Some(serde_json::Value::Array(a)) => a.is_empty(),
                                Some(serde_json::Value::String(s)) => {
                                    let t = s.trim();
                                    t.is_empty() || t.starts_with("={{") || t.starts_with("{{")
                                }
                                _ => false,
                            };
                            if rows_empty {
                                obj.insert("rows".into(), branches.clone());
                            }
                        }
                    }
                }
            }
            // Under MCP, never allow input to change procedure name.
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

        // Resolve ={{ $json… }} expressions against the current item (API/MCP input).
        // Without this, Page/PageSize stay as nvarchar expression text → SQL 8114.
        let item_for_expr = ctx
            .input_items
            .first()
            .cloned()
            .unwrap_or(json!({}));
        params = resolve_flow_expressions(&params, &item_for_expr);
        table_parameters = resolve_flow_expressions(&table_parameters, &item_for_expr);

        let parameter_meta = ctx
            .node
            .parameters
            .get("parameterMeta")
            .cloned()
            .unwrap_or(json!({}));
        let sql = build_mssql_exec_batch_with_meta(
            procedure,
            &params,
            &table_parameters,
            &parameter_meta,
        )?;
        let cfg = resolve_config(&ctx)?;
        let work = async {
            let mut out = run_query(&cfg, &sql).await?;
            if out.is_empty() {
                out.push(json!({ "ok": true, "procedure": procedure, "rowCount": 0 }));
            }
            Ok::<_, String>(NodeResult::single(out))
        };
        match tokio::time::timeout(ctx.timeout, work).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(e)) => Err(NodeError::msg(e)),
            Err(_) => Err(NodeError::msg(format!(
                "mssqlStoredProc timed out after {}s",
                ctx.timeout.as_secs()
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_blocks_query_override() {
        let ctx = ExecutionContext {
            run_id: "r".into(),
            workflow_id: "w".into(),
            trace_id: "t".into(),
            node: botflow_workflow_model::WorkflowNode {
                id: "n1".into(),
                name: "sql".into(),
                node_type: "mssql".into(),
                parameters: json!({ "query": "SELECT 1" }),
                position: botflow_workflow_model::Position { x: 0.0, y: 0.0 },
                settings: None,
            },
            input_items: vec![json!({ "query": "DELETE FROM t" })],
            cancel: tokio_util::sync::CancellationToken::new(),
            timeout: Duration::from_secs(5),
            credentials: std::sync::Arc::new(Default::default()),
            variables: Default::default(),
            services: None,
            subworkflow_depth: 0,
            run_trigger: "mcp".into(),
        };
        assert!(enforce_mcp_sql_policy(&ctx, "SELECT 1").is_err());
    }

    #[test]
    fn build_exec_sql_params() {
        let sql = build_mssql_exec_batch(
            "ai.SearchClients",
            &json!({ "SearchText": "Ann", "PageSize": 10 }),
            &json!({}),
        )
        .unwrap();
        assert!(sql.starts_with("EXEC ai.SearchClients"));
        assert!(sql.contains("@SearchText=N'Ann'"));
        assert!(sql.contains("@PageSize=10"));
    }

    #[test]
    fn sql_literal_coerces_numeric_strings() {
        assert_eq!(sql_literal(&json!("50")), "50");
        assert_eq!(sql_literal(&json!("1")), "1");
        assert_eq!(sql_literal(&json!("SOL")), "N'SOL'");
        assert_eq!(sql_literal(&json!(50)), "50");
    }

    #[test]
    fn resolve_search_securities_expressions() {
        let item = json!({
            "query": { "query": "SOL", "page": "2", "pageSize": "10" }
        });
        let params = json!({
            "Query": "={{ $json.query.query || $json.query.q }}",
            "Page": "={{ $json.query.page || 1 }}",
            "PageSize": "={{ $json.query.pageSize || 50 }}"
        });
        let resolved = resolve_flow_expressions(&params, &item);
        assert_eq!(resolved["Query"], json!("SOL"));
        assert_eq!(resolved["Page"], json!("2"));
        assert_eq!(resolved["PageSize"], json!("10"));

        let sql = build_mssql_exec_batch("ai.SearchSecurities", &resolved, &json!({}))
            .unwrap();
        assert!(sql.contains("@Query=N'SOL'"));
        assert!(sql.contains("@Page=2"), "expected unquoted int, got {sql}");
        assert!(sql.contains("@PageSize=10"), "expected unquoted int, got {sql}");
    }

    #[test]
    fn resolve_page_defaults_when_missing() {
        let item = json!({ "query": { "query": "NPN" } });
        let params = json!({
            "Query": "={{ $json.query.query || $json.query.q }}",
            "Page": "={{ $json.query.page || 1 }}",
            "PageSize": "={{ $json.query.pageSize || 50 }}"
        });
        let resolved = resolve_flow_expressions(&params, &item);
        assert_eq!(resolved["Query"], json!("NPN"));
        assert_eq!(resolved["Page"], json!(1));
        assert_eq!(resolved["PageSize"], json!(50));
    }

    #[test]
    fn build_exec_batch_with_tvp() {
        let sql = build_mssql_exec_batch(
            "ai.SearchClients",
            &json!({ "Query": "Ann", "Page": 1, "PageSize": 10 }),
            &json!({
                "Branches": {
                    "typeName": "ai.BranchList",
                    "columns": ["BranchCode"],
                    "rows": ["JHB", "CPT"]
                }
            }),
        )
        .unwrap();
        assert!(sql.contains("DECLARE @Branches ai.BranchList;"));
        assert!(sql.contains("INSERT INTO @Branches (BranchCode) VALUES (N'JHB');"));
        assert!(sql.contains("INSERT INTO @Branches (BranchCode) VALUES (N'CPT');"));
        assert!(sql.contains("EXEC ai.SearchClients"));
        assert!(sql.contains("@Branches=@Branches"));
        assert!(sql.contains("@Query=N'Ann'"));
    }

    #[test]
    fn format_mssql_types() {
        assert_eq!(
            format_mssql_type_display("nvarchar", 400, 0, 0),
            "nvarchar(200)"
        );
        assert_eq!(format_mssql_type_display("varchar", 50, 0, 0), "varchar(50)");
        assert_eq!(format_mssql_type_display("nvarchar", -1, 0, 0), "nvarchar(max)");
        assert_eq!(
            format_mssql_type_display("decimal", 0, 18, 2),
            "decimal(18,2)"
        );
        assert_eq!(format_mssql_type_display("int", 4, 10, 0), "int");
        assert_eq!(
            format_mssql_type_display("uniqueidentifier", 16, 0, 0),
            "uniqueidentifier"
        );
    }

    #[test]
    fn parse_defaults_from_proc_header() {
        let def = r#"
CREATE OR ALTER PROCEDURE ai.SearchClients
    @Branches ai.BranchList READONLY,
    @Query NVARCHAR(200),
    @Page INT = 1,
    @PageSize INT = 50
WITH EXECUTE AS OWNER
AS
BEGIN
    SELECT 1;
END
"#;
        let defaults = parse_proc_param_defaults(def);
        assert_eq!(defaults.get("Page").map(String::as_str), Some("1"));
        assert_eq!(defaults.get("PageSize").map(String::as_str), Some("50"));
        assert!(!defaults.contains_key("Query"));
    }

    #[test]
    fn definition_fallback_lists_search_clients_params() {
        let def = r#"
CREATE OR ALTER PROCEDURE ai.SearchClients
    @Branches ai.BranchList READONLY,
    @Query NVARCHAR(200),
    @Page INT = 1,
    @PageSize INT = 50
WITH EXECUTE AS OWNER
AS
BEGIN
    SELECT 1;
END
"#;
        let params = parameters_from_definition(def);
        assert_eq!(params.len(), 4);
        assert_eq!(params[0]["name"], json!("Branches"));
        assert_eq!(params[0]["kind"], json!("tvp"));
        assert_eq!(params[1]["name"], json!("Query"));
        assert_eq!(params[1]["sqlType"], json!("NVARCHAR(200)"));
        assert_eq!(params[2]["name"], json!("Page"));
        assert_eq!(params[2]["hasDefault"], json!(true));
        assert_eq!(params[2]["defaultValue"], json!("1"));
        assert_eq!(params[3]["name"], json!("PageSize"));
        assert_eq!(params[3]["defaultValue"], json!("50"));
    }

    #[test]
    fn body_variables_never_leak_into_defaults() {
        let def = "CREATE PROCEDURE ai.SearchClients\n\
            @Branches ai.BranchList READONLY, -- branch filter, e.g. 'A,B'\n\
            @Query NVARCHAR(200),\n\
            @Page INT = 1, /* 1-based, = default */\n\
            @PageSize INT = 50\n\
            WITH EXECUTE AS OWNER\n\
            AS\n\
            BEGIN\n\
              DECLARE @Offset INT = (@Page - 1) * @PageSize;\n\
              SELECT * FROM ai.Client c WHERE c.Name LIKE '%' + @Query + '%' AND c.Active = 1\n\
              ORDER BY c.Id OFFSET @Offset ROWS FETCH NEXT @PageSize ROWS ONLY;\n\
            END";
        let params = parse_proc_header_params(def);
        assert_eq!(params.len(), 4, "{params:?}");
        assert!(params[0].readonly);
        assert_eq!(params[0].type_raw, "ai.BranchList");
        assert_eq!(params[1].type_raw, "NVARCHAR(200)");
        assert_eq!(params[1].default, None);
        assert_eq!(params[2].default.as_deref(), Some("1"));
        assert_eq!(params[3].default.as_deref(), Some("50"));

        // Same text with newlines collapsed (old sqlcmd flattening) minus line comments.
        let flat = "CREATE PROCEDURE ai.SearchClients @Branches ai.BranchList READONLY, \
            @Query NVARCHAR(200), @Page INT = 1, @PageSize INT = 50 \
            AS BEGIN SELECT * FROM x WHERE a = @Query AND b = @Page; END";
        let defaults = parse_proc_param_defaults(flat);
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults.get("Page").map(String::as_str), Some("1"));
        assert!(!defaults.contains_key("Query"));
    }

    #[test]
    fn parses_parenthesized_list_output_and_complex_defaults() {
        let def = "CREATE PROC dbo.P (@a VARCHAR(10) = 'x,y', @b DECIMAL(18,2) = NULL OUTPUT, \
            @c DATETIME = DATEADD(day, -1, GETDATE())) AS SELECT 1";
        let p = parse_proc_header_params(def);
        assert_eq!(p.len(), 3, "{p:?}");
        assert_eq!(p[0].default.as_deref(), Some("'x,y'"));
        assert_eq!(p[1].type_raw, "DECIMAL(18,2)");
        assert_eq!(p[1].default.as_deref(), Some("NULL"));
        assert!(p[1].is_output);
        assert_eq!(p[2].default.as_deref(), Some("DATEADD(day, -1, GETDATE())"));
    }

    #[test]
    fn omit_empty_params_with_sql_default() {
        let sql = build_mssql_exec_batch_with_meta(
            "ai.SearchClients",
            &json!({ "Query": "Ann", "Page": "", "PageSize": 10 }),
            &json!({}),
            &json!({
                "Page": { "baseType": "int", "hasDefault": true, "defaultValue": "1" },
                "PageSize": { "baseType": "int", "hasDefault": true },
                "Query": { "baseType": "nvarchar", "hasDefault": false }
            }),
        )
        .unwrap();
        assert!(sql.contains("@Query=N'Ann'"));
        assert!(sql.contains("@PageSize=10"));
        assert!(!sql.contains("@Page="));
    }

    #[test]
    fn tvp_rejects_bad_type_name() {
        let err = build_mssql_exec_batch(
            "ai.SearchClients",
            &json!({}),
            &json!({
                "Branches": {
                    "typeName": "ai.BranchList; DROP",
                    "columns": ["BranchCode"],
                    "rows": []
                }
            }),
        );
        assert!(err.is_err());
    }

    #[test]
    fn reject_bad_proc_name() {
        assert!(validate_proc_name("ai.Search; DROP").is_err());
    }

    #[test]
    fn parse_server_host_port() {
        let p = parse_server("db.example.com,1433");
        assert_eq!(p.host, "db.example.com");
        assert_eq!(p.port, 1433);
        assert!(p.instance.is_none());
    }

    #[test]
    fn parse_server_named_instance() {
        let p = parse_server(".\\SQLEXPRESS");
        assert_eq!(p.host, "localhost");
        assert_eq!(p.instance.as_deref(), Some("SQLEXPRESS"));
    }

    #[test]
    fn with_direct_port_clears_instance() {
        let cfg = resolve_from_maps(
            &json!({}),
            &json!({
                "authentication": "windows",
                "server": "jnbut-sql02\\i01",
                "database": "WealthWebsite",
                "encrypt": true,
                "trustServerCertificate": true
            }),
            None,
        )
        .unwrap();
        assert_eq!(cfg.parsed.instance.as_deref(), Some("i01"));
        let direct = with_direct_port(&cfg, 53569);
        assert!(direct.parsed.instance.is_none());
        assert_eq!(direct.parsed.port, 53569);
        assert_eq!(direct.server, "jnbut-sql02,53569");
        assert_eq!(
            instance_key(&cfg).as_deref(),
            Some("jnbut-sql02\\i01")
        );
    }

    #[test]
    fn parse_server_localhost() {
        let p = parse_server("localhost");
        assert_eq!(p.host, "localhost");
        assert_eq!(p.port, 1433);
    }

    #[test]
    fn resolve_sql_auth_from_cred() {
        let cred = json!({
            "authentication": "sql",
            "server": "localhost",
            "database": "AppDb",
            "user": "sa",
            "password": "secret",
            "encrypt": true,
            "trustServerCertificate": true
        });
        let cfg = resolve_from_maps(&json!({}), &cred, None).unwrap();
        assert_eq!(cfg.database, "AppDb");
        match cfg.auth {
            MssqlAuth::Sql { user, password } => {
                assert_eq!(user, "sa");
                assert_eq!(password, "secret");
            }
            _ => panic!("expected sql auth"),
        }
    }

    /// Live smoke: named-instance resolve + pooled Tiberius (not sqlcmd).
    /// `cargo test -p botflow-integrations named_instance_tiberius_pool_smoke -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn named_instance_tiberius_pool_smoke() {
        let cfg = resolve_from_maps(
            &json!({}),
            &json!({
                "authentication": "windows",
                "server": "jnbut-sql02\\i01",
                "database": "WealthWebsite",
                "encrypt": true,
                "trustServerCertificate": true
            }),
            None,
        )
        .expect("config");
        let q = "SELECT Id FROM Faq WHERE Company = N'Wealth'";
        let t0 = std::time::Instant::now();
        let rows = run_query(&cfg, q).await.expect("cold query");
        let cold = t0.elapsed();
        assert!(!rows.is_empty());
        let t1 = std::time::Instant::now();
        let rows2 = run_query(&cfg, q).await.expect("warm query");
        let warm = t1.elapsed();
        assert_eq!(rows.len(), rows2.len());
        assert!(
            warm.as_millis() < 120,
            "warm query too slow ({}ms) — likely still on sqlcmd",
            warm.as_millis()
        );
        eprintln!(
            "cold={}ms warm={}ms rows={}",
            cold.as_millis(),
            warm.as_millis(),
            rows.len()
        );
    }
}
