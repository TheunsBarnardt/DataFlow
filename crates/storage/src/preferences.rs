use anyhow::{anyhow, Result};
use chrono::Utc;
use futures::TryStreamExt;
use mongodb::bson::{doc, Document};
use mongodb::Collection;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{botflow_db, document_to_json, Db};

pub const MAX_PREFERENCE_CHARS: usize = 2000;
pub const MAX_PREFERENCES: usize = 50;

fn preferences_coll(db: &Db) -> Collection<Document> {
    botflow_db(db).collection::<Document>("ai_preferences")
}

fn public_pref(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        if let Some(id) = obj.remove("_id").or_else(|| obj.get("id").cloned()) {
            obj.insert("id".into(), id);
        }
    }
    value
}

pub async fn list_ai_preferences(db: &Db) -> Result<Vec<Value>> {
    let mut cursor = preferences_coll(db)
        .find(doc! {})
        .sort(doc! { "createdAt": 1 })
        .await?;
    let mut out = Vec::new();
    while let Some(doc) = cursor.try_next().await? {
        out.push(public_pref(document_to_json(doc)?));
    }
    Ok(out)
}

pub async fn get_ai_preference(db: &Db, id: &str) -> Result<Option<Value>> {
    let doc = preferences_coll(db)
        .find_one(doc! { "$or": [ { "id": id }, { "_id": id } ] })
        .await?;
    Ok(doc.map(|d| public_pref(document_to_json(d).unwrap_or(Value::Null))))
}

pub async fn create_ai_preference(db: &Db, text: &str) -> Result<Value> {
    let content = text.trim();
    if content.is_empty() {
        return Err(anyhow!("preference text is required"));
    }
    if content.chars().count() > MAX_PREFERENCE_CHARS {
        return Err(anyhow!(
            "preference must be at most {MAX_PREFERENCE_CHARS} characters"
        ));
    }
    let existing = list_ai_preferences(db).await?;
    if existing.len() >= MAX_PREFERENCES {
        return Err(anyhow!("at most {MAX_PREFERENCES} preferences allowed"));
    }
    let lower = content.to_lowercase();
    if existing.iter().any(|p| {
        p.get("text")
            .and_then(|t| t.as_str())
            .map(|t| t.trim().to_lowercase() == lower)
            .unwrap_or(false)
    }) {
        return Err(anyhow!("a preference with the same text already exists"));
    }

    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let doc = doc! {
        "_id": &id,
        "id": &id,
        "text": content,
        "scope": "instance",
        "createdAt": &now,
        "updatedAt": &now,
    };
    preferences_coll(db).insert_one(doc.clone()).await?;
    Ok(public_pref(document_to_json(doc)?))
}

pub async fn update_ai_preference(db: &Db, id: &str, text: &str) -> Result<Option<Value>> {
    let content = text.trim();
    if content.is_empty() {
        return Err(anyhow!("preference text is required"));
    }
    if content.chars().count() > MAX_PREFERENCE_CHARS {
        return Err(anyhow!(
            "preference must be at most {MAX_PREFERENCE_CHARS} characters"
        ));
    }
    let existing = list_ai_preferences(db).await?;
    let lower = content.to_lowercase();
    if existing.iter().any(|p| {
        let pid = p
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        pid != id
            && p.get("text")
                .and_then(|t| t.as_str())
                .map(|t| t.trim().to_lowercase() == lower)
                .unwrap_or(false)
    }) {
        return Err(anyhow!("a preference with the same text already exists"));
    }

    let now = Utc::now().to_rfc3339();
    let res = preferences_coll(db)
        .update_one(
            doc! { "$or": [ { "id": id }, { "_id": id } ] },
            doc! { "$set": { "text": content, "updatedAt": now } },
        )
        .await?;
    if res.matched_count == 0 {
        return Ok(None);
    }
    get_ai_preference(db, id).await
}

pub async fn delete_ai_preference(db: &Db, id: &str) -> Result<bool> {
    Ok(preferences_coll(db)
        .delete_one(doc! { "$or": [ { "id": id }, { "_id": id } ] })
        .await?
        .deleted_count
        > 0)
}

pub fn preference_texts(prefs: &[Value]) -> Vec<String> {
    prefs
        .iter()
        .filter_map(|p| p.get("text").and_then(|t| t.as_str()).map(|s| s.to_string()))
        .collect()
}

pub fn preferences_payload(prefs: Vec<Value>) -> Value {
    let has = !prefs.is_empty();
    json!({
        "hasPreferences": has,
        "preferences": prefs,
        "count": prefs.len(),
    })
}
