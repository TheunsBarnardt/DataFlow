use dioxus::prelude::*;
use serde_json::Value;

use super::condition_builder::{AssignmentsEditor, ConditionBuilder};
use super::credentials_picker::{is_credential_field, CredentialsPicker};
use super::expression_field::ExpressionField;
use super::fixed_width_fields_editor::FixedWidthFieldsEditor;
use super::form_fields_editor::FormFieldsEditor;
use super::key_value_editor::KeyValueEditor;
use super::switch_rules_editor::SwitchRulesEditor;
use super::trigger_times_editor::TriggerTimesEditor;
use super::variable_aware_field::VariableAwareTextarea;
use crate::components::icons::Folder;
use crate::components::node_schemas::FieldDef;
use super::json_schema_properties_editor::JsonSchemaPropertiesEditor;
use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, CodeEditor, Input, Label, Select, SelectOption, Switch,
    Textarea,
};
use crate::format_code::CodeLanguage;

fn value_as_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Native OS file/folder picker for local disk path parameters (desktop only).
#[cfg(feature = "desktop")]
fn pick_disk_path(browse: &str) -> Option<String> {
    let dialog = rfd::FileDialog::new();
    let path = match browse {
        "directory" => dialog.set_title("Select folder").pick_folder(),
        "save" => dialog.set_title("Choose save location").save_file(),
        _ => dialog.set_title("Select file").pick_file(),
    };
    path.map(|p| p.to_string_lossy().into_owned())
}

/// Browsers cannot pick arbitrary disk paths; leave the text field editable.
#[cfg(feature = "web")]
fn pick_disk_path(_browse: &str) -> Option<String> {
    None
}

#[component]
pub fn FieldControl(
    field: FieldDef,
    value: Value,
    on_change: EventHandler<Value>,
    #[props(default)] expr_bus: Option<Signal<Option<String>>>,
    #[props(default)] active_field: Option<Signal<Option<String>>>,
    #[props(default)] on_param_error: Option<EventHandler<String>>,
    /// When set, scopes Monaco/input ids to a node so editors don't share state.
    #[props(default)]
    id_prefix: Option<String>,
) -> Element {
    let id = match &id_prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}-param-{}", field.key),
        _ => format!("param-{}", field.key),
    };

    if is_credential_field(&field.key) || field.credential_type.is_some() {
        let current = value_as_string(&value);
        return rsx! {
            CredentialsPicker {
                id: Some(id),
                value: current,
                credential_type: field.credential_type.clone(),
                on_change: move |next: String| on_change.call(Value::String(next)),
            }
        };
    }

    if field.kind == "boolean" {
        let checked = value.as_bool().unwrap_or(false);
        return rsx! {
            div { class: "flex items-center gap-2",
                Switch {
                    checked,
                    on_checked_change: move |c| on_change.call(Value::Bool(c)),
                }
                Label { class: Some("text-sm font-normal".into()), r#for: Some(id), "{field.label}" }
            }
        };
    }

    if field.kind == "select" {
        let current = value
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                field
                    .default
                    .as_ref()
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_default();
        let options = field.options.clone().unwrap_or_default();
        return rsx! {
            Select {
                id: Some(id.clone()),
                key: "{id}-{current}",
                class: Some("bf-select".into()),
                value: current.clone(),
                onchange: move |e: FormEvent| on_change.call(Value::String(e.value())),
                for opt in options {
                    SelectOption {
                        value: opt.value.clone(),
                        selected: current == opt.value,
                        "{opt.label}"
                    }
                }
            }
        };
    }

    if field.kind == "color" {
        let current = value
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                field
                    .default
                    .as_ref()
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_default();
        let options = field.options.clone().unwrap_or_default();
        let custom_id = format!("{id}-custom");
        return rsx! {
            div { class: "flex flex-wrap items-center gap-2",
                for opt in options {
                    {
                        let selected = current.eq_ignore_ascii_case(&opt.value);
                        let ring = if selected {
                            "ring-2 ring-[var(--brand)] ring-offset-2 ring-offset-background"
                        } else {
                            "ring-1 ring-border hover:ring-muted-foreground/50"
                        };
                        let swatch = opt.value.clone();
                        let title = opt.label.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "size-7 shrink-0 rounded-full {ring}",
                                style: "background:{swatch}",
                                title: "{title}",
                                aria_label: "{title}",
                                onclick: move |_| on_change.call(Value::String(swatch.clone())),
                            }
                        }
                    }
                }
                input {
                    id: "{custom_id}",
                    r#type: "color",
                    class: "h-7 w-7 cursor-pointer rounded-full border border-border bg-transparent p-0",
                    value: if current.starts_with('#') && (current.len() == 4 || current.len() == 7) {
                        current.clone()
                    } else {
                        "#7A5533".into()
                    },
                    title: "Custom color",
                    oninput: move |e: FormEvent| on_change.call(Value::String(e.value())),
                }
            }
        };
    }

    if field.kind == "number" {
        let current = match &value {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        return rsx! {
            Input {
                id: Some(id),
                r#type: Some("number".into()),
                value: current,
                placeholder: field.placeholder.clone(),
                oninput: move |e: FormEvent| {
                    let raw = e.value();
                    if raw.trim().is_empty() {
                        on_change.call(Value::Null);
                    } else if let Ok(n) = raw.parse::<f64>() {
                        on_change.call(serde_json::Number::from_f64(n)
                            .map(Value::Number)
                            .unwrap_or(Value::Null));
                    } else {
                        on_change.call(Value::String(raw));
                    }
                },
            }
        };
    }

    if field.kind == "text" {
        let text = value_as_string(&value);
        return rsx! {
            VariableAwareTextarea {
                id: Some(id),
                value: text,
                placeholder: Some(
                    field
                        .placeholder
                        .clone()
                        .unwrap_or_else(|| "Type $ to insert a variable".into()),
                ),
                on_change: move |next: String| on_change.call(Value::String(next)),
            }
        };
    }

    if field.kind == "code" {
        let text = value_as_string(&value);
        let language = CodeLanguage::from_str(field.language.as_deref().unwrap_or("text"));
        let fill = matches!(language, CodeLanguage::Sql);
        let min_h = if fill { 160 } else { 120 };
        // Keep a signal so CM can re-sync when SQL loads after mount.
        // Only mirror props when the prop itself changes — never clobber a newer
        // local edit (Format / typing) while the parent patch is still in flight.
        let mut code_value = use_signal(|| text.clone());
        let mut last_prop = use_signal(|| text.clone());
        if *last_prop.peek() != text {
            last_prop.set(text.clone());
            code_value.set(text);
        }
        return rsx! {
            CodeEditor {
                value: code_value,
                language,
                language_hint: field.language.clone(),
                height_px: min_h,
                fill,
                placeholder: field.placeholder.clone(),
                id: Some(id.clone()),
                expr_bus,
                active_field,
                on_change: move |next: String| {
                    code_value.set(next.clone());
                    on_change.call(Value::String(next));
                },
            }
        };
    }

    if field.kind == "jsonSchema" {
        return rsx! {
            JsonSchemaPropertiesEditor {
                value: value.clone(),
                on_change,
                on_format_error: on_param_error,
            }
        };
    }

    if field.kind == "json" {
        let text = match &value {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
        };
        let mut json_value = use_signal(|| text.clone());
        let mut last_json_prop = use_signal(|| text.clone());
        if *last_json_prop.peek() != text {
            last_json_prop.set(text.clone());
            json_value.set(text);
        }
        return rsx! {
            CodeEditor {
                value: json_value,
                language: CodeLanguage::Json,
                height_px: 120,
                placeholder: Some(field.placeholder.clone().unwrap_or_else(|| "{ }".into())),
                id: Some(id.clone()),
                expr_bus,
                active_field,
                on_change: move |next: String| {
                    json_value.set(next.clone());
                    let raw = next.trim();
                    if raw.is_empty() {
                        on_change.call(Value::Null);
                        return;
                    }
                    match serde_json::from_str::<Value>(raw) {
                        Ok(parsed) => on_change.call(parsed),
                        Err(_) => on_change.call(Value::String(next)),
                    }
                },
            }
        };
    }

    if field.kind == "keyValue" {
        let obj = if value.is_object() {
            value.clone()
        } else {
            Value::Object(Default::default())
        };
        return rsx! {
            KeyValueEditor {
                value: obj,
                on_change,
                expr_bus,
                active_field,
                id_prefix: Some(id.clone()),
            }
        };
    }

    if field.kind == "stringList" {
        let text = value
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        return rsx! {
            Textarea {
                id: Some(id),
                class: Some("min-h-[72px] font-mono text-xs md:text-xs".into()),
                value: text,
                placeholder: Some(
                    field
                        .placeholder
                        .clone()
                        .unwrap_or_else(|| "One per line".into()),
                ),
                spellcheck: Some(false),
                oninput: move |e: FormEvent| {
                    let list: Vec<Value> = e
                        .value()
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| Value::String(s.to_string()))
                        .collect();
                    on_change.call(Value::Array(list));
                },
            }
        };
    }

    if field.kind == "conditions" {
        return rsx! {
            ConditionBuilder {
                value: value.clone(),
                on_change,
                expr_bus,
                active_field,
                id_prefix: Some(id.clone()),
            }
        };
    }

    if field.kind == "switchRules" {
        return rsx! {
            SwitchRulesEditor {
                value: value.clone(),
                on_change,
                expr_bus,
                active_field,
                id_prefix: Some(id.clone()),
            }
        };
    }

    if field.kind == "triggerTimes" {
        return rsx! {
            TriggerTimesEditor {
                value: value.clone(),
                on_change,
                id_prefix: Some(id.clone()),
            }
        };
    }

    if field.kind == "assignments" {
        return rsx! {
            AssignmentsEditor {
                value: value.clone(),
                on_change,
                expr_bus,
                active_field,
            }
        };
    }

    if field.kind == "formFields" {
        return rsx! {
            FormFieldsEditor {
                value: value.clone(),
                on_change,
                id_prefix: Some(id.clone()),
            }
        };
    }

    if field.kind == "fixedWidthFields" {
        return rsx! {
            FixedWidthFieldsEditor {
                value: value.clone(),
                on_change,
                id_prefix: Some(id.clone()),
            }
        };
    }

    // Default / string → ExpressionField (+ optional native Browse for disk paths)
    let text = value_as_string(&value);
    if let Some(browse) = field.browse.clone() {
        let browse_title = match browse.as_str() {
            "directory" => "Browse for a folder on this computer",
            "save" => "Choose a save location on this computer",
            _ => "Browse for a file on this computer",
        };
        let browse_label = match browse.as_str() {
            "directory" => "Browse folder",
            "save" => "Browse…",
            _ => "Browse",
        };
        return rsx! {
            div { class: "flex items-end gap-2",
                div { class: "min-w-0 flex-1",
                    ExpressionField {
                        id: Some(id),
                        value: text,
                        placeholder: field.placeholder.clone(),
                        expr_bus,
                        active_field,
                        on_change: move |next: String| on_change.call(Value::String(next)),
                    }
                }
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    class: Some("mb-0.5 shrink-0 gap-1.5".into()),
                    title: Some(browse_title.into()),
                    onclick: move |_| {
                        if let Some(path) = pick_disk_path(&browse) {
                            on_change.call(Value::String(path));
                        }
                    },
                    Folder { class: Some("size-3.5".into()) }
                    "{browse_label}"
                }
            }
        };
    }
    rsx! {
        ExpressionField {
            id: Some(id),
            value: text,
            placeholder: field.placeholder.clone(),
            expr_bus,
            active_field,
            on_change: move |next: String| on_change.call(Value::String(next)),
        }
    }
}
