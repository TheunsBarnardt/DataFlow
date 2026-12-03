//! n8n Form Trigger “Form Elements / Form Fields” editor (File, Date, …).

use dioxus::prelude::*;
use serde_json::{json, Value};

use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Input, Label, Select, SelectOption, Switch,
};

const FIELD_TYPES: &[(&str, &str)] = &[
    ("checkbox", "Checkboxes"),
    ("html", "Custom HTML"),
    ("date", "Date"),
    ("dropdown", "Dropdown"),
    ("email", "Email"),
    ("file", "File"),
    ("hiddenField", "Hidden Field"),
    ("number", "Number"),
    ("password", "Password"),
    ("radio", "Radio Buttons"),
    ("text", "Text"),
    ("textarea", "Textarea"),
];

fn normalize(value: &Value) -> Vec<Value> {
    if let Some(arr) = value.as_array() {
        return arr.clone();
    }
    if let Some(arr) = value.get("values").and_then(|v| v.as_array()) {
        return arr.clone();
    }
    Vec::new()
}

fn field_str(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn field_bool(row: &Value, key: &str, default: bool) -> bool {
    row.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

fn option_labels(row: &Value) -> String {
    let opts = row
        .get("fieldOptions")
        .and_then(|v| v.get("values"))
        .and_then(|v| v.as_array())
        .or_else(|| row.get("fieldOptions").and_then(|v| v.as_array()));
    opts.map(|arr| {
        arr.iter()
            .filter_map(|o| o.get("option").and_then(|v| v.as_str()))
            .collect::<Vec<_>>()
            .join("\n")
    })
    .unwrap_or_default()
}

fn set_options_from_lines(row: &mut Value, text: &str) {
    let values: Vec<Value> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| json!({ "option": s }))
        .collect();
    if let Some(obj) = row.as_object_mut() {
        obj.insert("fieldOptions".into(), json!({ "values": values }));
    }
}

#[component]
pub fn FormFieldsEditor(
    value: Value,
    on_change: EventHandler<Value>,
    #[props(default)] id_prefix: Option<String>,
) -> Element {
    let id_prefix = id_prefix.unwrap_or_else(|| "form-fields".into());
    let rows = normalize(&value);

    let emit = move |rows: Vec<Value>| {
        on_change.call(Value::Array(rows));
    };

    rsx! {
        div { class: "flex flex-col gap-2",
            for (i, row) in rows.iter().cloned().enumerate() {
                {
                    let field_type = field_str(&row, "fieldType");
                    let field_type = if field_type.is_empty() {
                        "text".into()
                    } else {
                        field_type
                    };
                    let label = field_str(&row, "fieldLabel");
                    let field_name = field_str(&row, "fieldName");
                    let required = field_bool(&row, "requiredField", false);
                    let multiple_files = field_bool(&row, "multipleFiles", false);
                    let accept = field_str(&row, "acceptFileTypes");
                    let format_date = field_str(&row, "formatDate");
                    let placeholder = field_str(&row, "placeholder");
                    let default_value = field_str(&row, "defaultValue");
                    let html = field_str(&row, "html");
                    let field_value = field_str(&row, "fieldValue");
                    let options_text = option_labels(&row);
                    let rows_all = rows.clone();
                    let type_for_ui = field_type.clone();

                    rsx! {
                        div {
                            key: "{id_prefix}-{i}",
                            class: "flex flex-col gap-2 rounded-md border border-border/60 bg-muted/10 p-2.5",
                            div { class: "flex items-center justify-between gap-2",
                                span { class: "text-[10px] font-semibold uppercase tracking-wide text-muted-foreground",
                                    {
                                        FIELD_TYPES
                                            .iter()
                                            .find(|(v, _)| *v == type_for_ui)
                                            .map(|(_, l)| *l)
                                            .unwrap_or("Field")
                                    }
                                }
                                Button {
                                    size: ButtonSize::Sm,
                                    variant: ButtonVariant::Ghost,
                                    class: Some("h-7 px-2 text-xs".into()),
                                    onclick: {
                                        let rows = rows_all.clone();
                                        move |_| {
                                            let next: Vec<_> = rows
                                                .iter()
                                                .enumerate()
                                                .filter(|(j, _)| *j != i)
                                                .map(|(_, r)| r.clone())
                                                .collect();
                                            emit(next);
                                        }
                                    },
                                    "Remove"
                                }
                            }

                            // Required Field (shown for most types — matches n8n screenshot)
                            if !matches!(type_for_ui.as_str(), "html" | "hiddenField") {
                                div { class: "flex items-center gap-2",
                                    Switch {
                                        checked: required,
                                        on_checked_change: {
                                            let rows_all = rows_all.clone();
                                            move |c| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("requiredField".into(), Value::Bool(c));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                    Label { class: Some("text-xs font-normal".into()), "Required Field" }
                                }
                            }

                            if type_for_ui != "html" && type_for_ui != "hiddenField" {
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "Field Label" }
                                    Input {
                                        class: Some("h-8 text-xs".into()),
                                        value: label.clone(),
                                        placeholder: Some("e.g. What is your name?".into()),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("fieldLabel".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                            }

                            div { class: "flex flex-col gap-1",
                                Label { class: Some("text-[11px] text-muted-foreground".into()), "Field Type" }
                                Select {
                                    class: Some("h-8 text-xs".into()),
                                    value: type_for_ui.clone(),
                                    onchange: {
                                        let rows_all = rows_all.clone();
                                        move |e: FormEvent| {
                                            let mut rows = rows_all.clone();
                                            if let Some(r) = rows.get_mut(i) {
                                                if let Some(obj) = r.as_object_mut() {
                                                    obj.insert("fieldType".into(), Value::String(e.value()));
                                                }
                                            }
                                            emit(rows);
                                        }
                                    },
                                    for (tv, tl) in FIELD_TYPES {
                                        SelectOption {
                                            value: (*tv).to_string(),
                                            selected: type_for_ui == *tv,
                                            "{tl}"
                                        }
                                    }
                                }
                            }

                            // Custom field name (output key)
                            if type_for_ui != "html" {
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "Field Name" }
                                    Input {
                                        class: Some("h-8 text-xs".into()),
                                        value: field_name.clone(),
                                        placeholder: Some("Optional output name".into()),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("fieldName".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                            }

                            if type_for_ui == "file" {
                                div { class: "flex items-center gap-2",
                                    Switch {
                                        checked: multiple_files,
                                        on_checked_change: {
                                            let rows_all = rows_all.clone();
                                            move |c| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("multipleFiles".into(), Value::Bool(c));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                    Label { class: Some("text-xs font-normal".into()), "Multiple Files" }
                                }
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "Accepted File Types" }
                                    Input {
                                        class: Some("h-8 text-xs".into()),
                                        value: accept.clone(),
                                        placeholder: Some("e.g. .jpg, .png".into()),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("acceptFileTypes".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                            }

                            if type_for_ui == "date" {
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "Format Date As" }
                                    Input {
                                        class: Some("h-8 text-xs".into()),
                                        value: format_date.clone(),
                                        placeholder: Some("e.g. dd/mm/yyyy".into()),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("formatDate".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                            }

                            if matches!(
                                type_for_ui.as_str(),
                                "text" | "email" | "number" | "password" | "textarea"
                            ) {
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "Placeholder" }
                                    Input {
                                        class: Some("h-8 text-xs".into()),
                                        value: placeholder.clone(),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("placeholder".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                                if type_for_ui != "password" {
                                    div { class: "flex flex-col gap-1",
                                        Label { class: Some("text-[11px] text-muted-foreground".into()), "Default Value" }
                                        Input {
                                            class: Some("h-8 text-xs".into()),
                                            value: default_value.clone(),
                                            oninput: {
                                                let rows_all = rows_all.clone();
                                                move |e: FormEvent| {
                                                    let mut rows = rows_all.clone();
                                                    if let Some(r) = rows.get_mut(i) {
                                                        if let Some(obj) = r.as_object_mut() {
                                                            obj.insert("defaultValue".into(), Value::String(e.value()));
                                                        }
                                                    }
                                                    emit(rows);
                                                }
                                            },
                                        }
                                    }
                                }
                            }

                            if matches!(type_for_ui.as_str(), "dropdown" | "checkbox" | "radio") {
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "Options (one per line)" }
                                    textarea {
                                        class: "min-h-[72px] rounded-md border border-input bg-transparent px-2 py-1.5 font-mono text-xs",
                                        value: options_text.clone(),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    set_options_from_lines(r, &e.value());
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                            }

                            if type_for_ui == "html" {
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "HTML" }
                                    textarea {
                                        class: "min-h-[88px] rounded-md border border-input bg-transparent px-2 py-1.5 font-mono text-xs",
                                        value: html.clone(),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("html".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                            }

                            if type_for_ui == "hiddenField" {
                                div { class: "flex flex-col gap-1",
                                    Label { class: Some("text-[11px] text-muted-foreground".into()), "Field Value" }
                                    Input {
                                        class: Some("h-8 text-xs".into()),
                                        value: field_value.clone(),
                                        oninput: {
                                            let rows_all = rows_all.clone();
                                            move |e: FormEvent| {
                                                let mut rows = rows_all.clone();
                                                if let Some(r) = rows.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("fieldValue".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(rows);
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Button {
                size: ButtonSize::Sm,
                variant: ButtonVariant::Outline,
                class: Some("h-8 text-xs".into()),
                onclick: {
                    let rows_all = rows.clone();
                    move |_| {
                        let mut next = rows_all.clone();
                        next.push(json!({
                            "fieldLabel": "",
                            "fieldType": "text",
                            "requiredField": false,
                            "multipleFiles": false,
                            "acceptFileTypes": "",
                            "formatDate": "",
                            "placeholder": "",
                            "defaultValue": "",
                            "fieldName": "",
                        }));
                        emit(next);
                    }
                },
                "Add Form Field"
            }
        }
    }
}
