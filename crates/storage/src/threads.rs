use anyhow::Result;
use chrono::{DateTime, Utc};
use futures::TryStreamExt;
use mongodb::bson::{doc, oid::ObjectId, Bson, Document};
use serde::{Deserialize, Serialize};

use crate::{from_doc, id_filter, normalize_dt_field, to_doc, Db};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMessage {
    pub id: String,
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDoc {
    #[serde(rename = "_id", skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default = "default_thread_title")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    #[serde(default)]
    pub messages: Vec<ThreadMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
}

fn default_thread_title() -> String {
    "New chat".into()
}

fn normalize_thread_document(mut doc: Document) -> Document {
    if let Some(id) = doc.remove("_id") {
        let s = match id {
            Bson::ObjectId(oid) => oid.to_hex(),
            Bson::String(s) => s,
            other => other.to_string(),
        };
        doc.insert("_id", s);
    }
    if let Some(Bson::ObjectId(oid)) = doc.get("workflowId").cloned() {
        doc.insert("workflowId", oid.to_hex());
    }
    normalize_dt_field(&mut doc, "createdAt");
    normalize_dt_field(&mut doc, "updatedAt");
    if let Some(Bson::Array(msgs)) = doc.get_mut("messages") {
        for entry in msgs.iter_mut() {
            if let Bson::Document(d) = entry {
                normalize_dt_field(d, "createdAt");
            }
        }
    }
    doc
}

fn parse_thread_doc(doc: Document) -> Result<ThreadDoc> {
    let normalized = normalize_thread_document(doc);
    from_doc(normalized.clone()).or_else(|e| {
        let json: serde_json::Value = mongodb::bson::from_document(normalized)?;
        serde_json::from_value(json).map_err(|e2| anyhow::anyhow!("thread decode: {e}; {e2}"))
    })
}

pub async fn list_threads(
    db: &Db,
    workflow_id: Option<&str>,
    created_by: &str,
) -> Result<Vec<ThreadDoc>> {
    // With a workflow id: that method's chats only. Without: all of this user's
    // conversations (Home). Chats are always private to their creator.
    let mut filter = match workflow_id {
        Some(wid) if !wid.is_empty() => doc! { "workflowId": wid },
        _ => doc! {},
    };
    filter.insert("createdBy", created_by);
    let mut cursor = db
        .threads
        .find(filter)
        .sort(doc! { "updatedAt": -1 })
        .await?;
    let mut out = Vec::new();
    while let Some(doc) = cursor.try_next().await? {
        out.push(parse_thread_doc(doc)?);
    }
    Ok(out)
}

pub async fn get_thread(db: &Db, id: &str) -> Result<Option<ThreadDoc>> {
    let Some(doc) = db.threads.find_one(id_filter(id)).await? else {
        return Ok(None);
    };
    Ok(Some(parse_thread_doc(doc)?))
}

pub async fn insert_thread(db: &Db, mut thread: ThreadDoc) -> Result<ThreadDoc> {
    let now = Utc::now();
    thread.created_at = Some(now);
    thread.updated_at = Some(now);
    if thread.title.trim().is_empty() {
        thread.title = default_thread_title();
    }
    let mut doc = to_doc(&thread)?;
    doc.remove("_id");
    let res = db.threads.insert_one(doc).await?;
    thread.id = match res.inserted_id {
        Bson::ObjectId(oid) => Some(oid.to_hex()),
        Bson::String(s) => Some(s),
        other => Some(other.to_string()),
    };
    Ok(thread)
}

pub async fn replace_thread(db: &Db, id: &str, mut thread: ThreadDoc) -> Result<Option<ThreadDoc>> {
    thread.updated_at = Some(Utc::now());
    thread.id = Some(id.to_string());
    let mut doc = to_doc(&thread)?;
    doc.remove("_id");
    let res = db
        .threads
        .find_one_and_replace(id_filter(id), doc)
        .await?;
    Ok(res.map(|_| thread))
}

pub async fn delete_thread(db: &Db, id: &str) -> Result<bool> {
    let res = db.threads.delete_one(id_filter(id)).await?;
    Ok(res.deleted_count > 0)
}

pub fn new_message(role: impl Into<String>, content: impl Into<String>) -> ThreadMessage {
    ThreadMessage {
        id: uuid::Uuid::new_v4().to_string(),
        role: role.into(),
        content: content.into(),
        tool_name: None,
        created_at: Some(Utc::now()),
    }
}

pub fn new_tool_message(tool_name: impl Into<String>, content: impl Into<String>) -> ThreadMessage {
    ThreadMessage {
        id: uuid::Uuid::new_v4().to_string(),
        role: "tool".into(),
        content: content.into(),
        tool_name: Some(tool_name.into()),
        created_at: Some(Utc::now()),
    }
}

#[allow(dead_code)]
pub fn ensure_object_id_string(id: &str) -> String {
    ObjectId::parse_str(id)
        .map(|o| o.to_hex())
        .unwrap_or_else(|_| id.to_string())
}
