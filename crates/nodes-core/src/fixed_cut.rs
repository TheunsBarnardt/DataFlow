//! Fixed-width field splitter — classic flat-file column layout.
//!
//! Layout is configuration (name / start+length / type / decimals / align / pad / sign),
//! not a product-specific format. Same rules as standard ETL fixed-width readers.

use crate::fixed_width::{cut_line, parse_layout};
use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeRegistry, NodeResult, PortDef,
};
use serde_json::{Map, Value};
use std::sync::Arc;

fn meta() -> NodeMetadata {
    NodeMetadata {
        type_name: "fixedCut".into(),
        display_name: "Fixed Width".into(),
        category: "files".into(),
        description:
            "Split fixed-width columns by layout (type, decimals, date format, align, pad, sign)"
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

fn source_text(item: &Value, source_field: &str) -> Option<String> {
    if !source_field.is_empty() {
        return item
            .get(source_field)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
    }
    for key in ["raw", "line", "content", "text", "payload"] {
        if let Some(s) = item.get(key).and_then(|v| v.as_str()) {
            return Some(s.to_string());
        }
    }
    None
}

fn apply_trim(s: &str, mode: &str) -> String {
    match mode {
        "left" => s.trim_start().to_string(),
        "right" => s.trim_end().to_string(),
        "both" => s.trim().to_string(),
        _ => s.to_string(),
    }
}

pub struct FixedCutNode;

#[async_trait]
impl NodeExecutor for FixedCutNode {
    fn metadata(&self) -> NodeMetadata {
        meta()
    }

    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let fields_raw = ctx
            .node
            .parameters
            .get("fields")
            .ok_or_else(|| NodeError::Config("fixedCut requires fields layout".into()))?;
        let fields = parse_layout(fields_raw)?;
        let source_field = ctx
            .node
            .parameters
            .get("sourceField")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let trim_source = ctx
            .node
            .parameters
            .get("trimSource")
            .and_then(|v| v.as_str())
            .unwrap_or("none");
        let keep_other = ctx
            .node
            .parameters
            .get("keepOtherFields")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let nest_under = ctx
            .node
            .parameters
            .get("nestUnder")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let include_filler = ctx
            .node
            .parameters
            .get("includeFiller")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if let Some(literal) = ctx
            .node
            .parameters
            .get("text")
            .or_else(|| ctx.node.parameters.get("content"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            if ctx.input_items.is_empty() {
                let src = apply_trim(literal, trim_source);
                let cut = cut_line(&src, &fields, include_filler);
                return Ok(NodeResult::single(vec![Value::Object(cut)]));
            }
        }

        if ctx.input_items.is_empty() {
            return Ok(NodeResult::single(vec![]));
        }

        let mut out = Vec::with_capacity(ctx.input_items.len());
        for item in &ctx.input_items {
            let Some(text) = source_text(item, &source_field) else {
                out.push(item.clone());
                continue;
            };
            let src = apply_trim(&text, trim_source);
            let cut = cut_line(&src, &fields, include_filler);

            let mut result = if keep_other {
                match item {
                    Value::Object(m) => m.clone(),
                    other => {
                        let mut m = Map::new();
                        m.insert("_item".into(), other.clone());
                        m
                    }
                }
            } else {
                Map::new()
            };

            if nest_under.is_empty() {
                for (k, v) in cut {
                    result.insert(k, v);
                }
            } else {
                result.insert(nest_under.clone(), Value::Object(cut));
            }
            out.push(Value::Object(result));
        }

        Ok(NodeResult::single(out))
    }
}

pub fn register(registry: &mut NodeRegistry) {
    registry.register(Arc::new(FixedCutNode));
}
