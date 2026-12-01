//! Detect Data Api–style API projects (kind / settings block).

use serde_json::Value;

pub fn is_data_api_project(project: &Value) -> bool {
    if project.get("kind").and_then(|v| v.as_str()) == Some("dataApi") {
        return true;
    }
    project
        .pointer("/enhancements/dataApi")
        .map(|v| v.is_object() || v.as_bool() == Some(true))
        .unwrap_or(false)
        || project.get("dataApi").map(|v| v.is_object()).unwrap_or(false)
}
