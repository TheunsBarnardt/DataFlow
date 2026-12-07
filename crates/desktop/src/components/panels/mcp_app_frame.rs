//! MCP Apps / MCP-UI host for the Agent chat: renders the shared `ui://otto1890/table`
//! view (same HTML an external MCP host gets from `resources/read`) in a sandboxed iframe.

use dioxus::prelude::*;
use serde_json::Value;

/// Theme overrides so the viewer blends into the chat card.
const THEME_CSS: &str = ":root{--bg:transparent;}html,body{background:transparent;}";

/// Extract the normalised table (`{ columns, rows, total, truncated }`) from a tool result
/// JSON string produced by the engine (`{ "ui": { "table": ... } }`).
pub fn table_from_tool_content(content: &str) -> Option<Value> {
    if !content.contains("\"ui\"") {
        return None;
    }
    let v: Value = serde_json::from_str(content).ok()?;
    let table = v.get("ui")?.get("table")?;
    let cols = table.get("columns")?.as_array()?;
    let rows = table.get("rows")?.as_array()?;
    if cols.is_empty() || rows.is_empty() {
        return None;
    }
    Some(table.clone())
}

fn frame_height_px(table: &Value) -> u32 {
    let rows = table
        .get("rows")
        .and_then(|r| r.as_array())
        .map(|r| r.len())
        .unwrap_or(0) as u32;
    // header + footer + up to ~10 visible rows (the viewer scrolls beyond that).
    (rows.min(10) * 30 + 84).clamp(120, 420)
}

/// Sandboxed iframe host. Scripts may run, but the frame has an opaque origin (no
/// `allow-same-origin`), no network (CSP in the template) and no access to the studio.
#[component]
pub fn McpAppFrame(table: Value) -> Element {
    let html = botflow_mcp_ui::render_srcdoc(&table, THEME_CSS);
    let height = frame_height_px(&table);
    rsx! {
        div { class: "ml-6 w-full max-w-full overflow-hidden rounded-md border bg-card",
            iframe {
                // `sandbox` must be set before the document loads.
                "sandbox": "allow-scripts",
                title: "Workflow result table",
                srcdoc: "{html}",
                class: "block w-full border-0",
                style: "height: {height}px;",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_table_from_tool_content() {
        let c = json!({
            "ok": true,
            "ui": { "table": { "columns": ["a"], "rows": [[1]], "total": 1, "truncated": false } }
        })
        .to_string();
        assert!(table_from_tool_content(&c).is_some());
    }

    #[test]
    fn ignores_non_ui_content() {
        assert!(table_from_tool_content("{\"ok\":true}").is_none());
        assert!(table_from_tool_content("not json \"ui\"").is_none());
        let empty = json!({ "ui": { "table": { "columns": ["a"], "rows": [] } } }).to_string();
        assert!(table_from_tool_content(&empty).is_none());
    }

    #[test]
    fn height_is_clamped() {
        assert_eq!(frame_height_px(&json!({ "rows": [] })), 120);
        let many: Vec<Value> = (0..100).map(|i| json!([i])).collect();
        assert_eq!(frame_height_px(&json!({ "rows": many })), 384);
    }
}
