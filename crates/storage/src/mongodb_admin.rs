//! MongoDB status, logical backup, and restore for environment transfers.

use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use futures::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    Client, Database,
};
use serde_json::{json, Map, Value};

use crate::{botflow_db, Db};

const BACKUP_FORMAT: &str = "botflow-mongo-backup";
const BACKUP_VERSION: u32 = 1;

/// Collections skipped by default (operational noise). Still included when requested.
pub const DEFAULT_EXCLUDE: &[&str] = &["runs", "audit_events", "jobs", "workers"];

fn mask_mongo_uri(uri: &str) -> String {
    // mongodb://user:pass@host → mongodb://user:***@host
    if let Some(scheme_end) = uri.find("://") {
        let scheme = &uri[..scheme_end + 3];
        let rest = &uri[scheme_end + 3..];
        if let Some(at) = rest.find('@') {
            let creds = &rest[..at];
            let host = &rest[at..];
            if let Some(colon) = creds.find(':') {
                return format!("{scheme}{}:***{host}", &creds[..colon]);
            }
        }
    }
    uri.to_string()
}

fn database_name_from_uri(uri: &str) -> String {
    // Prefer path after host; fall back to botflow.
    if let Some(after_scheme) = uri.split("://").nth(1) {
        let without_query = after_scheme.split('?').next().unwrap_or(after_scheme);
        if let Some(slash) = without_query.find('/') {
            let name = without_query[slash + 1..].trim();
            if !name.is_empty() {
                return name.to_string();
            }
        }
    }
    "botflow".into()
}

async fn open_database(uri: &str, allow_invalid_certs: bool) -> Result<(Client, Database, String)> {
    let client = crate::mongo_tls::connect_client(uri, allow_invalid_certs).await?;
    let name = client
        .default_database()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|| database_name_from_uri(uri));
    let db = client.database(&name);
    // Lightweight ping
    db.run_command(doc! { "ping": 1 }).await.context("mongodb ping")?;
    Ok((client, db, name))
}

fn current_uri() -> String {
    std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://127.0.0.1:27017/botflow".into())
}

pub async fn mongodb_status(db: &Db) -> Result<Value> {
    let uri = current_uri();
    let database = botflow_db(db);
    let names = database
        .list_collection_names()
        .await
        .context("list collections")?;
    let mut collections = Vec::new();
    for name in names {
        if name.starts_with("system.") {
            continue;
        }
        let count = database
            .collection::<Document>(&name)
            .count_documents(doc! {})
            .await
            .unwrap_or(0);
        collections.push(json!({
            "name": name,
            "count": count,
        }));
    }
    collections.sort_by(|a, b| {
        a.get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .cmp(b.get("name").and_then(|v| v.as_str()).unwrap_or(""))
    });

    Ok(json!({
        "uriMasked": mask_mongo_uri(&uri),
        "database": database.name(),
        "connected": true,
        "collections": collections,
        "credentialsKeySet": std::env::var("CREDENTIALS_KEY").ok().filter(|s| !s.trim().is_empty()).is_some(),
        "defaultExclude": DEFAULT_EXCLUDE,
        "guidance": "Backup locally, then restore into prod (or set a target URI on restore). Keep CREDENTIALS_KEY identical so encrypted credentials decrypt after transfer. Updating the connection URI writes server.env and requires a restart.",
    }))
}

pub async fn test_mongo_uri(uri: &str, allow_invalid_certs: bool) -> Result<Value> {
    let uri = uri.trim();
    if uri.is_empty() {
        return Err(anyhow!("uri is required"));
    }
    let (_client, db, name) = open_database(uri, allow_invalid_certs).await?;
    let names = db.list_collection_names().await.unwrap_or_default();
    let mut collections = Vec::new();
    for n in names.into_iter().filter(|n| !n.starts_with("system.")) {
        let count = db
            .collection::<Document>(&n)
            .count_documents(doc! {})
            .await
            .unwrap_or(0);
        collections.push(json!({ "name": n, "count": count }));
    }
    Ok(json!({
        "ok": true,
        "uriMasked": mask_mongo_uri(uri),
        "database": name,
        "collections": collections,
    }))
}

#[derive(Debug, Clone)]
pub struct BackupOptions {
    pub include_runs: bool,
    pub include_audit: bool,
    pub include_jobs: bool,
}

impl Default for BackupOptions {
    fn default() -> Self {
        Self {
            include_runs: false,
            include_audit: false,
            include_jobs: false,
        }
    }
}

fn should_skip(name: &str, opts: &BackupOptions) -> bool {
    if name.starts_with("system.") {
        return true;
    }
    match name {
        "runs" => !opts.include_runs,
        "audit_events" => !opts.include_audit,
        "jobs" | "workers" => !opts.include_jobs,
        _ => false,
    }
}

fn document_to_json(doc: Document) -> Result<Value> {
    let bson = Bson::Document(doc);
    let v = mongodb::bson::from_bson::<Value>(bson).context("bson to json")?;
    Ok(v)
}

fn json_to_document(value: &Value) -> Result<Document> {
    let bson = mongodb::bson::to_bson(value).context("json to bson")?;
    match bson {
        Bson::Document(d) => Ok(d),
        _ => Err(anyhow!("document must be a JSON object")),
    }
}

pub async fn create_backup(db: &Db, opts: BackupOptions) -> Result<Value> {
    let uri = current_uri();
    let database = botflow_db(db);
    let names = database
        .list_collection_names()
        .await
        .context("list collections")?;

    let mut collections = Map::new();
    let mut document_count = 0u64;
    let mut included = Vec::new();

    for name in names {
        if should_skip(&name, &opts) {
            continue;
        }
        let coll = database.collection::<Document>(&name);
        let mut cursor = coll.find(doc! {}).await.context("find")?;
        let mut docs = Vec::new();
        while let Some(doc) = cursor.try_next().await.context("cursor")? {
            docs.push(document_to_json(doc)?);
        }
        document_count += docs.len() as u64;
        included.push(json!({ "name": name, "count": docs.len() }));
        collections.insert(name, Value::Array(docs));
    }

    let created_at = Utc::now().to_rfc3339();
    let archive = json!({
        "format": BACKUP_FORMAT,
        "version": BACKUP_VERSION,
        "createdAt": created_at,
        "sourceDatabase": database.name(),
        "sourceUriMasked": mask_mongo_uri(&uri),
        "options": {
            "includeRuns": opts.include_runs,
            "includeAudit": opts.include_audit,
            "includeJobs": opts.include_jobs,
        },
        "collections": collections,
    });

    let archive_text = serde_json::to_string(&archive)?;
    let filename = format!(
        "botflow-mongo-backup-{}.json",
        Utc::now().format("%Y%m%d-%H%M%S")
    );

    Ok(json!({
        "filename": filename,
        "createdAt": created_at,
        "documentCount": document_count,
        "collections": included,
        "archive": archive,
        "archiveText": archive_text,
        "bytes": archive_text.len(),
    }))
}

#[derive(Debug, Clone)]
pub struct RestoreOptions {
    pub mode: RestoreMode,
    /// When set, restore into this URI instead of the live Db.
    pub target_uri: Option<String>,
    /// Skip TLS certificate validation for `target_uri` (self-signed servers).
    pub allow_invalid_certs: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreMode {
    /// Insert/replace by `_id` without dropping other docs.
    Merge,
    /// Drop each restored collection first, then insert.
    Replace,
}

impl RestoreMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "merge" => Ok(Self::Merge),
            "replace" => Ok(Self::Replace),
            _ => Err(anyhow!("mode must be merge or replace")),
        }
    }
}

fn parse_archive(archive: &Value) -> Result<&Map<String, Value>> {
    let format = archive
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if format != BACKUP_FORMAT {
        return Err(anyhow!(
            "unsupported backup format (expected {BACKUP_FORMAT})"
        ));
    }
    archive
        .get("collections")
        .and_then(|v| v.as_object())
        .ok_or_else(|| anyhow!("backup missing collections"))
}

async fn restore_into_database(
    database: &Database,
    collections: &Map<String, Value>,
    mode: RestoreMode,
) -> Result<Value> {
    let mut restored = Vec::new();
    for (name, docs_val) in collections {
        if name.starts_with("system.") {
            continue;
        }
        let docs = docs_val
            .as_array()
            .ok_or_else(|| anyhow!("collection {name} is not an array"))?;
        let coll = database.collection::<Document>(name);
        if mode == RestoreMode::Replace {
            let _ = coll.drop().await;
        }

        let mut inserted = 0u64;
        let mut upserted = 0u64;
        for doc_json in docs {
            let document = json_to_document(doc_json)?;
            match mode {
                RestoreMode::Replace => {
                    coll.insert_one(document).await.context("insert")?;
                    inserted += 1;
                }
                RestoreMode::Merge => {
                    if let Some(id) = document.get("_id").cloned() {
                        let filter = doc! { "_id": id };
                        let res = coll
                            .replace_one(filter, document)
                            .upsert(true)
                            .await
                            .context("upsert")?;
                        if res.upserted_id.is_some() {
                            upserted += 1;
                        } else {
                            inserted += 1; // matched/replaced
                        }
                    } else {
                        coll.insert_one(document).await.context("insert")?;
                        inserted += 1;
                    }
                }
            }
        }
        restored.push(json!({
            "name": name,
            "documents": docs.len(),
            "written": inserted + upserted,
        }));
    }
    Ok(json!({ "restored": restored }))
}

pub async fn restore_backup(db: &Db, archive: &Value, opts: RestoreOptions) -> Result<Value> {
    let collections = parse_archive(archive)?;
    let result = if let Some(uri) = opts.target_uri.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        let (_client, database, name) = open_database(uri, opts.allow_invalid_certs).await?;
        let mut out = restore_into_database(&database, collections, opts.mode).await?;
        if let Some(obj) = out.as_object_mut() {
            obj.insert("targetDatabase".into(), json!(name));
            obj.insert("targetUriMasked".into(), json!(mask_mongo_uri(uri)));
        }
        out
    } else {
        let database = botflow_db(db);
        let mut out = restore_into_database(&database, collections, opts.mode).await?;
        if let Some(obj) = out.as_object_mut() {
            obj.insert("targetDatabase".into(), json!(database.name()));
            obj.insert(
                "targetUriMasked".into(),
                json!(mask_mongo_uri(&current_uri())),
            );
        }
        out
    };

    Ok(json!({
        "ok": true,
        "mode": match opts.mode {
            RestoreMode::Merge => "merge",
            RestoreMode::Replace => "replace",
        },
        "result": result,
        "note": "Encrypted credentials require the same CREDENTIALS_KEY on the target environment.",
    }))
}
