//! Stream a large text/NDJSON file into per-key partition files on disk.
//! Emits one small summary item per partition — never millions of canvas rows.
//!
//! Fixed-width mode uses a standard field layout + keyField(s) — no product-specific
//! formats. Put the vendor layout in node parameters (or a variable), not in the engine.

use crate::fixed_width::{cut_line, key_from_cut, parse_layout, FixedField};
use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeRegistry, NodeResult, PortDef,
};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn meta() -> NodeMetadata {
    NodeMetadata {
        type_name: "partitionFile".into(),
        display_name: "Partition File".into(),
        category: "files".into(),
        description: "Stream a large file into per-key NDJSON partitions (path summaries only)"
            .into(),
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

fn param_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty())
}

fn path_from_ctx(ctx: &ExecutionContext) -> Result<String, NodeError> {
    if let Some(p) = param_str(&ctx.node.parameters, "path") {
        return Ok(p.to_string());
    }
    let field = param_str(&ctx.node.parameters, "pathField").unwrap_or("path");
    for item in &ctx.input_items {
        if let Some(p) = item.get(field).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            return Ok(p.to_string());
        }
    }
    Err(NodeError::Config(
        "partitionFile requires path (parameter or input item path field)".into(),
    ))
}

fn parse_key_fields(params: &Value) -> Vec<String> {
    if let Some(arr) = params.get("keyFields").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(s) = param_str(params, "keyField").or_else(|| param_str(params, "groupBy")) {
        // Allow "recordType+subType" or "a,b"
        return s
            .split(|c| c == '+' || c == ',' || c == '|')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
    }
    Vec::new()
}

fn safe_file_stem(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn keep_raw(params: &Value) -> bool {
    params
        .get("keepRaw")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

pub struct PartitionFileNode;

#[async_trait]
impl NodeExecutor for PartitionFileNode {
    fn metadata(&self) -> NodeMetadata {
        meta()
    }

    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let source = path_from_ctx(&ctx)?;
        let source_path = resolve(&source)?;
        let format = match param_str(&ctx.node.parameters, "format").unwrap_or("fixedWidth") {
            // legacy label only — still requires an explicit fields layout
            "eodFixedWidth" => "fixedWidth",
            other => other,
        };
        let mut key_fields = parse_key_fields(&ctx.node.parameters);
        // ndjson: fall back to `field` when keyField not set
        if key_fields.is_empty() {
            if let Some(f) = param_str(&ctx.node.parameters, "field") {
                key_fields = vec![f.to_string()];
            }
        }
        let keep_raw = keep_raw(&ctx.node.parameters);
        let emit_key_as = param_str(&ctx.node.parameters, "emitKeyAs").map(|s| s.to_string());

        let layout: Vec<FixedField> = if format == "ndjson" || format == "jsonl" {
            Vec::new()
        } else {
            let raw = ctx.node.parameters.get("fields").ok_or_else(|| {
                NodeError::Config(
                    "partitionFile fixedWidth requires fields layout [{name,start,length|from,to,type?,decimals?}]"
                        .into(),
                )
            })?;
            parse_layout(raw)?
        };

        if key_fields.is_empty() {
            return Err(NodeError::Config(
                "partitionFile requires keyField / keyFields (or field for ndjson)".into(),
            ));
        }

        let output_dir = param_str(&ctx.node.parameters, "outputDir")
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                let parent = source_path
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("."));
                parent
                    .join("partitions")
                    .to_string_lossy()
                    .replace('\\', "/")
            });
        let out_dir = resolve(&output_dir)?;
        tokio::fs::create_dir_all(&out_dir)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;

        // Optional named groups: { "de": ["DE"], "tops": ["VO","VA", ...] }
        let groups: Option<HashMap<String, Vec<String>>> = ctx
            .node
            .parameters
            .get("groups")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let type_to_group: HashMap<String, String> = groups
            .as_ref()
            .map(|g| {
                let mut m = HashMap::new();
                for (group_key, types) in g {
                    for t in types {
                        m.insert(t.clone(), group_key.clone());
                    }
                }
                m
            })
            .unwrap_or_default();

        let source_clone = source_path.clone();
        let out_dir_clone = out_dir.clone();
        let format = format.to_string();
        let key_fields_owned = key_fields;

        let result = tokio::task::spawn_blocking(move || {
            partition_blocking(
                &source_clone,
                &out_dir_clone,
                &format,
                &key_fields_owned,
                &layout,
                keep_raw,
                emit_key_as.as_deref(),
                &type_to_group,
            )
        })
        .await
        .map_err(|e| NodeError::msg(e.to_string()))??;

        Ok(NodeResult::single(result))
    }
}

fn value_key_from_item(v: &Value, key_fields: &[&str]) -> String {
    if key_fields.is_empty() {
        return "unknown".into();
    }
    let parts: Vec<String> = key_fields
        .iter()
        .map(|name| match v.get(*name) {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            Some(other) => other.to_string(),
            None => String::new(),
        })
        .collect();
    let joined = parts.concat();
    if joined.is_empty() {
        "unknown".into()
    } else {
        joined
    }
}

fn partition_blocking(
    source_path: &Path,
    out_dir: &Path,
    format: &str,
    key_fields: &[String],
    layout: &[FixedField],
    keep_raw: bool,
    emit_key_as: Option<&str>,
    type_to_group: &HashMap<String, String>,
) -> Result<Vec<Value>, NodeError> {
    let file = std::fs::File::open(source_path).map_err(|e| NodeError::msg(e.to_string()))?;
    let reader = BufReader::with_capacity(1024 * 1024, file);

    let mut writers: HashMap<String, (PathBuf, std::fs::File, u64)> = HashMap::new();
    let mut total_lines: u64 = 0;
    let mut total_records: u64 = 0;
    let mut skipped: u64 = 0;
    let key_refs: Vec<&str> = key_fields.iter().map(|s| s.as_str()).collect();

    for line_res in reader.lines() {
        let line = line_res.map_err(|e| NodeError::msg(e.to_string()))?;
        total_lines += 1;
        if line.trim().is_empty() {
            skipped += 1;
            continue;
        }

        let (partition_key, record_json) = match format {
            "ndjson" | "jsonl" => {
                let mut v: Value = match serde_json::from_str(&line) {
                    Ok(v) => v,
                    Err(_) => {
                        skipped += 1;
                        continue;
                    }
                };
                let key = value_key_from_item(&v, &key_refs);
                if let Some(alias) = emit_key_as {
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert(alias.into(), json!(key));
                    }
                }
                let key = if let Some(g) = type_to_group.get(&key) {
                    g.clone()
                } else {
                    key
                };
                (key, v)
            }
            _ => {
                let cut = cut_line(&line, layout, false);
                let key = key_from_cut(&cut, &key_refs);
                let mapped = if !type_to_group.is_empty() {
                    match type_to_group.get(&key) {
                        Some(g) => g.clone(),
                        None => {
                            skipped += 1;
                            continue;
                        }
                    }
                } else {
                    key.clone()
                };

                let mut obj = Map::new();
                if keep_raw {
                    obj.insert("raw".into(), json!(line));
                    obj.insert("lineLength".into(), json!(line.len()));
                }
                for (k, v) in cut {
                    obj.insert(k, v);
                }
                if let Some(alias) = emit_key_as {
                    obj.insert(alias.into(), json!(key));
                }
                (mapped, Value::Object(obj))
            }
        };

        total_records += 1;
        if !writers.contains_key(&partition_key) {
            let stem = safe_file_stem(&partition_key);
            let path = out_dir.join(format!("{stem}.ndjson"));
            let f = std::fs::File::create(&path).map_err(|e| NodeError::msg(e.to_string()))?;
            writers.insert(partition_key.clone(), (path, f, 0));
        }
        let entry = writers.get_mut(&partition_key).expect("just inserted");
        let line_out =
            serde_json::to_string(&record_json).map_err(|e| NodeError::msg(e.to_string()))?;
        writeln!(entry.1, "{line_out}").map_err(|e| NodeError::msg(e.to_string()))?;
        entry.2 += 1;
    }

    // When groups were configured, ensure every group key exists (empty file OK)
    // so a downstream Switch can unlock every case branch.
    for group_key in type_to_group.values() {
        if writers.contains_key(group_key) {
            continue;
        }
        let stem = safe_file_stem(group_key);
        let path = out_dir.join(format!("{stem}.ndjson"));
        let f = std::fs::File::create(&path).map_err(|e| NodeError::msg(e.to_string()))?;
        writers.insert(group_key.clone(), (path, f, 0));
    }

    let mut out: Vec<Value> = writers
        .into_iter()
        .map(|(key, (path, mut f, count))| {
            let _ = f.flush();
            json!({
                "key": key,
                "path": path.to_string_lossy().replace('\\', "/"),
                "count": count,
                "format": "ndjson",
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.get("key")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .cmp(b.get("key").and_then(|v| v.as_str()).unwrap_or(""))
    });

    let source = source_path.to_string_lossy().replace('\\', "/");
    let dest = out_dir.to_string_lossy().replace('\\', "/");
    for item in &mut out {
        if let Some(obj) = item.as_object_mut() {
            obj.insert("sourcePath".into(), json!(source));
            obj.insert("outputDir".into(), json!(dest));
            obj.insert("totalLines".into(), json!(total_lines));
            obj.insert("totalRecords".into(), json!(total_records));
            obj.insert("skipped".into(), json!(skipped));
        }
    }
    if out.is_empty() {
        out.push(json!({
            "key": null,
            "path": null,
            "count": 0,
            "sourcePath": source,
            "outputDir": dest,
            "totalLines": total_lines,
            "totalRecords": total_records,
            "skipped": skipped,
            "note": "no partitions written",
        }));
    }
    Ok(out)
}

pub fn register(registry: &mut NodeRegistry) {
    registry.register(Arc::new(PartitionFileNode));
}
