//! MSSQL stored-proc picker + Parameter / Type / Length / Default / Value table.
//! Discovery fills the table when available; users can always add/edit rows manually.

use dioxus::prelude::*;
use serde_json::{json, Map, Value};

use super::expression_field::ExpressionField;
use crate::components::icons::Trash2;
use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Input, Select, SelectOption, Table, TableBody, TableCell,
    TableHead, TableHeader, TableRow, TableWrapper,
};

const SCALAR_TYPES: &[&str] = &[
    "nvarchar",
    "varchar",
    "nchar",
    "char",
    "int",
    "bigint",
    "smallint",
    "tinyint",
    "bit",
    "decimal",
    "numeric",
    "float",
    "real",
    "money",
    "smallmoney",
    "datetime",
    "datetime2",
    "date",
    "time",
    "datetimeoffset",
    "uniqueidentifier",
    "varbinary",
    "binary",
    "xml",
];

#[derive(Clone, Debug, PartialEq)]
struct SigParam {
    name: String,
    kind: String,
    sql_type: String,
    base_type: String,
    length: String,
    has_default: bool,
    default_value: String,
    type_name: String,
    columns: Vec<Value>,
    /// When true, name/kind/type came from SQL metadata (still editable for rescue edits).
    from_catalog: bool,
}

impl SigParam {
    fn scalar(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: "scalar".into(),
            sql_type: "nvarchar(200)".into(),
            base_type: "nvarchar".into(),
            length: "200".into(),
            has_default: false,
            default_value: String::new(),
            type_name: String::new(),
            columns: Vec::new(),
            from_catalog: false,
        }
    }

    fn tvp(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: "tvp".into(),
            sql_type: "ai.BranchList".into(),
            base_type: "table".into(),
            length: String::new(),
            has_default: false,
            default_value: String::new(),
            type_name: "ai.BranchList".into(),
            columns: vec![json!("BranchCode")],
            from_catalog: false,
        }
    }

    fn from_value(v: &Value) -> Option<Self> {
        let name = v.get("name")?.as_str()?.trim().to_string();
        if name.is_empty() {
            return None;
        }
        let kind = v
            .get("kind")
            .and_then(|x| x.as_str())
            .unwrap_or("scalar")
            .to_string();
        let sql_type = v
            .get("sqlType")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let base_type = v
            .get("baseType")
            .and_then(|x| x.as_str())
            .unwrap_or(if kind == "tvp" { "table" } else { "nvarchar" })
            .to_string();
        let (parsed_base, parsed_len) = split_sql_type(&sql_type);
        let base_type = if base_type.is_empty() {
            parsed_base
        } else {
            base_type
        };
        let length = if kind == "tvp" {
            String::new()
        } else if !parsed_len.is_empty() {
            parsed_len
        } else {
            length_hint_from_meta(v)
        };
        let has_default = v
            .get("hasDefault")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let default_value = v
            .get("defaultValue")
            .map(|x| match x {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let type_name = v
            .get("typeName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let columns = v
            .get("columns")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        let sql_type = if kind == "tvp" {
            if type_name.is_empty() {
                sql_type
            } else {
                type_name.clone()
            }
        } else {
            join_sql_type(&base_type, &length)
        };
        Some(Self {
            name,
            kind,
            sql_type,
            base_type,
            length,
            has_default,
            default_value,
            type_name,
            columns,
            from_catalog: v
                .get("fromCatalog")
                .and_then(|x| x.as_bool())
                .unwrap_or(true),
        })
    }

    fn sync_sql_type(&mut self) {
        if self.kind == "tvp" {
            let tn = if self.type_name.trim().is_empty() {
                self.sql_type.clone()
            } else {
                self.type_name.clone()
            };
            self.type_name = tn.clone();
            self.sql_type = tn;
            self.base_type = "table".into();
            self.length.clear();
        } else {
            self.sql_type = join_sql_type(&self.base_type, &self.length);
        }
    }
}

fn split_sql_type(sql_type: &str) -> (String, String) {
    let raw = sql_type.trim();
    if raw.is_empty() {
        return (String::new(), String::new());
    }
    // TVP display sometimes looks like "ai.BranchList (col …)" — keep full name, no length.
    if raw.contains('.') && !raw.contains('(') {
        return (raw.to_string(), String::new());
    }
    if let Some((base, rest)) = raw.split_once('(') {
        let base = base.trim().to_ascii_lowercase();
        let len = rest.trim().trim_end_matches(')').trim().to_string();
        // Ignore bloated TVP summaries: "ai.BranchList (BranchCode nvarchar(50))"
        if base.contains('.') {
            return (base, String::new());
        }
        (base, len)
    } else {
        (raw.to_ascii_lowercase(), String::new())
    }
}

fn join_sql_type(base: &str, length: &str) -> String {
    let base = base.trim();
    let length = length.trim();
    if base.is_empty() {
        return String::new();
    }
    if length.is_empty() || !type_needs_length(base) {
        base.to_ascii_lowercase()
    } else {
        format!("{}({})", base.to_ascii_lowercase(), length)
    }
}

fn type_needs_length(base: &str) -> bool {
    matches!(
        base.trim().to_ascii_lowercase().as_str(),
        "varchar"
            | "nvarchar"
            | "char"
            | "nchar"
            | "varbinary"
            | "binary"
            | "decimal"
            | "numeric"
            | "float"
            | "datetime2"
            | "datetimeoffset"
            | "time"
    )
}

fn length_hint_from_meta(v: &Value) -> String {
    let max_length = v.get("maxLength").and_then(|x| x.as_i64()).unwrap_or(0);
    let precision = v.get("precision").and_then(|x| x.as_u64()).unwrap_or(0);
    let scale = v.get("scale").and_then(|x| x.as_u64()).unwrap_or(0);
    let base = v
        .get("baseType")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match base.as_str() {
        "nvarchar" | "nchar" => {
            if max_length < 0 {
                "max".into()
            } else if max_length > 0 {
                (max_length / 2).to_string()
            } else {
                String::new()
            }
        }
        "varchar" | "char" | "varbinary" | "binary" => {
            if max_length < 0 {
                "max".into()
            } else if max_length > 0 {
                max_length.to_string()
            } else {
                String::new()
            }
        }
        "decimal" | "numeric" => {
            if precision > 0 {
                format!("{precision},{scale}")
            } else {
                String::new()
            }
        }
        "float" | "datetime2" | "datetimeoffset" | "time" => {
            if precision > 0 {
                precision.to_string()
            } else if scale > 0 {
                scale.to_string()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn value_as_expr_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn column_names(columns: &[Value]) -> Vec<String> {
    columns
        .iter()
        .filter_map(|c| {
            if let Some(s) = c.as_str() {
                Some(s.to_string())
            } else {
                c.get("name")
                    .and_then(|n| n.as_str())
                    .map(|s| s.to_string())
            }
        })
        .collect()
}

fn columns_csv(columns: &[Value]) -> String {
    column_names(columns).join(", ")
}

fn parse_columns_csv(raw: &str) -> Vec<Value> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_string()))
        .collect()
}

/// Build runtime `parameters` / `tableParameters` / `parameterMeta` from rows + value map.
fn build_persisted(sig: &[SigParam], values: &Map<String, Value>) -> (Value, Value, Value) {
    let mut scalars = Map::new();
    let mut tables = Map::new();
    let mut meta = Map::new();

    for p in sig {
        let name = p.name.trim();
        if name.is_empty() {
            continue;
        }
        let raw = values.get(name).cloned().unwrap_or(Value::Null);
        let expr = value_as_expr_string(&raw);
        let empty = expr.trim().is_empty();

        let mut meta_entry = Map::new();
        meta_entry.insert("kind".into(), json!(p.kind));
        meta_entry.insert("sqlType".into(), json!(p.sql_type));
        meta_entry.insert("baseType".into(), json!(p.base_type));
        meta_entry.insert("hasDefault".into(), json!(p.has_default));
        meta_entry.insert("fromCatalog".into(), json!(p.from_catalog));
        if p.has_default && !p.default_value.is_empty() {
            meta_entry.insert("defaultValue".into(), json!(p.default_value));
        }

        if p.kind == "tvp" {
            let type_name = if p.type_name.trim().is_empty() {
                p.sql_type.clone()
            } else {
                p.type_name.clone()
            };
            meta_entry.insert("typeName".into(), json!(type_name));
            meta_entry.insert("columns".into(), Value::Array(p.columns.clone()));
            let cols = if p.columns.is_empty() {
                json!(["BranchCode"])
            } else {
                Value::Array(p.columns.clone())
            };
            let rows_val = if empty {
                Value::String(String::new())
            } else {
                raw
            };
            tables.insert(
                name.to_string(),
                json!({
                    "typeName": type_name,
                    "columns": cols,
                    "rows": rows_val,
                }),
            );
        } else if empty && p.has_default {
            // omit — SQL default applies
        } else {
            scalars.insert(name.to_string(), Value::String(expr));
        }
        meta.insert(name.to_string(), Value::Object(meta_entry));
    }

    (
        Value::Object(scalars),
        Value::Object(tables),
        Value::Object(meta),
    )
}

fn hydrate_values(
    sig: &[SigParam],
    parameters: &Value,
    table_parameters: &Value,
) -> Map<String, Value> {
    let mut values = Map::new();
    let scalars = parameters.as_object();
    let tables = table_parameters.as_object();
    for p in sig {
        if p.name.trim().is_empty() {
            continue;
        }
        if p.kind == "tvp" {
            let rows = tables
                .and_then(|t| t.get(&p.name))
                .and_then(|spec| spec.get("rows"))
                .cloned()
                .unwrap_or(Value::Null);
            values.insert(p.name.clone(), rows);
        } else {
            let v = scalars
                .and_then(|s| s.get(&p.name))
                .cloned()
                .unwrap_or(Value::Null);
            values.insert(p.name.clone(), v);
        }
    }
    if let Some(obj) = scalars {
        for (k, v) in obj {
            values.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    if let Some(obj) = tables {
        for (k, spec) in obj {
            if !values.contains_key(k) {
                if let Some(rows) = spec.get("rows") {
                    values.insert(k.clone(), rows.clone());
                }
            }
        }
    }
    values
}

/// When discovery is empty, rebuild editable rows from saved node params.
fn rows_from_saved_parameters(parameters: &Value) -> Vec<SigParam> {
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();

    if let Some(meta) = parameters.get("parameterMeta").and_then(|m| m.as_object()) {
        for (name, m) in meta {
            let mut obj = m.clone();
            if let Some(map) = obj.as_object_mut() {
                map.entry("name".to_string())
                    .or_insert_with(|| json!(name));
                map.insert("fromCatalog".into(), json!(false));
            }
            if let Some(mut p) = SigParam::from_value(&obj) {
                p.from_catalog = false;
                seen.insert(p.name.clone());
                rows.push(p);
            }
        }
    }

    if let Some(obj) = parameters.get("parameters").and_then(|v| v.as_object()) {
        for (name, _) in obj {
            if seen.contains(name) {
                continue;
            }
            let mut p = SigParam::scalar(name.clone());
            p.from_catalog = false;
            seen.insert(name.clone());
            rows.push(p);
        }
    }

    if let Some(obj) = parameters.get("tableParameters").and_then(|v| v.as_object()) {
        for (name, spec) in obj {
            if seen.contains(name) {
                continue;
            }
            let mut p = SigParam::tvp(name.clone());
            if let Some(tn) = spec.get("typeName").and_then(|v| v.as_str()) {
                p.type_name = tn.to_string();
                p.sql_type = tn.to_string();
            }
            if let Some(cols) = spec.get("columns").and_then(|c| c.as_array()) {
                p.columns = cols.clone();
            }
            p.from_catalog = false;
            seen.insert(name.clone());
            rows.push(p);
        }
    }

    rows
}

fn emit_rows(
    rows: &[SigParam],
    values: &Map<String, Value>,
    on_patches: EventHandler<Vec<(String, Value)>>,
) {
    let (scalars, tables, meta) = build_persisted(rows, values);
    on_patches.call(vec![
        ("parameters".into(), scalars),
        ("tableParameters".into(), tables),
        ("parameterMeta".into(), meta),
    ]);
}

fn clear_procedure_params(on_patches: EventHandler<Vec<(String, Value)>>, procedure: String) {
    on_patches.call(vec![
        ("procedure".into(), Value::String(procedure)),
        ("parameters".into(), json!({})),
        ("tableParameters".into(), json!({})),
        ("parameterMeta".into(), json!({})),
    ]);
}

#[component]
pub fn MssqlProcParamsEditor(
    /// Full node parameters object (credentialId, procedure, parameters, tableParameters, …).
    parameters: Value,
    on_patches: EventHandler<Vec<(String, Value)>>,
    #[props(default)] expr_bus: Option<Signal<Option<String>>>,
    #[props(default)] active_field: Option<Signal<Option<String>>>,
    #[props(default)] id_prefix: Option<String>,
) -> Element {
    let id_prefix = id_prefix.unwrap_or_else(|| "mssql-proc".into());
    let credential_id = parameters
        .get("credentialId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let procedure = parameters
        .get("procedure")
        .or_else(|| parameters.get("procedureName"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let proc_list = use_signal(Vec::<String>::new);
    let mut proc_filter = use_signal(String::new);
    let mut sig_rows = use_signal(|| rows_from_saved_parameters(&parameters));
    let proc_error = use_signal(|| Option::<String>::None);
    let sig_error = use_signal(|| Option::<String>::None);
    let sig_status = use_signal(|| Option::<String>::None);
    let loading_procs = use_signal(|| false);
    let loading_sig = use_signal(|| false);
    let loaded_cred = use_signal(String::new);
    let loaded_proc = use_signal(String::new);
    // Bumped on Refresh / procedure change so the signature effect always re-runs.
    let sig_reload = use_signal(|| 0u64);
    let sig_request_id = use_signal(|| 0u64);

    let mut tracked_cred = use_signal(|| credential_id.clone());
    let mut tracked_proc = use_signal(|| procedure.clone());
    let mut tracked_params = use_signal(|| parameters.clone());
    if tracked_cred.peek().as_str() != credential_id {
        tracked_cred.set(credential_id.clone());
    }
    if tracked_proc.peek().as_str() != procedure {
        tracked_proc.set(procedure.clone());
    }
    if &*tracked_params.peek() != &parameters {
        tracked_params.set(parameters.clone());
    }

    // Load procedure list when credential changes.
    {
        let mut proc_list = proc_list;
        let mut proc_error = proc_error;
        let mut loading_procs = loading_procs;
        let mut loaded_cred = loaded_cred;
        use_effect(move || {
            let cred = tracked_cred();
            if cred.is_empty() {
                proc_list.set(Vec::new());
                loaded_cred.set(String::new());
                return;
            }
            // peek: writing loaded_cred must not re-enter this effect.
            if loaded_cred.peek().as_str() == cred && !proc_list.peek().is_empty() {
                return;
            }
            loading_procs.set(true);
            proc_error.set(None);
            spawn(async move {
                let path = format!("/api/credentials/{cred}/mssql/procedures");
                let res = crate::api::post_json(&path, json!({})).await;
                loading_procs.set(false);
                match res {
                    Ok(v) => {
                        let list: Vec<String> = v
                            .get("procedures")
                            .and_then(|a| a.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        proc_list.set(list);
                        loaded_cred.set(cred);
                    }
                    Err(e) => {
                        proc_error.set(Some(e));
                        proc_list.set(Vec::new());
                    }
                }
            });
        });
    }

    // Load signature when procedure / credential / reload token changes.
    {
        let mut sig_rows = sig_rows;
        let mut sig_error = sig_error;
        let mut sig_status = sig_status;
        let mut loading_sig = loading_sig;
        let mut loaded_proc = loaded_proc;
        let mut sig_request_id = sig_request_id;
        let on_patches = on_patches;
        use_effect(move || {
            let cred = tracked_cred();
            let proc = tracked_proc();
            let reload = sig_reload();
            let parameters = tracked_params.peek().clone();
            if cred.is_empty() || proc.is_empty() {
                return;
            }
            // Include reload counter so Refresh re-fetches the same procedure.
            let cache_key = format!("{cred}::{proc}#{reload}");
            // peek so loaded_proc.set(...) after fetch does not re-trigger this effect.
            if loaded_proc.peek().as_str() == cache_key {
                return;
            }

            let req_id = {
                let next = sig_request_id.peek().saturating_add(1);
                sig_request_id.set(next);
                next
            };
            loading_sig.set(true);
            sig_error.set(None);
            sig_status.set(None);
            spawn(async move {
                let path = format!("/api/credentials/{cred}/mssql/procedures/signature");
                let res =
                    crate::api::post_json(&path, json!({ "procedure": proc.clone() })).await;

                // Ignore only if a newer request started OR the user picked another SP.
                let still_current =
                    *sig_request_id.peek() == req_id && tracked_proc.peek().as_str() == proc;
                if !still_current {
                    return;
                }
                loading_sig.set(false);
                match res {
                    Ok(v) => {
                        let rows: Vec<SigParam> = v
                            .get("parameters")
                            .and_then(|a| a.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| {
                                        let mut p = SigParam::from_value(x)?;
                                        p.from_catalog = true;
                                        Some(p)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        // Keep prior expression values for names that still exist.
                        let prev_values = hydrate_values(
                            &rows,
                            parameters.get("parameters").unwrap_or(&Value::Null),
                            parameters.get("tableParameters").unwrap_or(&Value::Null),
                        );
                        // Set local rows first so the table updates even if parent
                        // patch round-trip is slow or Select thrash intervenes.
                        sig_rows.set(rows.clone());
                        loaded_proc.set(cache_key);
                        emit_rows(&rows, &prev_values, on_patches);
                        sig_error.set(None);
                        if rows.is_empty() {
                            sig_status.set(Some(
                                "This procedure has no parameters (nothing to map)."
                                    .into(),
                            ));
                        } else {
                            sig_status.set(Some(format!(
                                "Loaded {} parameter{} from SQL Server.",
                                rows.len(),
                                if rows.len() == 1 { "" } else { "s" }
                            )));
                        }
                    }
                    Err(e) => {
                        let rows = rows_from_saved_parameters(&parameters);
                        sig_rows.set(rows.clone());
                        let values = hydrate_values(
                            &rows,
                            parameters.get("parameters").unwrap_or(&Value::Null),
                            parameters.get("tableParameters").unwrap_or(&Value::Null),
                        );
                        loaded_proc.set(cache_key);
                        emit_rows(&rows, &values, on_patches);
                        sig_status.set(None);
                        sig_error.set(Some(format!(
                            "{e} — add or edit parameters manually below."
                        )));
                    }
                }
            });
        });
    }

    let filtered_procs: Vec<String> = {
        let filter = proc_filter().trim().to_ascii_lowercase();
        let list = proc_list();
        if filter.is_empty() {
            list
        } else {
            list.into_iter()
                .filter(|p| p.to_ascii_lowercase().contains(&filter))
                .collect()
        }
    };

    let typed_filter = proc_filter().trim().to_string();
    let show_use_typed = !typed_filter.is_empty()
        && !filtered_procs.iter().any(|p| p.eq_ignore_ascii_case(&typed_filter))
        && typed_filter != procedure;

    let rows = sig_rows();
    let scalar_params = parameters
        .get("parameters")
        .cloned()
        .unwrap_or(json!({}));
    let table_params = parameters
        .get("tableParameters")
        .cloned()
        .unwrap_or(json!({}));
    let value_map = hydrate_values(&rows, &scalar_params, &table_params);

    rsx! {
        div { class: "flex flex-col gap-2",
            if credential_id.is_empty() {
                p { class: "text-xs text-muted-foreground",
                    "Select a credential to load stored procedures from SQL Server (optional — you can still add parameters manually)."
                }
            } else {
                div { class: "flex flex-col gap-1.5",
                    div { class: "flex items-center gap-2",
                        Input {
                            class: Some("h-8 flex-1 text-xs".into()),
                            placeholder: Some("Filter procedures…".into()),
                            value: proc_filter(),
                            oninput: move |e: FormEvent| proc_filter.set(e.value()),
                        }
                        Button {
                            size: ButtonSize::Sm,
                            variant: ButtonVariant::Outline,
                            class: Some("h-8 shrink-0 px-2 text-[11px]".into()),
                            disabled: loading_procs() || loading_sig() || credential_id.is_empty(),
                            onclick: {
                                let mut proc_list = proc_list;
                                let mut proc_error = proc_error;
                                let mut loading_procs = loading_procs;
                                let mut loaded_cred = loaded_cred;
                                let mut loaded_proc = loaded_proc;
                                let mut sig_error = sig_error;
                                let mut sig_status = sig_status;
                                let mut sig_reload = sig_reload;
                                move |_| {
                                    loaded_cred.set(String::new());
                                    loaded_proc.set(String::new());
                                    sig_error.set(None);
                                    sig_status.set(None);
                                    proc_error.set(None);
                                    // Force signature re-fetch for the current procedure.
                                    let next_reload = sig_reload().saturating_add(1);
                                    sig_reload.set(next_reload);
                                    loading_procs.set(true);
                                    let cred = tracked_cred();
                                    spawn(async move {
                                        let path = format!("/api/credentials/{cred}/mssql/procedures");
                                        let res = crate::api::post_json(&path, json!({})).await;
                                        loading_procs.set(false);
                                        match res {
                                            Ok(v) => {
                                                let list: Vec<String> = v
                                                    .get("procedures")
                                                    .and_then(|a| a.as_array())
                                                    .map(|arr| {
                                                        arr.iter()
                                                            .filter_map(|x| x.as_str().map(str::to_string))
                                                            .collect()
                                                    })
                                                    .unwrap_or_default();
                                                proc_list.set(list);
                                                loaded_cred.set(cred);
                                            }
                                            Err(e) => proc_error.set(Some(e)),
                                        }
                                    });
                                }
                            },
                            if loading_procs() || loading_sig() { "Loading…" } else { "Refresh" }
                        }
                    }
                    // Raw <option> only — never write option.selected (volatile in WebView).
                    // Controlled by select.value; blank onchange must not clear procedure.
                    Select {
                        id: Some(format!("{id_prefix}-procedure")),
                        class: Some("bf-select h-8 w-full text-xs".into()),
                        value: procedure.clone(),
                        disabled: loading_procs(),
                        onchange: {
                            let on_patches = on_patches;
                            let current = procedure.clone();
                            let mut loaded_proc = loaded_proc;
                            let mut tracked_proc = tracked_proc;
                            let mut sig_error = sig_error;
                            let mut sig_status = sig_status;
                            let mut sig_reload = sig_reload;
                            let mut loading_sig = loading_sig;
                            move |e: FormEvent| {
                                let next = e.value();
                                // Ignore blank / no-op events from option-list re-renders.
                                // A blank event must never clear a real procedure selection.
                                if next.trim().is_empty() || next == current {
                                    return;
                                }
                                loaded_proc.set(String::new());
                                tracked_proc.set(next.clone());
                                // Keep existing rows visible until the new signature arrives
                                // so thrash cannot leave an empty table.
                                loading_sig.set(true);
                                sig_error.set(None);
                                sig_status.set(Some("Loading procedure parameters…".into()));
                                let next_reload = sig_reload().saturating_add(1);
                                sig_reload.set(next_reload);
                                clear_procedure_params(on_patches, next);
                            }
                        },
                        option {
                            key: "proc-placeholder-{id_prefix}",
                            value: "",
                            "Select procedure…"
                        }
                        // Keep the current procedure mounted with a stable key so filter
                        // diffs cannot remove it and fall through to the placeholder.
                        if !procedure.is_empty() {
                            option {
                                key: "proc-current-{procedure}",
                                value: "{procedure}",
                                "{procedure}"
                            }
                        }
                        for p in filtered_procs.iter().filter(|p| {
                            procedure.is_empty() || *p != &procedure
                        }) {
                            option {
                                key: "{p}",
                                value: "{p}",
                                "{p}"
                            }
                        }
                    }
                    if show_use_typed {
                        Button {
                            size: ButtonSize::Sm,
                            variant: ButtonVariant::Outline,
                            class: Some("h-7 self-start text-[11px]".into()),
                            onclick: {
                                let on_patches = on_patches;
                                let current = procedure.clone();
                                let mut loaded_proc = loaded_proc;
                                let mut tracked_proc = tracked_proc;
                                let mut sig_error = sig_error;
                                let mut sig_status = sig_status;
                                let mut sig_reload = sig_reload;
                                let mut loading_sig = loading_sig;
                                let typed = typed_filter.clone();
                                move |_| {
                                    if typed.trim().is_empty() || typed == current {
                                        return;
                                    }
                                    loaded_proc.set(String::new());
                                    tracked_proc.set(typed.clone());
                                    loading_sig.set(true);
                                    sig_error.set(None);
                                    sig_status.set(Some("Loading procedure parameters…".into()));
                                    let next_reload = sig_reload().saturating_add(1);
                                    sig_reload.set(next_reload);
                                    clear_procedure_params(on_patches, typed.clone());
                                }
                            },
                            "Use \"{typed_filter}\" as procedure"
                        }
                    }
                }
            }

            if let Some(err) = proc_error() {
                p { class: "text-xs text-destructive", "{err}" }
            }
            if let Some(err) = sig_error() {
                p { class: "text-xs text-amber-600 dark:text-amber-400", "{err}" }
            }
            if let Some(status) = sig_status() {
                p { class: "text-xs text-muted-foreground", "{status}" }
            }
            if loading_sig() {
                p { class: "text-xs text-muted-foreground", "Loading procedure parameters…" }
            }

            TableWrapper {
                class: Some("max-h-[28rem]".into()),
                Table {
                    class: Some("text-xs".into()),
                    TableHeader {
                        TableRow {
                            TableHead { class: Some("w-[22%]".into()), "Parameter" }
                            TableHead { class: Some("w-[18%]".into()), "Type" }
                            TableHead { class: Some("w-[10%]".into()), "Length" }
                            TableHead { class: Some("w-[22%]".into()), "TVP cols" }
                            TableHead { class: Some("w-[14%]".into()), "Default" }
                            TableHead { class: Some("w-[4rem]".into()), "" }
                        }
                    }
                    TableBody {
                        if rows.is_empty() {
                            TableRow {
                                TableCell {
                                    colspan: Some(6),
                                    class: Some("p-3 text-muted-foreground".into()),
                                    if !procedure.is_empty() && !loading_sig() {
                                        "No parameters to map for this procedure. Use Add scalar / Add TVP only if you need to override discovery."
                                    } else {
                                        "No parameters yet. Pick a procedure and Refresh, or add a scalar / TVP manually."
                                    }
                                }
                            }
                        }
                        for (i, p) in rows.iter().cloned().enumerate() {
                            {
                                let name = p.name.clone();
                                let kind = p.kind.clone();
                                let base_type = p.base_type.clone();
                                let length = p.length.clone();
                                let type_name = p.type_name.clone();
                                let cols_text = columns_csv(&p.columns);
                                let default_value = p.default_value.clone();
                                let placeholder = if p.has_default && !p.default_value.is_empty() {
                                    Some(p.default_value.clone())
                                } else if p.kind == "tvp" {
                                    Some("={{ $json.branches }}".into())
                                } else {
                                    Some("={{ $json… }}".into())
                                };
                                let current = value_as_expr_string(
                                    value_map.get(&name).unwrap_or(&Value::Null),
                                );
                                let field_id = format!("{id_prefix}-val-{i}");
                                let rows_snap = rows.clone();
                                let values_snap = value_map.clone();
                                let on_patches_row = on_patches;
                                let is_tvp = kind == "tvp";
                                let needs_len = !is_tvp && type_needs_length(&base_type);
                                let type_options = {
                                    let mut opts: Vec<String> =
                                        SCALAR_TYPES.iter().map(|s| (*s).to_string()).collect();
                                    if !base_type.is_empty()
                                        && !opts.iter().any(|t| t.eq_ignore_ascii_case(&base_type))
                                        && !is_tvp
                                    {
                                        opts.insert(0, base_type.to_ascii_lowercase());
                                    }
                                    opts
                                };
                                // Each parameter is two table rows (meta + value). Zebra tint +
                                // a heavy divider above every group after the first make it
                                // obvious where one parameter ends and the next begins.
                                let zebra = if i % 2 == 0 {
                                    "bg-muted/30 hover:bg-muted/30"
                                } else {
                                    "bg-transparent hover:bg-transparent"
                                };
                                let meta_row_class = if i == 0 {
                                    format!("border-b-0 {zebra}")
                                } else {
                                    format!(
                                        "border-b-0 border-t-4 border-t-border/80 {zebra}"
                                    )
                                };
                                let value_row_class = format!("border-b-0 {zebra}");
                                rsx! {
                                    // Row 1: identity / type metadata
                                    TableRow {
                                        key: "{i}-{name}-meta",
                                        class: Some(meta_row_class),
                                        TableCell {
                                            class: Some("align-middle p-1".into()),
                                            Input {
                                                class: Some("h-8 font-mono text-[11px]".into()),
                                                placeholder: Some("ParamName".into()),
                                                value: name.clone(),
                                                oninput: {
                                                    let mut rows_snap = rows_snap.clone();
                                                    let values_snap = values_snap.clone();
                                                    let on_patches_row = on_patches_row;
                                                    let old_name = name.clone();
                                                    move |e: FormEvent| {
                                                        let next_name = e.value();
                                                        if let Some(row) = rows_snap.get_mut(i) {
                                                            row.name = next_name.clone();
                                                            row.from_catalog = false;
                                                        }
                                                        let mut values = values_snap.clone();
                                                        if let Some(v) = values.remove(&old_name) {
                                                            values.insert(next_name, v);
                                                        }
                                                        sig_rows.set(rows_snap.clone());
                                                        emit_rows(&rows_snap, &values, on_patches_row);
                                                    }
                                                },
                                            }
                                        }
                                        TableCell {
                                            class: Some("align-middle p-1".into()),
                                            if is_tvp {
                                                Input {
                                                    class: Some("h-8 font-mono text-[10px]".into()),
                                                    placeholder: Some("schema.TypeName".into()),
                                                    value: type_name.clone(),
                                                    oninput: {
                                                        let mut rows_snap = rows_snap.clone();
                                                        let values_snap = values_snap.clone();
                                                        let on_patches_row = on_patches_row;
                                                        move |e: FormEvent| {
                                                            let next = e.value();
                                                            if let Some(row) = rows_snap.get_mut(i) {
                                                                row.type_name = next;
                                                                row.from_catalog = false;
                                                                row.sync_sql_type();
                                                            }
                                                            sig_rows.set(rows_snap.clone());
                                                            emit_rows(&rows_snap, &values_snap, on_patches_row);
                                                        }
                                                    },
                                                }
                                            } else {
                                                Select {
                                                    class: Some("bf-select h-8 text-[11px]".into()),
                                                    value: base_type.to_ascii_lowercase(),
                                                    onchange: {
                                                        let mut rows_snap = rows_snap.clone();
                                                        let values_snap = values_snap.clone();
                                                        let on_patches_row = on_patches_row;
                                                        move |e: FormEvent| {
                                                            let next = e.value();
                                                            if let Some(row) = rows_snap.get_mut(i) {
                                                                row.base_type = next.clone();
                                                                if !type_needs_length(&next) {
                                                                    row.length.clear();
                                                                } else if row.length.is_empty()
                                                                    && (next == "nvarchar" || next == "varchar")
                                                                {
                                                                    row.length = "200".into();
                                                                }
                                                                row.from_catalog = false;
                                                                row.sync_sql_type();
                                                            }
                                                            sig_rows.set(rows_snap.clone());
                                                            emit_rows(&rows_snap, &values_snap, on_patches_row);
                                                        }
                                                    },
                                                    for t in type_options.iter() {
                                                        SelectOption {
                                                            key: "{t}",
                                                            value: t.clone(),
                                                            "{t}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        TableCell {
                                            class: Some("align-middle p-1".into()),
                                            if needs_len {
                                                Input {
                                                    class: Some("h-8 font-mono text-[10px]".into()),
                                                    placeholder: Some("200 / max".into()),
                                                    value: length.clone(),
                                                    oninput: {
                                                        let mut rows_snap = rows_snap.clone();
                                                        let values_snap = values_snap.clone();
                                                        let on_patches_row = on_patches_row;
                                                        move |e: FormEvent| {
                                                            if let Some(row) = rows_snap.get_mut(i) {
                                                                row.length = e.value();
                                                                row.from_catalog = false;
                                                                row.sync_sql_type();
                                                            }
                                                            sig_rows.set(rows_snap.clone());
                                                            emit_rows(&rows_snap, &values_snap, on_patches_row);
                                                        }
                                                    },
                                                }
                                            } else {
                                                span { class: "text-muted-foreground", "—" }
                                            }
                                        }
                                        TableCell {
                                            class: Some("align-middle p-1".into()),
                                            if is_tvp {
                                                Input {
                                                    class: Some("h-8 font-mono text-[10px]".into()),
                                                    placeholder: Some("ColA, ColB".into()),
                                                    value: cols_text.clone(),
                                                    oninput: {
                                                        let mut rows_snap = rows_snap.clone();
                                                        let values_snap = values_snap.clone();
                                                        let on_patches_row = on_patches_row;
                                                        move |e: FormEvent| {
                                                            let cols = parse_columns_csv(&e.value());
                                                            if let Some(row) = rows_snap.get_mut(i) {
                                                                row.columns = cols;
                                                                row.from_catalog = false;
                                                            }
                                                            sig_rows.set(rows_snap.clone());
                                                            emit_rows(&rows_snap, &values_snap, on_patches_row);
                                                        }
                                                    },
                                                }
                                            } else {
                                                span { class: "text-muted-foreground", "—" }
                                            }
                                        }
                                        TableCell {
                                            class: Some("align-middle p-1".into()),
                                            if is_tvp {
                                                span { class: "text-muted-foreground", "—" }
                                            } else {
                                                Input {
                                                    class: Some("h-8 font-mono text-[10px]".into()),
                                                    placeholder: Some("optional".into()),
                                                    value: default_value.clone(),
                                                    oninput: {
                                                        let mut rows_snap = rows_snap.clone();
                                                        let values_snap = values_snap.clone();
                                                        let on_patches_row = on_patches_row;
                                                        move |e: FormEvent| {
                                                            let next = e.value();
                                                            if let Some(row) = rows_snap.get_mut(i) {
                                                                row.default_value = next.clone();
                                                                row.has_default = !next.trim().is_empty();
                                                                row.from_catalog = false;
                                                            }
                                                            sig_rows.set(rows_snap.clone());
                                                            emit_rows(&rows_snap, &values_snap, on_patches_row);
                                                        }
                                                    },
                                                }
                                            }
                                        }
                                        TableCell {
                                            class: Some("align-middle p-1".into()),
                                            Button {
                                                size: ButtonSize::Sm,
                                                variant: ButtonVariant::Ghost,
                                                class: Some(
                                                    "h-7 w-7 p-0 text-destructive hover:bg-destructive/10 hover:text-destructive"
                                                        .into(),
                                                ),
                                                title: Some("Delete parameter".into()),
                                                onclick: {
                                                    let mut rows_snap = rows_snap.clone();
                                                    let values_snap = values_snap.clone();
                                                    let on_patches_row = on_patches_row;
                                                    let name = name.clone();
                                                    move |_| {
                                                        rows_snap.remove(i);
                                                        let mut values = values_snap.clone();
                                                        values.remove(&name);
                                                        sig_rows.set(rows_snap.clone());
                                                        emit_rows(&rows_snap, &values, on_patches_row);
                                                    }
                                                },
                                                Trash2 { class: Some("h-3.5 w-3.5".into()) }
                                            }
                                        }
                                    }
                                    // Row 2: value fills the full width (no label)
                                    TableRow {
                                        class: Some(value_row_class),
                                        TableCell {
                                            colspan: Some(6),
                                            class: Some("border-t-0 p-1 pb-2 pt-0".into()),
                                            ExpressionField {
                                                id: Some(field_id),
                                                value: current,
                                                placeholder,
                                                show_suggestions: false,
                                                expr_bus: expr_bus,
                                                active_field: active_field,
                                                on_change: {
                                                    let rows_snap = rows_snap.clone();
                                                    let values_snap = values_snap.clone();
                                                    let on_patches_row = on_patches_row;
                                                    let name = name.clone();
                                                    move |next: String| {
                                                        let mut values = values_snap.clone();
                                                        values.insert(name.clone(), Value::String(next));
                                                        emit_rows(&rows_snap, &values, on_patches_row);
                                                    }
                                                },
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "flex flex-wrap gap-2",
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Outline,
                    class: Some("h-8 text-xs".into()),
                    onclick: {
                        let rows = rows.clone();
                        let values_snap = value_map.clone();
                        let on_patches = on_patches;
                        move |_| {
                            let mut next = rows.clone();
                            let mut n = 1;
                            let mut name = format!("Param{n}");
                            while next.iter().any(|p| p.name == name) {
                                n += 1;
                                name = format!("Param{n}");
                            }
                            next.push(SigParam::scalar(name));
                            sig_rows.set(next.clone());
                            emit_rows(&next, &values_snap, on_patches);
                        }
                    },
                    "Add scalar"
                }
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Outline,
                    class: Some("h-8 text-xs".into()),
                    onclick: {
                        let rows = rows.clone();
                        let values_snap = value_map.clone();
                        let on_patches = on_patches;
                        move |_| {
                            let mut next = rows.clone();
                            let mut n = 1;
                            let mut name = if next.iter().any(|p| p.name == "Branches") {
                                format!("Table{n}")
                            } else {
                                "Branches".into()
                            };
                            while next.iter().any(|p| p.name == name) {
                                n += 1;
                                name = format!("Table{n}");
                            }
                            next.push(SigParam::tvp(name));
                            sig_rows.set(next.clone());
                            emit_rows(&next, &values_snap, on_patches);
                        }
                    },
                    "Add TVP"
                }
            }
        }
    }
}
