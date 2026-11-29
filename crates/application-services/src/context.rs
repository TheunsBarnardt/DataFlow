use anyhow::{anyhow, Result};
use botflow_storage::{self as storage};
use serde_json::{json, Value};

use crate::AppState;

impl AppState {
    pub async fn context_is_enabled(&self) -> Result<bool> {
        let raw = storage::get_context_settings_raw(&self.db).await?;
        Ok(raw
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    pub async fn get_context_settings(&self) -> Result<Value> {
        let raw = storage::get_context_settings_raw(&self.db).await?;
        let enabled = raw
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let preferences = storage::list_ai_preferences(&self.db).await?;
        Ok(json!({
            "enabled": enabled,
            "preferences": preferences,
            "maxPreferences": storage::MAX_PREFERENCES,
            "maxPreferenceChars": storage::MAX_PREFERENCE_CHARS,
        }))
    }

    pub async fn update_context_settings(&self, patch: Value) -> Result<Value> {
        let mut current = storage::get_context_settings_raw(&self.db).await?;
        if let Some(enabled) = patch.get("enabled").and_then(|v| v.as_bool()) {
            if let Some(obj) = current.as_object_mut() {
                obj.insert("enabled".into(), json!(enabled));
            }
        }
        let _ = storage::save_context_settings_raw(&self.db, current).await?;
        self.get_context_settings().await
    }

    pub async fn list_context_preferences(&self) -> Result<Vec<Value>> {
        storage::list_ai_preferences(&self.db).await
    }

    pub async fn create_context_preference(&self, text: &str) -> Result<Value> {
        storage::create_ai_preference(&self.db, text).await
    }

    pub async fn update_context_preference(&self, id: &str, text: &str) -> Result<Value> {
        storage::update_ai_preference(&self.db, id, text)
            .await?
            .ok_or_else(|| anyhow!("preference not found"))
    }

    pub async fn delete_context_preference(&self, id: &str) -> Result<bool> {
        storage::delete_ai_preference(&self.db, id).await
    }

    /// Preferences payload for MCP / assistant injection (empty when Context is off).
    pub async fn active_context_preferences(&self) -> Result<Value> {
        if !self.context_is_enabled().await? {
            return Ok(storage::preferences_payload(vec![]));
        }
        let prefs = self.list_context_preferences().await?;
        Ok(storage::preferences_payload(prefs))
    }

    pub async fn preference_instruction_block(&self) -> Result<String> {
        if !self.context_is_enabled().await? {
            return Ok(String::new());
        }
        let prefs = self.list_context_preferences().await?;
        let texts = storage::preference_texts(&prefs);
        if texts.is_empty() {
            return Ok(String::new());
        }
        let mut block = String::from(
            "\n\nInstance preferences (apply unless the user explicitly overrides):\n",
        );
        for t in texts {
            block.push_str("- ");
            block.push_str(&t);
            block.push('\n');
        }
        Ok(block)
    }
}
