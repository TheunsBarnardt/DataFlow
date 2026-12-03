//! n8n Convert to File — operations mirrored from
//! `packages/nodes-base/nodes/Files/ConvertToFile`.

use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeResult, PortDef,
};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::sync::Arc;

use crate::form_trigger::{binary_file_entry, file_extension};

fn meta() -> NodeMetadata {
    NodeMetadata {
        type_name: "convertToFile".into(),
        display_name: "Convert to File".into(),
        category: "files".into(),
        description: "Convert JSON data to binary data".into(),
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

fn param_str<'a>(params: &'a Value, key: &str, default: &'a str) -> &'a str {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
}

fn param_bool(params: &Value, key: &str, default: bool) -> bool {
    params
        .get(key)
        .and_then(|v| v.as_bool())
        .or_else(|| {
            params
                .get("options")
                .and_then(|o| o.get(key))
                .and_then(|v| v.as_bool())
        })
        .unwrap_or(default)
}

fn options_str<'a>(params: &'a Value, key: &str, default: &'a str) -> &'a str {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            params
                .get("options")
                .and_then(|o| o.get(key))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(default)
}

fn binary_property_name(params: &Value) -> &str {
    param_str(params, "binaryPropertyName", "data")
}

fn item_json(item: &Value) -> &Value {
    item.get("json").unwrap_or(item)
}

fn get_path(value: &Value, path: &str) -> Option<Value> {
    let mut cur = value;
    for part in path.split('.') {
        cur = cur.get(part)?;
    }
    Some(cur.clone())
}

fn csv_escape(s: &str, delim: char) -> String {
    if s.contains(delim) || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn rows_from_items(items: &[Value], header_row: bool) -> (Vec<String>, Vec<Vec<String>>) {
    let mut keys: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        if let Some(obj) = item_json(item).as_object() {
            for k in obj.keys() {
                if seen.insert(k.clone()) {
                    keys.push(k.clone());
                }
            }
        }
    }
    let mut rows = Vec::new();
    if header_row {
        rows.push(keys.clone());
    }
    for item in items {
        let obj = item_json(item).as_object();
        let row: Vec<String> = keys
            .iter()
            .map(|k| {
                obj.and_then(|o| o.get(k))
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default()
            })
            .collect();
        rows.push(row);
    }
    (keys, rows)
}

fn to_csv_bytes(items: &[Value], delimiter: char, header_row: bool) -> Vec<u8> {
    let (_keys, rows) = rows_from_items(items, header_row);
    let mut out = String::new();
    for row in rows {
        let line: Vec<String> = row.iter().map(|c| csv_escape(c, delimiter)).collect();
        out.push_str(&line.join(&delimiter.to_string()));
        out.push('\n');
    }
    out.into_bytes()
}

fn to_html_table(items: &[Value], header_row: bool) -> Vec<u8> {
    let (keys, rows) = rows_from_items(items, false);
    let mut html = String::from("<!DOCTYPE html><html><body><table>\n");
    if header_row {
        html.push_str("<thead><tr>");
        for k in &keys {
            html.push_str(&format!("<th>{}</th>", html_escape(k)));
        }
        html.push_str("</tr></thead>\n");
    }
    html.push_str("<tbody>\n");
    for row in rows {
        html.push_str("<tr>");
        for cell in row {
            html.push_str(&format!("<td>{}</td>", html_escape(&cell)));
        }
        html.push_str("</tr>\n");
    }
    html.push_str("</tbody></table></body></html>");
    html.into_bytes()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn to_rtf_table(items: &[Value], header_row: bool) -> Vec<u8> {
    let (keys, rows) = rows_from_items(items, false);
    let mut rtf = String::from(r"{\rtf1\ansi\deff0");
    if header_row {
        rtf.push_str(r"\trowd\trgaph108\trleft-108");
        for k in &keys {
            rtf.push_str(&format!(r"\cellx1000 {k}\intbl\cell"));
        }
        rtf.push_str(r"\row");
    }
    for row in rows {
        rtf.push_str(r"\trowd\trgaph108\trleft-108");
        for cell in row {
            let safe = cell.replace('\\', "\\\\").replace('{', "\\{").replace('}', "\\}");
            rtf.push_str(&format!(r"\cellx1000 {safe}\intbl\cell"));
        }
        rtf.push_str(r"\row");
    }
    rtf.push('}');
    rtf.into_bytes()
}

fn to_xlsx_bytes(items: &[Value], header_row: bool, sheet_name: &str) -> Result<Vec<u8>, NodeError> {
    let (keys, rows) = rows_from_items(items, false);
    let mut workbook = rust_xlsxwriter::Workbook::new();
    let worksheet = workbook.add_worksheet();
    let _ = worksheet.set_name(sheet_name);
    let mut r: u32 = 0;
    if header_row {
        for (c, k) in keys.iter().enumerate() {
            worksheet
                .write_string(r, c as u16, k)
                .map_err(|e| NodeError::msg(e.to_string()))?;
        }
        r += 1;
    }
    for row in rows {
        for (c, cell) in row.iter().enumerate() {
            worksheet
                .write_string(r, c as u16, cell)
                .map_err(|e| NodeError::msg(e.to_string()))?;
        }
        r += 1;
    }
    workbook
        .save_to_buffer()
        .map_err(|e| NodeError::msg(e.to_string()))
}

/// Minimal ODS (OpenDocument Spreadsheet) zip.
fn to_ods_bytes(items: &[Value], header_row: bool, sheet_name: &str) -> Result<Vec<u8>, NodeError> {
    let (keys, rows) = rows_from_items(items, false);
    let mut table = String::new();
    if header_row {
        table.push_str("<table:table-row>");
        for k in &keys {
            table.push_str(&format!(
                "<table:table-cell office:value-type=\"string\"><text:p>{}</text:p></table:table-cell>",
                xml_escape(k)
            ));
        }
        table.push_str("</table:table-row>");
    }
    for row in rows {
        table.push_str("<table:table-row>");
        for cell in row {
            table.push_str(&format!(
                "<table:table-cell office:value-type=\"string\"><text:p>{}</text:p></table:table-cell>",
                xml_escape(&cell)
            ));
        }
        table.push_str("</table:table-row>");
    }
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2">
<office:body><office:spreadsheet>
<table:table table:name="{sheet}">
{table}
</table:table>
</office:spreadsheet></office:body></office:document-content>"#,
        sheet = xml_escape(sheet_name),
        table = table
    );
    let manifest = r#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">
<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
</manifest:manifest>"#;
    let mimetype = b"application/vnd.oasis.opendocument.spreadsheet";
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored)
            .map_err(|e| NodeError::msg(e.to_string()))?;
        zip.write_all(mimetype)
            .map_err(|e| NodeError::msg(e.to_string()))?;
        let deflated = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("META-INF/manifest.xml", deflated)
            .map_err(|e| NodeError::msg(e.to_string()))?;
        zip.write_all(manifest.as_bytes())
            .map_err(|e| NodeError::msg(e.to_string()))?;
        zip.start_file("content.xml", deflated)
            .map_err(|e| NodeError::msg(e.to_string()))?;
        zip.write_all(content.as_bytes())
            .map_err(|e| NodeError::msg(e.to_string()))?;
        zip.finish().map_err(|e| NodeError::msg(e.to_string()))?;
    }
    Ok(cursor.into_inner())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Excel 2003 XML Spreadsheet (opens as .xls in Excel).
fn to_xls_xml(items: &[Value], header_row: bool, sheet_name: &str) -> Vec<u8> {
    let (keys, rows) = rows_from_items(items, false);
    let mut xml = String::from(
        r#"<?xml version="1.0"?><?mso-application progid="Excel.Sheet"?>
<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet"
 xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet">
<Worksheet ss:Name=""#,
    );
    xml.push_str(&xml_escape(sheet_name));
    xml.push_str("\"><Table>");
    if header_row {
        xml.push_str("<Row>");
        for k in &keys {
            xml.push_str(&format!(
                "<Cell><Data ss:Type=\"String\">{}</Data></Cell>",
                xml_escape(k)
            ));
        }
        xml.push_str("</Row>");
    }
    for row in rows {
        xml.push_str("<Row>");
        for cell in row {
            xml.push_str(&format!(
                "<Cell><Data ss:Type=\"String\">{}</Data></Cell>",
                xml_escape(&cell)
            ));
        }
        xml.push_str("</Row>");
    }
    xml.push_str("</Table></Worksheet></Workbook>");
    xml.into_bytes()
}

fn to_ics(params: &Value) -> Result<Vec<u8>, NodeError> {
    let title = param_str(params, "eventTitle", "Event");
    let start = param_str(params, "start", "");
    let end = param_str(params, "end", start);
    let all_day = param_bool(params, "allDay", false);
    let description = options_str(params, "description", "");
    let location = options_str(params, "location", "");
    let generated_uid = format!("{}@botflow", uuidish());
    let uid = options_str(params, "uid", &generated_uid);
    let dt_start = if all_day && !start.is_empty() {
        format!("DTSTART;VALUE=DATE:{}", start.replace('-', ""))
    } else if !start.is_empty() {
        format!("DTSTART:{}", ics_stamp(start))
    } else {
        format!("DTSTART:{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ"))
    };
    let dt_end = if all_day && !end.is_empty() {
        format!("DTEND;VALUE=DATE:{}", end.replace('-', ""))
    } else if !end.is_empty() {
        format!("DTEND:{}", ics_stamp(end))
    } else {
        dt_start.replace("DTSTART", "DTEND")
    };
    let ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Otto1890 Flow//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:{title}\r\nDESCRIPTION:{description}\r\nLOCATION:{location}\r\n{dt_start}\r\n{dt_end}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    Ok(ics.into_bytes())
}

fn uuidish() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{n:x}")
}

fn ics_stamp(raw: &str) -> String {
    let cleaned = raw.replace(['-', ':', ' '], "");
    if cleaned.ends_with('Z') {
        cleaned
    } else if cleaned.len() >= 15 {
        format!("{}Z", &cleaned[..15])
    } else {
        format!("{cleaned}Z")
    }
}

fn decode_base64(s: &str) -> Result<Vec<u8>, NodeError> {
    base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        s.trim(),
    )
    .or_else(|_| {
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD_NO_PAD,
            s.trim(),
        )
    })
    .map_err(|e| NodeError::msg(format!("base64 decode: {e}")))
}

/// Apply encoding + optional UTF BOM (n8n Convert to File options).
fn encode_text_bytes(text: &str, encoding: &str, add_bom: bool) -> Result<Vec<u8>, NodeError> {
    let enc = encoding.to_ascii_lowercase();
    let mut bytes = match enc.as_str() {
        "utf8" | "utf-8" | "" => text.as_bytes().to_vec(),
        "utf16le" | "utf-16le" | "ucs2" | "ucs-2" => {
            let u16s: Vec<u16> = text.encode_utf16().collect();
            let mut out = Vec::with_capacity(u16s.len() * 2);
            for u in u16s {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        }
        "latin1" | "iso-8859-1" | "iso8859-1" => text.chars().map(|c| c as u8).collect(),
        other => {
            return Err(NodeError::Config(format!(
                "unsupported encoding '{other}' (use utf8, utf16le, latin1)"
            )));
        }
    };
    if add_bom {
        match enc.as_str() {
            "utf16le" | "utf-16le" | "ucs2" | "ucs-2" => {
                let mut with = vec![0xFF, 0xFE];
                with.append(&mut bytes);
                bytes = with;
            }
            _ => {
                let mut with = vec![0xEF, 0xBB, 0xBF];
                with.append(&mut bytes);
                bytes = with;
            }
        }
    }
    Ok(bytes)
}

fn wrap_binary(params: &Value, bytes: Vec<u8>, mime: &str, default_name: &str) -> Value {
    let prop = binary_property_name(params).to_string();
    let file_name = {
        let n = options_str(params, "fileName", "");
        if n.is_empty() {
            default_name.to_string()
        } else if file_extension(n).is_empty() && default_name.contains('.') {
            let ext = file_extension(default_name);
            if ext.is_empty() {
                n.to_string()
            } else {
                format!("{n}.{ext}")
            }
        } else {
            n.to_string()
        }
    };
    let mut binary = Map::new();
    binary.insert(prop, binary_file_entry(&bytes, mime, &file_name));
    json!({
        "json": {},
        "binary": Value::Object(binary),
    })
}

pub fn convert_items(params: &Value, items: &[Value]) -> Result<Vec<Value>, NodeError> {
        let op = param_str(params, "operation", "csv");

        match op {
            "csv" => {
                let delim = options_str(params, "delimiter", ",")
                    .chars()
                    .next()
                    .unwrap_or(',');
                let header = param_bool(params, "headerRow", true);
                let bytes = to_csv_bytes(items, delim, header);
                Ok(vec![wrap_binary(params, bytes, "text/csv", "file.csv")])
            }
            "html" => {
                let header = param_bool(params, "headerRow", true);
                let bytes = to_html_table(items, header);
                Ok(vec![wrap_binary(params, bytes, "text/html", "file.html")])
            }
            "rtf" => {
                let header = param_bool(params, "headerRow", true);
                let bytes = to_rtf_table(items, header);
                Ok(vec![wrap_binary(
                    params,
                    bytes,
                    "application/rtf",
                    "file.rtf",
                )])
            }
            "xlsx" => {
                let header = param_bool(params, "headerRow", true);
                let sheet = options_str(params, "sheetName", "Sheet");
                let bytes = to_xlsx_bytes(items, header, sheet)?;
                Ok(vec![wrap_binary(
                    params,
                    bytes,
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    "file.xlsx",
                )])
            }
            "ods" => {
                let header = param_bool(params, "headerRow", true);
                let sheet = options_str(params, "sheetName", "Sheet");
                let bytes = to_ods_bytes(items, header, sheet)?;
                Ok(vec![wrap_binary(
                    params,
                    bytes,
                    "application/vnd.oasis.opendocument.spreadsheet",
                    "file.ods",
                )])
            }
            "xls" => {
                let header = param_bool(params, "headerRow", true);
                let sheet = options_str(params, "sheetName", "Sheet");
                let bytes = to_xls_xml(items, header, sheet);
                Ok(vec![wrap_binary(
                    params,
                    bytes,
                    "application/vnd.ms-excel",
                    "file.xls",
                )])
            }
            "toJson" => {
                let mode = param_str(params, "mode", "once");
                let format = param_bool(params, "format", false);
                let encoding = options_str(params, "encoding", "utf8");
                let add_bom = param_bool(params, "addBOM", false);
                if mode == "each" {
                    let mut out = Vec::new();
                    for item in items {
                        let payload = item_json(item);
                        let text = if format {
                            serde_json::to_string_pretty(payload)
                        } else {
                            serde_json::to_string(payload)
                        }
                        .map_err(|e| NodeError::msg(e.to_string()))?;
                        let bytes = encode_text_bytes(&text, encoding, add_bom)?;
                        out.push(wrap_binary(params, bytes, "application/json", "file.json"));
                    }
                    Ok(out)
                } else {
                    let payload: Vec<&Value> = items.iter().map(item_json).collect();
                    let text = if format {
                        serde_json::to_string_pretty(&payload)
                    } else {
                        serde_json::to_string(&payload)
                    }
                    .map_err(|e| NodeError::msg(e.to_string()))?;
                    let bytes = encode_text_bytes(&text, encoding, add_bom)?;
                    Ok(vec![wrap_binary(
                        params,
                        bytes,
                        "application/json",
                        "file.json",
                    )])
                }
            }
            "toText" => {
                let source = param_str(params, "sourceProperty", "data");
                let encoding = options_str(params, "encoding", "utf8");
                let add_bom = param_bool(params, "addBOM", false);
                let mut out = Vec::new();
                for item in items {
                    let text = get_path(item_json(item), source)
                        .and_then(|v| match v {
                            Value::String(s) => Some(s),
                            other => Some(other.to_string()),
                        })
                        .ok_or_else(|| {
                            NodeError::Config(format!("Text Input Field '{source}' not found"))
                        })?;
                    let bytes = encode_text_bytes(&text, encoding, add_bom)?;
                    out.push(wrap_binary(params, bytes, "text/plain", "file.txt"));
                }
                Ok(out)
            }
            "toBinary" => {
                let source = param_str(params, "sourceProperty", "data");
                let mime = options_str(params, "mimeType", "application/octet-stream");
                let mut out = Vec::new();
                for item in items {
                    let raw = get_path(item_json(item), source)
                        .and_then(|v| v.as_str().map(|s| s.to_string()))
                        .ok_or_else(|| {
                            NodeError::Config(format!(
                                "Base64 Input Field '{source}' not found"
                            ))
                        })?;
                    let bytes = decode_base64(&raw)?;
                    out.push(wrap_binary(params, bytes, mime, "file.bin"));
                }
                Ok(out)
            }
            "iCal" => {
                let bytes = to_ics(params)?;
                Ok(vec![wrap_binary(
                    params,
                    bytes,
                    "text/calendar",
                    "event.ics",
                )])
            }
            other => Err(NodeError::Config(format!(
                "unknown convertToFile operation: {other}"
            ))),
        }
}

pub struct ConvertToFileNode;

#[async_trait]
impl NodeExecutor for ConvertToFileNode {
    fn metadata(&self) -> NodeMetadata {
        meta()
    }

    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        Ok(NodeResult::single(convert_items(
            &ctx.node.parameters,
            &ctx.input_items,
        )?))
    }
}

pub fn register(registry: &mut botflow_node_api::NodeRegistry) {
    registry.register(Arc::new(ConvertToFileNode));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin_entry<'a>(item: &'a Value, prop: &str) -> &'a Value {
        item.get("binary")
            .and_then(|b| b.get(prop))
            .expect("binary property")
    }

    #[test]
    fn convert_csv() {
        let out = convert_items(
            &json!({"operation":"csv","binaryPropertyName":"data","headerRow":true}),
            &[json!({"name":"Ada","age":1}), json!({"name":"Bob","age":2})],
        )
        .unwrap();
        let entry = bin_entry(&out[0], "data");
        assert_eq!(entry["mimeType"], "text/csv");
        assert_eq!(entry["fileExtension"], "csv");
        let text = String::from_utf8(
            base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                entry["data"].as_str().unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(text.contains("name"));
        assert!(text.contains("Ada"));
    }

    #[test]
    fn convert_html() {
        let out = convert_items(&json!({"operation":"html"}), &[json!({"a":1})]).unwrap();
        let entry = bin_entry(&out[0], "data");
        assert_eq!(entry["mimeType"], "text/html");
        assert_eq!(entry["fileExtension"], "html");
    }

    #[test]
    fn convert_rtf() {
        let out = convert_items(&json!({"operation":"rtf"}), &[json!({"a":"x"})]).unwrap();
        assert_eq!(bin_entry(&out[0], "data")["mimeType"], "application/rtf");
    }

    #[test]
    fn convert_json_once_and_each() {
        let once = convert_items(
            &json!({"operation":"toJson","mode":"once","format":true}),
            &[json!({"a":1}), json!({"a":2})],
        )
        .unwrap();
        assert_eq!(once.len(), 1);
        assert_eq!(bin_entry(&once[0], "data")["mimeType"], "application/json");

        let each = convert_items(
            &json!({"operation":"toJson","mode":"each"}),
            &[json!({"a":1}), json!({"a":2})],
        )
        .unwrap();
        assert_eq!(each.len(), 2);
    }

    #[test]
    fn convert_text_and_base64() {
        let text = convert_items(
            &json!({"operation":"toText","sourceProperty":"body"}),
            &[json!({"body":"hello"})],
        )
        .unwrap();
        assert_eq!(bin_entry(&text[0], "data")["mimeType"], "text/plain");

        let b64 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            b"PNGDATA",
        );
        let bin = convert_items(
            &json!({
                "operation":"toBinary",
                "sourceProperty":"payload",
                "options":{"mimeType":"image/png","fileName":"x.png"}
            }),
            &[json!({"payload": b64})],
        )
        .unwrap();
        let entry = bin_entry(&bin[0], "data");
        assert_eq!(entry["mimeType"], "image/png");
        assert_eq!(entry["fileName"], "x.png");
        assert_eq!(entry["fileExtension"], "png");
    }

    #[test]
    fn convert_xlsx_ods_xls_ics() {
        let items = [json!({"col":"v"})];
        for (op, mime_sub, ext) in [
            ("xlsx", "spreadsheetml", "xlsx"),
            ("ods", "opendocument.spreadsheet", "ods"),
            ("xls", "ms-excel", "xls"),
            ("iCal", "calendar", "ics"),
        ] {
            let params = if op == "iCal" {
                json!({
                    "operation":"iCal",
                    "eventTitle":"Meet",
                    "start":"2026-03-15T10:00:00",
                    "end":"2026-03-15T11:00:00",
                })
            } else {
                json!({"operation":op,"sheetName":"Sheet1","headerRow":true})
            };
            let out = convert_items(&params, &items).unwrap();
            let entry = bin_entry(&out[0], "data");
            let mime = entry["mimeType"].as_str().unwrap();
            assert!(
                mime.contains(mime_sub),
                "op={op} mime={mime} expected contains {mime_sub}"
            );
            assert_eq!(entry["fileExtension"], ext, "op={op}");
            assert!(
                entry["data"].as_str().map(|s| !s.is_empty()).unwrap_or(false),
                "op={op} empty data"
            );
        }
    }

    #[test]
    fn custom_binary_property_name() {
        let out = convert_items(
            &json!({"operation":"csv","binaryPropertyName":"report"}),
            &[json!({"a":1})],
        )
        .unwrap();
        assert!(out[0]["binary"]["report"].is_object());
    }

    #[test]
    fn text_encoding_adds_utf8_bom() {
        let out = convert_items(
            &json!({
                "operation":"toText",
                "sourceProperty":"body",
                "encoding":"utf8",
                "addBOM": true
            }),
            &[json!({"body":"hi"})],
        )
        .unwrap();
        let b64 = out[0]["binary"]["data"]["data"].as_str().unwrap();
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(&bytes[3..], b"hi");
    }
}
