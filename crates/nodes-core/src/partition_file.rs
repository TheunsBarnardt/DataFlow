//! Stream a large text/NDJSON file into per-key partition files on disk.
//! Emits one small summary item per partition — never millions of canvas rows.

use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeRegistry, NodeResult, PortDef,
};
use serde_json::{json, Value};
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

fn eod_record_type(line: &str) -> Option<String> {
    let raw = line.trim_end_matches(['\r', '\n']);
    if raw.len() < 12 {
        return None;
    }
    Some(raw[10..12].to_string())
}

fn eod_structure_key(line: &str) -> Option<String> {
    let raw = line.trim_end_matches(['\r', '\n']);
    if raw.len() < 15 {
        return eod_record_type(raw);
    }
    // recordType (10..12) + subType (13..15) — matches existing EOD sample tooling.
    Some(format!("{}{}", &raw[10..12], &raw[13..15]))
}

fn eod_parse_line(line: &str) -> Option<Value> {
    let raw = line.trim_end_matches(['\r', '\n']);
    if raw.len() < 12 {
        return None;
    }
    let record_type = raw[10..12].to_string();
    let sub_type = if raw.len() >= 15 {
        raw[13..15].to_string()
    } else {
        String::new()
    };
    let structure_key = if sub_type.is_empty() {
        record_type.clone()
    } else {
        format!("{record_type}{sub_type}")
    };
    let sector_code = raw.get(0..8).unwrap_or("").trim().to_string();
    let instrument_alpha = raw.get(8..10).unwrap_or("").trim().to_string();
    let continuation = raw.get(15..17).unwrap_or("").to_string();
    let run_date = raw.get(17..25).unwrap_or("").to_string();
    let board = raw.get(25..29).unwrap_or("").trim().to_string();
    let market = raw.get(29..33).unwrap_or("").trim().to_string();
    let exchange = raw.get(33..37).unwrap_or("").trim().to_string();
    let payload = raw.get(37..).unwrap_or("").to_string();
    Some(json!({
        "recordType": record_type,
        "subType": sub_type,
        "structureKey": structure_key,
        "sectorCode": sector_code,
        "instrumentAlpha": instrument_alpha,
        "continuationSequence": continuation,
        "runDate": run_date,
        "board": board,
        "market": market,
        "exchange": exchange,
        "payload": payload,
        "lineLength": raw.len(),
    }))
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

pub struct PartitionFileNode;

#[async_trait]
impl NodeExecutor for PartitionFileNode {
    fn metadata(&self) -> NodeMetadata {
        meta()
    }

    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let source = path_from_ctx(&ctx)?;
        let source_path = resolve(&source)?;
        let format = param_str(&ctx.node.parameters, "format").unwrap_or("eodFixedWidth");
        let group_by = param_str(&ctx.node.parameters, "groupBy").unwrap_or("recordType");
        let json_field = param_str(&ctx.node.parameters, "field").unwrap_or("recordType");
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
        let group_by = group_by.to_string();
        let json_field = json_field.to_string();

        let result = tokio::task::spawn_blocking(move || {
            partition_blocking(
                &source_clone,
                &out_dir_clone,
                &format,
                &group_by,
                &json_field,
                &type_to_group,
            )
        })
        .await
        .map_err(|e| NodeError::msg(e.to_string()))??;

        Ok(NodeResult::single(result))
    }
}

fn partition_blocking(
    source_path: &Path,
    out_dir: &Path,
    format: &str,
    group_by: &str,
    json_field: &str,
    type_to_group: &HashMap<String, String>,
) -> Result<Vec<Value>, NodeError> {
    let file = std::fs::File::open(source_path).map_err(|e| NodeError::msg(e.to_string()))?;
    let reader = BufReader::with_capacity(1024 * 1024, file);

    let mut writers: HashMap<String, (PathBuf, std::fs::File, u64)> = HashMap::new();
    let mut total_lines: u64 = 0;
    let mut total_records: u64 = 0;
    let mut skipped: u64 = 0;

    for line_res in reader.lines() {
        let line = line_res.map_err(|e| NodeError::msg(e.to_string()))?;
        total_lines += 1;
        if line.trim().is_empty() {
            skipped += 1;
            continue;
        }

        let (partition_key, record_json) = match format {
            "ndjson" | "jsonl" => {
                let v: Value = match serde_json::from_str(&line) {
                    Ok(v) => v,
                    Err(_) => {
                        skipped += 1;
                        continue;
                    }
                };
                let key = v
                    .get(json_field)
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let key = if let Some(g) = type_to_group.get(&key) {
                    g.clone()
                } else {
                    key
                };
                (key, v)
            }
            _ => {
                // eodFixedWidth
                let Some(rec) = eod_parse_line(&line) else {
                    skipped += 1;
                    continue;
                };
                let record_type = eod_record_type(&line).unwrap_or_else(|| "UNK".into());
                let key = if !type_to_group.is_empty() {
                    // Named groups always key off recordType (DE→de, VO→tops, …).
                    match type_to_group.get(&record_type) {
                        Some(g) => g.clone(),
                        None => {
                            skipped += 1;
                            continue;
                        }
                    }
                } else if group_by == "structureKey" {
                    eod_structure_key(&line).unwrap_or(record_type)
                } else {
                    record_type
                };
                (key, rec)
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
        let line_out = serde_json::to_string(&record_json).map_err(|e| NodeError::msg(e.to_string()))?;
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

    // Attach totals on every item so children can show progress without a fan-in.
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
