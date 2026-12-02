//! Dedicated Tiberius pool for Data Api projects (`ai_executor` / project credential).
//! Sets SESSION_CONTEXT in the same batch as procedure calls. Fail closed on context errors.

use bb8::{Pool, RunError};
use serde_json::{json, Value};
use std::future::Future;
use std::time::Duration;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, Row, SqlBrowser};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(10);

type TiberiusClient = Client<Compat<TcpStream>>;

#[derive(Debug, Clone)]
pub struct DataApiSqlConfig {
    pub server: String,
    pub database: String,
    pub user: Option<String>,
    pub password: Option<String>,
    pub encrypt: bool,
    pub trust_cert: bool,
    pub pool_size: u32,
    pub max_concurrency: usize,
}

impl DataApiSqlConfig {
    /// Empty SQL config — fill from MSSQL credential / project settings at call time.
    pub fn default_empty() -> Self {
        Self {
            server: String::new(),
            database: String::new(),
            user: None,
            password: None,
            encrypt: true,
            trust_cert: true,
            pool_size: 4,
            max_concurrency: 8,
        }
    }
}

#[derive(Debug)]
struct PoolErr(String);
impl std::fmt::Display for PoolErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PoolErr {}

struct Manager {
    cfg: DataApiSqlConfig,
}

impl bb8::ManageConnection for Manager {
    type Connection = TiberiusClient;
    type Error = PoolErr;

    fn connect(&self) -> impl Future<Output = Result<Self::Connection, Self::Error>> + Send {
        let cfg = self.cfg.clone();
        async move {
            match tokio::time::timeout(CONNECT_TIMEOUT, connect_client(&cfg)).await {
                Ok(Ok(c)) => Ok(c),
                Ok(Err(e)) => Err(PoolErr(e)),
                Err(_) => Err(PoolErr(format!(
                    "connect timed out after {}s to {}",
                    CONNECT_TIMEOUT.as_secs(),
                    cfg.server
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
                .map_err(|e| PoolErr(e.to_string()))?
                .into_row()
                .await
                .map_err(|e| PoolErr(e.to_string()))?;
            Ok(())
        }
    }

    fn has_broken(&self, _conn: &mut Self::Connection) -> bool {
        false
    }
}

async fn connect_client(cfg: &DataApiSqlConfig) -> Result<TiberiusClient, String> {
    let mut config = Config::new();
    let server = cfg.server.clone();
    if let Some((host, port)) = server.split_once(',') {
        config.host(host.trim());
        if let Ok(p) = port.trim().parse::<u16>() {
            config.port(p);
        }
    } else if let Some((host, instance)) = server.split_once('\\') {
        config.host(host.trim());
        config.instance_name(instance.trim());
    } else {
        config.host(server.trim());
    }
    config.database(&cfg.database);
    if cfg.encrypt {
        config.encryption(EncryptionLevel::Required);
    } else {
        config.encryption(EncryptionLevel::Off);
    }
    if cfg.trust_cert || !cfg.encrypt {
        config.trust_cert();
    }
    if let (Some(u), Some(p)) = (&cfg.user, &cfg.password) {
        config.authentication(AuthMethod::sql_server(u, p));
    } else {
        config.authentication(AuthMethod::Integrated);
    }

    let tcp = if server.contains('\\') && !server.contains(',') {
        TcpStream::connect_named(&config)
            .await
            .map_err(|e| e.to_string())?
    } else {
        TcpStream::connect(config.get_addr())
            .await
            .map_err(|e| e.to_string())?
    };
    tcp.set_nodelay(true).ok();
    Client::connect(config, tcp.compat_write())
        .await
        .map_err(|e| e.to_string())
}

fn column_to_json(row: &Row, idx: usize) -> Value {
    if let Ok(v) = row.try_get::<bool, _>(idx) {
        return v.map(|x| json!(x)).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<i32, _>(idx) {
        return v.map(|x| json!(x)).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<i64, _>(idx) {
        return v.map(|x| json!(x)).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<f64, _>(idx) {
        return v.map(|x| json!(x)).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<&str, _>(idx) {
        return v.map(|x| json!(x)).unwrap_or(Value::Null);
    }
    // UNIQUEIDENTIFIER — required for client_ref and similar opaque keys
    if let Ok(v) = row.try_get::<tiberius::Uuid, _>(idx) {
        return v.map(|x| json!(x.to_string())).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<chrono::NaiveDate, _>(idx) {
        return v
            .map(|x| json!(x.format("%Y-%m-%d").to_string()))
            .unwrap_or(Value::Null);
    }
    Value::Null
}

fn row_to_json(row: &Row) -> Value {
    let mut obj = serde_json::Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        obj.insert(col.name().to_string(), column_to_json(row, i));
    }
    Value::Object(obj)
}

pub struct DataApiSqlPool {
    pool: Pool<Manager>,
    semaphore: Semaphore,
}

impl DataApiSqlPool {
    pub async fn connect(cfg: DataApiSqlConfig) -> Result<Self, String> {
        let max_concurrency = cfg.max_concurrency.max(1);
        let pool_size = cfg.pool_size.max(1);
        let manager = Manager { cfg };
        let pool = Pool::builder()
            .max_size(pool_size)
            .connection_timeout(CHECKOUT_TIMEOUT)
            .build(manager)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Self {
            pool,
            semaphore: Semaphore::new(max_concurrency),
        })
    }

    /// Fail closed if SESSION_CONTEXT cannot be set (error surfaces from batch).
    /// Returns the first non-empty result set (common single-set procs).
    pub async fn exec_with_user_context(
        &self,
        user_id: &str,
        batch_sql: &str,
    ) -> Result<Vec<Value>, String> {
        let sets = self.exec_with_user_context_sets(user_id, batch_sql).await?;
        for set in sets {
            if !set.is_empty() {
                return Ok(set);
            }
        }
        Ok(Vec::new())
    }

    /// All non-empty result sets (e.g. GetPortfolioSummary summary + allocation).
    pub async fn exec_with_user_context_sets(
        &self,
        user_id: &str,
        batch_sql: &str,
    ) -> Result<Vec<Vec<Value>>, String> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|e| e.to_string())?;
        let mut conn = match self.pool.get().await {
            Ok(c) => c,
            Err(RunError::User(e)) => return Err(e.to_string()),
            Err(RunError::TimedOut) => {
                return Err(format!(
                    "pool checkout timed out after {}s",
                    CHECKOUT_TIMEOUT.as_secs()
                ))
            }
        };

        let safe_user = user_id.replace('\'', "''");
        let full = format!(
            "SET NOCOUNT ON;\n\
             EXEC sp_set_session_context @key=N'UserId', @value=N'{safe_user}', @read_only=0;\n\
             {batch_sql}"
        );

        let stream = conn
            .simple_query(full)
            .await
            .map_err(|e| format!("session context or query failed: {e}"))?;
        let results = stream
            .into_results()
            .await
            .map_err(|e| format!("result failed: {e}"))?;
        Ok(results
            .into_iter()
            .filter(|set| !set.is_empty())
            .map(|set| set.iter().map(row_to_json).collect())
            .collect())
    }

    pub async fn query_branches_for_principal(&self, principal: &str) -> Result<Vec<String>, String> {
        let safe = escape_sql_literal(principal);
        let local = escape_like(
            principal
                .rsplit('\\')
                .next()
                .unwrap_or(principal),
        );
        let sql = format!(
            r#"
SELECT DISTINCT BranchCode
FROM security.vw_PrincipalBranches
WHERE Email = N'{safe}'
   OR Partner = N'{safe}'
   OR Email LIKE N'%{local}%'
   OR Partner LIKE N'%{local}%'
ORDER BY BranchCode;
"#
        );
        let rows = self.exec_with_user_context(principal, &sql).await?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                r.get("BranchCode")
                    .or_else(|| r.get("branchCode"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .filter(|s| !s.is_empty())
            .collect())
    }

    /// Build a table-variable insert script for branches then call a proc body.
    pub fn branches_tvp_sql(branches: &[String]) -> String {
        let mut s = String::from("DECLARE @Branches ai.BranchList;\n");
        for b in branches {
            let safe = escape_sql_literal(b);
            s.push_str(&format!("INSERT INTO @Branches (BranchCode) VALUES (N'{safe}');\n"));
        }
        s
    }
}

fn escape_sql_literal(s: &str) -> String {
    s.replace('\'', "''")
}

/// Escape LIKE wildcards for SQL Server (`%`, `_`, `[`).
fn escape_like(s: &str) -> String {
    s.replace('\'', "''")
        .replace('[', "[[]")
        .replace('%', "[%]")
        .replace('_', "[_]")
}
