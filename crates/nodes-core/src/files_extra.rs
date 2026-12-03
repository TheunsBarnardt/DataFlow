use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeRegistry, NodeResult, PortDef,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn meta(ty: &str, name: &str, description: &str) -> NodeMetadata {
    NodeMetadata {
        type_name: ty.into(),
        display_name: name.into(),
        category: "files".into(),
        description: description.into(),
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

fn root() -> PathBuf {
    let base = std::env::var("BOTFLOW_FILE_ROOT").unwrap_or_else(|_| ".".into());
    PathBuf::from(base)
}

fn resolve(path: &str) -> Result<PathBuf, NodeError> {
    if path.contains("..") {
        return Err(NodeError::Config("path escapes root".into()));
    }
    let p = PathBuf::from(path);
    if p.is_absolute() {
        return Ok(p);
    }
    Ok(root().join(path))
}

pub struct ListFilesNode;
#[async_trait]
impl NodeExecutor for ListFilesNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "listFiles",
            "List Files",
            "List files and folders in a directory",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or(".");
        let p = resolve(path)?;
        let mut entries = Vec::new();
        let mut rd = tokio::fs::read_dir(&p)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        while let Some(e) = rd
            .next_entry()
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?
        {
            entries.push(json!({
                "name": e.file_name().to_string_lossy(),
                "path": e.path().to_string_lossy(),
                "isDir": e.file_type().await.map(|t| t.is_dir()).unwrap_or(false),
            }));
        }
        Ok(NodeResult::single(entries))
    }
}

pub struct MoveFileNode;
#[async_trait]
impl NodeExecutor for MoveFileNode {
    fn metadata(&self) -> NodeMetadata {
        meta("moveFile", "Move File", "Move or rename a file on disk")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let from = ctx
            .node
            .parameters
            .get("from")
            .or_else(|| ctx.node.parameters.get("sourcePath"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("from required".into()))?;
        let to = ctx
            .node
            .parameters
            .get("to")
            .or_else(|| ctx.node.parameters.get("destinationPath"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("to required".into()))?;
        let a = resolve(from)?;
        let b = resolve(to)?;
        tokio::fs::rename(&a, &b)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        Ok(NodeResult::single(vec![json!({ "from": from, "to": to })]))
    }
}

pub struct CopyFileNode;
#[async_trait]
impl NodeExecutor for CopyFileNode {
    fn metadata(&self) -> NodeMetadata {
        meta("copyFile", "Copy File", "Copy a file to another path")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let from = ctx
            .node
            .parameters
            .get("from")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("from required".into()))?;
        let to = ctx
            .node
            .parameters
            .get("to")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("to required".into()))?;
        tokio::fs::copy(resolve(from)?, resolve(to)?)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        Ok(NodeResult::single(vec![json!({ "from": from, "to": to })]))
    }
}

pub struct DeleteFileNode;
#[async_trait]
impl NodeExecutor for DeleteFileNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "deleteFile",
            "Delete File",
            "Delete a file or folder from disk",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("path required".into()))?;
        let p = resolve(path)?;
        if p.is_dir() {
            tokio::fs::remove_dir_all(&p)
                .await
                .map_err(|e| NodeError::msg(e.to_string()))?;
        } else {
            tokio::fs::remove_file(&p)
                .await
                .map_err(|e| NodeError::msg(e.to_string()))?;
        }
        Ok(NodeResult::single(vec![json!({ "deleted": path })]))
    }
}

pub struct JsonNode;
#[async_trait]
impl NodeExecutor for JsonNode {
    fn metadata(&self) -> NodeMetadata {
        meta("json", "JSON", "Parse or stringify JSON data")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("parse");
        let mut out = Vec::new();
        for item in ctx.input_items {
            match op {
                "stringify" => out.push(json!({ "json": item.to_string() })),
                _ => {
                    if let Some(s) = item.as_str().or_else(|| {
                        item.get("content")
                            .and_then(|v| v.as_str())
                    }) {
                        let parsed: serde_json::Value =
                            serde_json::from_str(s).unwrap_or(json!({ "raw": s }));
                        out.push(parsed);
                    } else {
                        out.push(item);
                    }
                }
            }
        }
        Ok(NodeResult::single(out))
    }
}

pub struct CsvNode;
#[async_trait]
impl NodeExecutor for CsvNode {
    fn metadata(&self) -> NodeMetadata {
        meta("csv", "CSV", "Parse CSV text into rows of objects")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let text = ctx
            .node
            .parameters
            .get("csv")
            .or_else(|| ctx.node.parameters.get("content"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let mut lines = text.lines();
        let headers: Vec<String> = lines
            .next()
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mut rows = Vec::new();
        for line in lines {
            let cols: Vec<&str> = line.split(',').collect();
            let mut obj = serde_json::Map::new();
            for (i, h) in headers.iter().enumerate() {
                obj.insert(
                    h.clone(),
                    json!(cols.get(i).copied().unwrap_or("").trim()),
                );
            }
            rows.push(serde_json::Value::Object(obj));
        }
        Ok(NodeResult::single(rows))
    }
}

pub struct XmlNode;
#[async_trait]
impl NodeExecutor for XmlNode {
    fn metadata(&self) -> NodeMetadata {
        meta("xml", "XML", "Pass through or wrap XML content")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let xml = ctx
            .node
            .parameters
            .get("xml")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        Ok(NodeResult::single(vec![json!({ "xml": xml })]))
    }
}

fn b64_encode(bytes: &[u8]) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
}

fn b64_decode(s: &str) -> Result<Vec<u8>, NodeError> {
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, s)
        .map_err(|e| NodeError::msg(format!("base64 decode: {e}")))
}

fn binary_from_item(item: &serde_json::Value) -> Option<(Vec<u8>, String, String)> {
    let bin = item.get("binary")?;
    // n8n bag: binary.{propertyName}.{data,mimeType,fileName}
    let entry = if bin.get("data").and_then(|v| v.as_str()).is_some()
        && (bin.get("mimeType").is_some() || bin.get("fileName").is_some())
    {
        bin
    } else if let Some(obj) = bin.as_object() {
        obj.values().find(|v| {
            v.get("data")
                .and_then(|d| d.as_str())
                .map(|s| !s.is_empty())
                .unwrap_or(false)
        })?
    } else {
        return None;
    };
    let data = entry.get("data").and_then(|v| v.as_str())?;
    let bytes = b64_decode(data).ok()?;
    let mime = entry
        .get("mimeType")
        .and_then(|v| v.as_str())
        .unwrap_or("application/octet-stream")
        .to_string();
    let name = entry
        .get("fileName")
        .and_then(|v| v.as_str())
        .unwrap_or("file")
        .to_string();
    Some((bytes, mime, name))
}

pub struct ExcelNode;
#[async_trait]
impl NodeExecutor for ExcelNode {
    fn metadata(&self) -> NodeMetadata {
        meta("excel", "Excel File", "Read or write Excel spreadsheet files")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("read");
        let path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("path required".into()))?;
        let p = resolve(path)?;
        match op {
            "write" => {
                let rows = ctx
                    .node
                    .parameters
                    .get("rows")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_else(|| ctx.input_items.clone());
                let mut workbook = rust_xlsxwriter::Workbook::new();
                let worksheet = workbook.add_worksheet();
                for (r, row) in rows.iter().enumerate() {
                    if let Some(arr) = row.as_array() {
                        for (c, cell) in arr.iter().enumerate() {
                            let _ = worksheet.write_string(
                                r as u32,
                                c as u16,
                                &cell.to_string().trim_matches('"').to_string(),
                            );
                        }
                    } else if let Some(obj) = row.as_object() {
                        for (c, (_k, cell)) in obj.iter().enumerate() {
                            let _ = worksheet.write_string(
                                r as u32,
                                c as u16,
                                &cell.to_string().trim_matches('"').to_string(),
                            );
                        }
                    }
                }
                workbook
                    .save(&p)
                    .map_err(|e| NodeError::msg(e.to_string()))?;
                Ok(NodeResult::single(vec![json!({ "path": path, "rows": rows.len() })]))
            }
            _ => {
                let path_owned = p.clone();
                let rows = tokio::task::spawn_blocking(move || {
                    use calamine::{open_workbook_auto, Reader};
                    let mut wb = open_workbook_auto(&path_owned).map_err(|e| e.to_string())?;
                    let sheet = wb
                        .sheet_names()
                        .first()
                        .cloned()
                        .ok_or_else(|| "no sheets".to_string())?;
                    let range = wb
                        .worksheet_range(&sheet)
                        .map_err(|e| e.to_string())?;
                    let mut out = Vec::new();
                    for row in range.rows() {
                        let cells: Vec<serde_json::Value> = row
                            .iter()
                            .map(|c| json!(c.to_string()))
                            .collect();
                        out.push(json!({ "row": cells }));
                    }
                    Ok::<_, String>(out)
                })
                .await
                .map_err(|e| NodeError::msg(e.to_string()))?
                .map_err(NodeError::msg)?;
                Ok(NodeResult::single(rows))
            }
        }
    }
}

pub struct ZipNode;
#[async_trait]
impl NodeExecutor for ZipNode {
    fn metadata(&self) -> NodeMetadata {
        meta("zip", "Zip", "Create or extract ZIP archives")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("extract");
        let path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("path required".into()))?;
        let p = resolve(path)?;
        match op {
            "create" => {
                let sources = ctx
                    .node
                    .parameters
                    .get("files")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let file = std::fs::File::create(&p).map_err(|e| NodeError::msg(e.to_string()))?;
                let mut zip = zip::ZipWriter::new(file);
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated);
                for src in sources {
                    let rel = src.as_str().unwrap_or("");
                    let full = resolve(rel)?;
                    let name = full
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "file".into());
                    let data = std::fs::read(&full).map_err(|e| NodeError::msg(e.to_string()))?;
                    zip.start_file(&name, opts)
                        .map_err(|e| NodeError::msg(e.to_string()))?;
                    use std::io::Write;
                    zip.write_all(&data)
                        .map_err(|e| NodeError::msg(e.to_string()))?;
                }
                zip.finish().map_err(|e| NodeError::msg(e.to_string()))?;
                Ok(NodeResult::single(vec![json!({ "path": path, "ok": true })]))
            }
            _ => {
                let file = std::fs::File::open(&p).map_err(|e| NodeError::msg(e.to_string()))?;
                let mut archive =
                    zip::ZipArchive::new(file).map_err(|e| NodeError::msg(e.to_string()))?;
                let dest = ctx
                    .node
                    .parameters
                    .get("destination")
                    .and_then(|v| v.as_str())
                    .unwrap_or(".");
                let dest_path = resolve(dest)?;
                let mut names = Vec::new();
                for i in 0..archive.len() {
                    let mut entry = archive
                        .by_index(i)
                        .map_err(|e| NodeError::msg(e.to_string()))?;
                    let name = entry.name().to_string();
                    let out = dest_path.join(&name);
                    if entry.is_dir() {
                        std::fs::create_dir_all(&out).ok();
                    } else {
                        if let Some(parent) = out.parent() {
                            std::fs::create_dir_all(parent).ok();
                        }
                        let mut outfile =
                            std::fs::File::create(&out).map_err(|e| NodeError::msg(e.to_string()))?;
                        std::io::copy(&mut entry, &mut outfile)
                            .map_err(|e| NodeError::msg(e.to_string()))?;
                    }
                    names.push(json!({ "name": name }));
                }
                Ok(NodeResult::single(names))
            }
        }
    }
}

pub struct CompressionNode;
#[async_trait]
impl NodeExecutor for CompressionNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "compression",
            "Compression",
            "Compress or decompress file data",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        use flate2::read::{GzDecoder, GzEncoder};
        use flate2::Compression;
        use std::io::Read;
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("compress");
        let item = ctx.input_items.first().cloned().unwrap_or(json!({}));
        let (bytes, mime, name) = binary_from_item(&item).ok_or_else(|| {
            NodeError::Config("input binary.data (base64) required".into())
        })?;
        let out_bytes = if op == "decompress" {
            let mut d = GzDecoder::new(&bytes[..]);
            let mut buf = Vec::new();
            d.read_to_end(&mut buf)
                .map_err(|e| NodeError::msg(e.to_string()))?;
            buf
        } else {
            let mut e = GzEncoder::new(&bytes[..], Compression::default());
            let mut buf = Vec::new();
            e.read_to_end(&mut buf)
                .map_err(|e| NodeError::msg(e.to_string()))?;
            buf
        };
        Ok(NodeResult::single(vec![json!({
            "binary": {
                "data": b64_encode(&out_bytes),
                "mimeType": mime,
                "fileName": name,
            }
        })]))
    }
}

pub struct ExtractFromFileNode;
#[async_trait]
impl NodeExecutor for ExtractFromFileNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "extractFromFile",
            "Extract from File",
            "Extract content and fields from a file (JSON/NDJSON streaming with optional limit)",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let path_field = ctx
            .node
            .parameters
            .get("pathField")
            .and_then(|v| v.as_str())
            .unwrap_or("path");
        let mut path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        if path.is_none() {
            path = ctx
                .input_items
                .first()
                .and_then(|item| item.get(path_field))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
        }
        let format = ctx
            .node
            .parameters
            .get("format")
            .and_then(|v| v.as_str())
            .unwrap_or("auto");
        let limit = ctx
            .node
            .parameters
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let filter_field = ctx
            .node
            .parameters
            .get("filterField")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let filter_value = ctx.node.parameters.get("filterValue").cloned();

        // NDJSON / JSONL: stream line-by-line (safe for multi-million-row partitions).
        let use_ndjson = matches!(format, "ndjson" | "jsonl")
            || path
                .as_deref()
                .map(|p| p.ends_with(".ndjson") || p.ends_with(".jsonl"))
                .unwrap_or(false)
            || ctx.input_items.iter().any(|item| {
                item.get(path_field)
                    .and_then(|v| v.as_str())
                    .map(|p| p.ends_with(".ndjson") || p.ends_with(".jsonl"))
                    .unwrap_or(false)
            });
        if use_ndjson {
            let mut paths: Vec<String> = Vec::new();
            if let Some(p) = path {
                paths.push(p);
            } else {
                for item in &ctx.input_items {
                    if let Some(p) = item
                        .get(path_field)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        paths.push(p.to_string());
                    }
                }
            }
            if paths.is_empty() {
                return Err(NodeError::Config(
                    "path or input item path required for ndjson".into(),
                ));
            }
            let filter_field = filter_field.to_string();
            let items = tokio::task::spawn_blocking(move || {
                let mut all = Vec::new();
                for path in paths {
                    let p = resolve(&path)?;
                    let mut part =
                        read_ndjson_limited(&p, limit, &filter_field, filter_value.as_ref())?;
                    all.append(&mut part);
                }
                Ok::<Vec<serde_json::Value>, NodeError>(all)
            })
            .await
            .map_err(|e| NodeError::msg(e.to_string()))??;
            return Ok(NodeResult::single(items));
        }

        let bytes = if let Some(ref path) = path {
            tokio::fs::read(resolve(path)?)
                .await
                .map_err(|e| NodeError::msg(e.to_string()))?
        } else if let Some((b, _, _)) = ctx.input_items.first().and_then(binary_from_item) {
            b
        } else {
            return Err(NodeError::Config("path or binary input required".into()));
        };
        let text = String::from_utf8_lossy(&bytes).to_string();
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            let mut items = match v {
                serde_json::Value::Array(a) => a,
                other => vec![other],
            };
            if limit > 0 && items.len() > limit {
                items.truncate(limit);
            }
            return Ok(NodeResult::single(items));
        }
        Ok(NodeResult::single(vec![json!({
            "text": text,
            "size": bytes.len(),
            "binary": {
                "data": b64_encode(&bytes),
                "mimeType": "application/octet-stream",
                "fileName": path.as_deref().unwrap_or("file"),
            }
        })]))
    }
}

fn read_ndjson_limited(
    path: &Path,
    limit: usize,
    filter_field: &str,
    filter_value: Option<&serde_json::Value>,
) -> Result<Vec<serde_json::Value>, NodeError> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(path).map_err(|e| NodeError::msg(e.to_string()))?;
    let reader = BufReader::with_capacity(256 * 1024, file);
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut matched = 0u64;
    for line in reader.lines() {
        let line = line.map_err(|e| NodeError::msg(e.to_string()))?;
        if line.trim().is_empty() {
            continue;
        }
        total += 1;
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if !filter_field.is_empty() {
            let left = v.get(filter_field).cloned().unwrap_or(serde_json::Value::Null);
            match filter_value {
                Some(right) if left == *right => {}
                Some(_) => continue,
                None => {}
            }
        }
        matched += 1;
        if limit == 0 || out.len() < limit {
            out.push(v);
        } else if filter_field.is_empty() {
            // No filter and we already have enough samples — stop early.
            break;
        }
    }
    if out.is_empty() {
        out.push(json!({
            "path": path.to_string_lossy(),
            "count": matched,
            "totalLines": total,
            "limit": limit,
            "note": "no rows matched (or empty partition)",
        }));
    } else if limit > 0 {
        // Annotate first item with totals so NDV shows scale without loading all rows.
        if let Some(serde_json::Value::Object(obj)) = out.first_mut() {
            obj.insert("_partitionCount".into(), json!(matched.max(total)));
            obj.insert("_sampleLimit".into(), json!(limit));
            obj.insert("_path".into(), json!(path.to_string_lossy()));
        }
    }
    Ok(out)
}

pub struct ReadPdfNode;
#[async_trait]
impl NodeExecutor for ReadPdfNode {
    fn metadata(&self) -> NodeMetadata {
        meta("readPdf", "Read PDF", "Extract text and metadata from a PDF")
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let path = ctx
            .node
            .parameters
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::Config("path required".into()))?;
        let p = resolve(path)?;
        let text = tokio::task::spawn_blocking(move || {
            pdf_extract::extract_text(&p).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| NodeError::msg(e.to_string()))?
        .map_err(NodeError::msg)?;
        Ok(NodeResult::single(vec![json!({ "path": path, "text": text })]))
    }
}

pub struct MoveBinaryDataNode;
#[async_trait]
impl NodeExecutor for MoveBinaryDataNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "moveBinaryData",
            "Move Binary Data",
            "Move binary data between items or fields",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let from = ctx
            .node
            .parameters
            .get("fromField")
            .and_then(|v| v.as_str())
            .unwrap_or("binary");
        let to = ctx
            .node
            .parameters
            .get("toField")
            .and_then(|v| v.as_str())
            .unwrap_or("data");
        let mut out = Vec::new();
        for mut item in ctx.input_items {
            if let serde_json::Value::Object(ref mut m) = item {
                if let Some(bin) = m.remove(from) {
                    m.insert(to.to_string(), bin);
                }
            }
            out.push(item);
        }
        Ok(NodeResult::single(out))
    }
}

pub struct EditImageNode;
#[async_trait]
impl NodeExecutor for EditImageNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "editImage",
            "Edit Image",
            "Resize, crop, or transform an image",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let item = ctx.input_items.first().cloned().unwrap_or(json!({}));
        let (bytes, _mime, name) = if let Some(t) = binary_from_item(&item) {
            t
        } else if let Some(path) = ctx.node.parameters.get("path").and_then(|v| v.as_str()) {
            let b = tokio::fs::read(resolve(path)?)
                .await
                .map_err(|e| NodeError::msg(e.to_string()))?;
            (b, "image/png".into(), path.to_string())
        } else {
            return Err(NodeError::Config("binary input or path required".into()));
        };
        let width = ctx
            .node
            .parameters
            .get("width")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        let height = ctx
            .node
            .parameters
            .get("height")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        let out_bytes = tokio::task::spawn_blocking(move || {
            let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
            let img = if width > 0 && height > 0 {
                img.resize_exact(width, height, image::imageops::FilterType::Lanczos3)
            } else if width > 0 {
                img.resize(width, u32::MAX, image::imageops::FilterType::Lanczos3)
            } else {
                img
            };
            let mut buf = std::io::Cursor::new(Vec::new());
            img.write_to(&mut buf, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(buf.into_inner())
        })
        .await
        .map_err(|e| NodeError::msg(e.to_string()))?
        .map_err(NodeError::msg)?;
        Ok(NodeResult::single(vec![json!({
            "binary": {
                "data": b64_encode(&out_bytes),
                "mimeType": "image/png",
                "fileName": name,
            }
        })]))
    }
}

pub struct IcalendarNode;
#[async_trait]
impl NodeExecutor for IcalendarNode {
    fn metadata(&self) -> NodeMetadata {
        meta(
            "icalendar",
            "iCalendar",
            "Parse or create iCalendar (.ics) events",
        )
    }
    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let op = ctx
            .node
            .parameters
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("create");
        match op {
            "parse" => {
                let ics = ctx
                    .node
                    .parameters
                    .get("ics")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                Ok(NodeResult::single(vec![json!({
                    "ics": ics,
                    "lines": ics.lines().count(),
                })]))
            }
            _ => {
                let summary = ctx
                    .node
                    .parameters
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Otto1890 Flow Event");
                let description = ctx
                    .node
                    .parameters
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ics = format!(
                    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Otto1890 Flow//EN\r\nBEGIN:VEVENT\r\nSUMMARY:{summary}\r\nDESCRIPTION:{description}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
                );
                Ok(NodeResult::single(vec![json!({
                    "ics": ics,
                    "binary": {
                        "data": b64_encode(ics.as_bytes()),
                        "mimeType": "text/calendar",
                        "fileName": "event.ics",
                    }
                })]))
            }
        }
    }
}

pub fn register(registry: &mut NodeRegistry) {
    registry.register(Arc::new(ListFilesNode));
    registry.register(Arc::new(MoveFileNode));
    registry.register(Arc::new(CopyFileNode));
    registry.register(Arc::new(DeleteFileNode));
    registry.register(Arc::new(JsonNode));
    registry.register(Arc::new(CsvNode));
    registry.register(Arc::new(XmlNode));
    registry.register(Arc::new(ExcelNode));
    registry.register(Arc::new(ZipNode));
    registry.register(Arc::new(CompressionNode));
    registry.register(Arc::new(ExtractFromFileNode));
    registry.register(Arc::new(ReadPdfNode));
    registry.register(Arc::new(MoveBinaryDataNode));
    registry.register(Arc::new(EditImageNode));
    registry.register(Arc::new(IcalendarNode));
    crate::partition_file::register(registry);
    crate::fixed_cut::register(registry);
}
