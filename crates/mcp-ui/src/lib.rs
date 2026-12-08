//! MCP Apps / MCP-UI helpers shared by the MCP server and the studio Agent chat.
//!
//! The crate is intentionally tiny and wasm-safe (only `serde_json`) so the web
//! studio can render the exact same `ui://` HTML that external MCP hosts
//! (Claude, Cursor, ...) receive from `resources/read`.

use serde_json::{json, Map, Value};

/// Resource URI of the styled table viewer.
pub const TABLE_RESOURCE_URI: &str = "ui://otto1890/table";
/// MCP Apps MIME type for HTML views.
pub const TABLE_MIME: &str = "text/html;profile=mcp-app";
/// Self-contained HTML (inline CSS + JS, strict CSP).
pub const TABLE_HTML: &str = include_str!("table.html");

/// Maximum rows / columns / characters per cell forwarded to the viewer.
pub const MAX_ROWS: usize = 500;
pub const MAX_COLUMNS: usize = 50;
pub const MAX_CELL_CHARS: usize = 2_000;

const SEARCH_KEYS: &[&str] = &["rows", "items", "data", "results", "records", "output", "result"];
const MAX_DEPTH: usize = 4;

/// Tools whose results can be shown with the table viewer.
pub fn ui_resource_uri_for_tool(tool: &str) -> Option<&'static str> {
    match tool {
        "execute_workflow" | "test_run" => Some(TABLE_RESOURCE_URI),
        _ => None,
    }
}

/// `_meta` block for `tools/list` (MCP Apps key plus the legacy MCP-UI key).
pub fn tool_meta(tool: &str) -> Option<Value> {
    let uri = ui_resource_uri_for_tool(tool)?;
    Some(json!({
        "ui": { "resourceUri": uri },
        "ui/resourceUri": uri,
    }))
}

/// `resources/list` entry.
pub fn table_resource_descriptor() -> Value {
    json!({
        "uri": TABLE_RESOURCE_URI,
        "name": "otto1890_table",
        "title": "Otto1890 table viewer",
        "description": "Styled, sortable table for workflow run results.",
        "mimeType": TABLE_MIME,
    })
}

/// `resources/read` content for [`TABLE_RESOURCE_URI`].
pub fn table_resource_contents() -> Value {
    json!({
        "uri": TABLE_RESOURCE_URI,
        "mimeType": TABLE_MIME,
        "text": TABLE_HTML,
        "_meta": {
            "ui": {
                "csp": { "connectDomains": [], "resourceDomains": [] },
                "prefersBorder": true,
            }
        }
    })
}

/// Normalised payload attached to tool results: `{ resourceUri, table }`.
pub fn ui_payload(output: &Value) -> Option<Value> {
    let table = table_from_output(output)?;
    Some(json!({ "resourceUri": TABLE_RESOURCE_URI, "table": table }))
}

/// Find the first array of objects inside `output` and normalise it to
/// `{ columns, rows, total, truncated }` (rows are arrays aligned to columns).
pub fn table_from_output(output: &Value) -> Option<Value> {
    // Prefer Respond-to-API message `{ status, body }` so status (e.g. 200) leads each row.
    if let Some(table) = table_from_respond_message(output) {
        return Some(table);
    }
    let rows = find_object_rows(output, 0)?;
    rows_to_table(rows, None)
}

/// When `output` is a Respond message (`{ status, body }` or full `{ respond, status, body }`),
/// expand `body` into table rows and prefix each with `status`.
fn table_from_respond_message(output: &Value) -> Option<Value> {
    let msg = match output {
        Value::Array(items) => items.iter().rev().find_map(as_respond_message),
        other => as_respond_message(other),
    }?;
    let status = msg
        .get("status")
        .or_else(|| msg.get("statusCode"))
        .cloned()
        .unwrap_or_else(|| json!(200));
    let body = msg.get("body").cloned().unwrap_or(Value::Null);
    let entries: Vec<Value> = match body {
        Value::Array(arr) if arr.is_empty() => vec![json!({})],
        Value::Array(arr) if arr.iter().take(5).all(|x| x.is_object()) => arr,
        Value::Object(m) => vec![Value::Object(m)],
        other => vec![json!({ "value": other })],
    };
    let rows: Vec<Value> = entries
        .into_iter()
        .map(|entry| {
            let mut row = match entry {
                Value::Object(m) => m,
                other => {
                    let mut m = Map::new();
                    m.insert("value".into(), other);
                    m
                }
            };
            row.entry("status".to_string())
                .or_insert_with(|| status.clone());
            Value::Object(row)
        })
        .collect();
    rows_to_table(&rows, Some("status"))
}

fn as_respond_message(v: &Value) -> Option<&Map<String, Value>> {
    let map = v.as_object()?;
    let is_respond = map.get("respond").and_then(|r| r.as_bool()) == Some(true)
        || (map.contains_key("body")
            && (map.contains_key("status") || map.contains_key("statusCode")));
    is_respond.then_some(map)
}

fn rows_to_table(rows: &[Value], lead_column: Option<&str>) -> Option<Value> {
    let total = rows.len();

    let mut columns: Vec<String> = Vec::new();
    for row in rows.iter().take(MAX_ROWS) {
        if let Some(obj) = row.as_object() {
            for k in obj.keys() {
                if !columns.iter().any(|c| c == k) {
                    if columns.len() >= MAX_COLUMNS {
                        break;
                    }
                    columns.push(k.clone());
                }
            }
        }
    }
    if columns.is_empty() {
        return None;
    }
    if let Some(lead) = lead_column {
        if let Some(pos) = columns.iter().position(|c| c == lead) {
            let col = columns.remove(pos);
            columns.insert(0, col);
        }
    }

    let out_rows: Vec<Value> = rows
        .iter()
        .take(MAX_ROWS)
        .map(|row| {
            let obj = row.as_object();
            Value::Array(
                columns
                    .iter()
                    .map(|c| normalise_cell(obj.and_then(|o| o.get(c))))
                    .collect(),
            )
        })
        .collect();

    let truncated = total > MAX_ROWS;
    Some(json!({
        "columns": columns,
        "rows": out_rows,
        "total": total,
        "truncated": truncated,
    }))
}

fn find_object_rows(v: &Value, depth: usize) -> Option<&Vec<Value>> {
    match v {
        Value::Array(a) => {
            if !a.is_empty() && a.iter().take(5).all(|x| x.is_object()) {
                Some(a)
            } else {
                None
            }
        }
        Value::Object(map) if depth < MAX_DEPTH => {
            for key in SEARCH_KEYS {
                if let Some(found) = map.get(*key).and_then(|c| find_object_rows(c, depth + 1)) {
                    return Some(found);
                }
            }
            for (k, child) in map {
                if SEARCH_KEYS.contains(&k.as_str()) {
                    continue;
                }
                if let Some(found) = find_object_rows(child, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn normalise_cell(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Number(n)) => Value::Number(n.clone()),
        Some(Value::Bool(b)) => Value::String(b.to_string()),
        Some(Value::String(s)) => Value::String(truncate_chars(s)),
        Some(other) => Value::String(truncate_chars(&other.to_string())),
    }
}

fn truncate_chars(s: &str) -> String {
    if s.chars().count() <= MAX_CELL_CHARS {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(MAX_CELL_CHARS).collect();
        t.push('…');
        t
    }
}

/// Build a `structuredContent` object for MCP `tools/call` results.
pub fn structured_content(output: &Value) -> Option<Value> {
    let table = table_from_output(output)?;
    let mut m = Map::new();
    m.insert("table".into(), table);
    Some(Value::Object(m))
}

/// HTML for a sandboxed `iframe srcdoc`: the table viewer with the tool result
/// and optional theme CSS (`:root { --bg: ...; }`) injected.
pub fn render_srcdoc(table: &Value, theme_css: &str) -> String {
    let data = json!({ "table": table }).to_string();
    let data = escape_for_script(&data);
    let theme: String = theme_css.chars().filter(|c| *c != '<' && *c != '>').collect();

    let mut html = TABLE_HTML.replacen(
        "</head>",
        &format!("<style>{theme}</style>\n</head>"),
        1,
    );
    html = html.replacen(
        "<script>",
        &format!("<script>window.__MCP_TOOL_RESULT__={data};</script>\n<script>"),
        1,
    );
    html
}

fn escape_for_script(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_array_of_objects() {
        let v = json!([{ "id": 1, "name": "a" }, { "id": 2, "name": "b", "extra": true }]);
        let t = table_from_output(&v).unwrap();
        // Column order depends on serde_json's `preserve_order` feature, so look up by name.
        let cols: Vec<&str> = t["columns"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
        assert_eq!(cols.len(), 3);
        let idx = |n: &str| cols.iter().position(|c| *c == n).unwrap();
        assert_eq!(t["rows"][0][idx("id")], json!(1));
        assert_eq!(t["rows"][0][idx("name")], json!("a"));
        assert_eq!(t["rows"][0][idx("extra")], Value::Null);
        assert_eq!(t["rows"][1][idx("extra")], json!("true"));
        assert_eq!(t["total"], 2);
        assert_eq!(t["truncated"], false);
    }

    #[test]
    fn nested_under_known_keys() {
        let v = json!({ "status": "ok", "output": { "meta": 1, "rows": [{ "x": 1 }] } });
        let t = table_from_output(&v).unwrap();
        assert_eq!(t["columns"], json!(["x"]));
    }

    #[test]
    fn respond_message_includes_status() {
        let v = json!({
            "status": 200,
            "body": [{ "client_ref": "a" }, { "client_ref": "b", "name": "Bob" }]
        });
        let t = table_from_output(&v).unwrap();
        let cols: Vec<&str> = t["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap())
            .collect();
        assert_eq!(cols[0], "status");
        assert!(cols.iter().any(|c| *c == "client_ref"));
        let status_idx = cols.iter().position(|c| *c == "status").unwrap();
        assert_eq!(t["rows"][0][status_idx], json!(200));
        assert_eq!(t["rows"][1][status_idx], json!(200));
        assert_eq!(t["total"], 2);
    }

    #[test]
    fn respond_wrapper_array_includes_status() {
        let v = json!([{
            "respond": true,
            "status": 201,
            "statusCode": 201,
            "body": [{ "id": 1 }]
        }]);
        let t = table_from_output(&v).unwrap();
        assert_eq!(t["columns"][0], "status");
        assert_eq!(t["rows"][0][0], json!(201));
    }

    #[test]
    fn nested_values_are_stringified() {
        let v = json!([{ "a": { "b": 1 }, "c": [1, 2] }]);
        let t = table_from_output(&v).unwrap();
        assert_eq!(t["rows"][0], json!(["{\"b\":1}", "[1,2]"]));
    }

    #[test]
    fn truncates_rows() {
        let rows: Vec<Value> = (0..MAX_ROWS + 10).map(|i| json!({ "i": i })).collect();
        let t = table_from_output(&Value::Array(rows)).unwrap();
        assert_eq!(t["rows"].as_array().unwrap().len(), MAX_ROWS);
        assert_eq!(t["total"], MAX_ROWS + 10);
        assert_eq!(t["truncated"], true);
    }

    #[test]
    fn empty_or_scalar_is_none() {
        assert!(table_from_output(&json!([])).is_none());
        assert!(table_from_output(&json!({ "a": 1 })).is_none());
        assert!(table_from_output(&json!([1, 2, 3])).is_none());
        assert!(table_from_output(&json!([{}])).is_none());
    }

    #[test]
    fn tool_meta_only_for_ui_tools() {
        assert!(tool_meta("execute_workflow").is_some());
        assert!(tool_meta("test_run").is_some());
        assert!(tool_meta("search_workflows").is_none());
        let m = tool_meta("execute_workflow").unwrap();
        assert_eq!(m["ui"]["resourceUri"], TABLE_RESOURCE_URI);
    }

    #[test]
    fn template_is_safe() {
        assert!(TABLE_HTML.contains("Content-Security-Policy"));
        assert!(TABLE_HTML.contains("default-src 'none'"));
        assert!(!TABLE_HTML.contains("innerHTML"));
        assert!(!TABLE_HTML.contains("eval("));
    }

    #[test]
    fn srcdoc_injects_escaped_data() {
        let table = json!({ "columns": ["a"], "rows": [["</script><b>x"]], "total": 1, "truncated": false });
        let html = render_srcdoc(&table, ":root{--bg:#000;}</style>");
        assert!(html.contains("window.__MCP_TOOL_RESULT__="));
        assert!(!html.contains("</script><b>"));
        assert!(html.contains("\\u003c/script"));
        assert!(html.contains("--bg:#000;"));
        // injected data script must come before the viewer script
        let inj = html.find("__MCP_TOOL_RESULT__=").unwrap();
        let viewer = html.find("var root").unwrap();
        assert!(inj < viewer);
    }
}
