//! n8n-style Trigger Times editor for the schedule node.
//! Mode drives visible fields; each item compiles to a cron expression at activate time.

use dioxus::prelude::*;
use serde_json::{json, Value};

use crate::components::ui::{Input, Select, SelectOption};

fn item_mode(item: &Value) -> String {
    item.get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("everyDay")
        .to_string()
}

fn item_num(item: &Value, key: &str, default: i64) -> i64 {
    item.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(default)
}

fn item_str(item: &Value, key: &str, default: &str) -> String {
    item.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or(default)
        .to_string()
}

fn default_item() -> Value {
    json!({
        "mode": "everyDay",
        "hour": 9,
        "minute": 0,
        "dayOfMonth": 1,
        "weekday": "1",
        "value": 15,
        "unit": "minutes",
        "cronExpression": "0 9 * * *",
    })
}

const MODES: &[(&str, &str)] = &[
    ("everyMinute", "Every Minute"),
    ("everyHour", "Every Hour"),
    ("everyDay", "Every Day"),
    ("everyWeek", "Every Week"),
    ("everyMonth", "Every Month"),
    ("everyX", "Every X"),
    ("custom", "Custom"),
];

const WEEKDAYS: &[(&str, &str)] = &[
    ("1", "Monday"),
    ("2", "Tuesday"),
    ("3", "Wednesday"),
    ("4", "Thursday"),
    ("5", "Friday"),
    ("6", "Saturday"),
    ("0", "Sunday"),
];

fn clamp_num(raw: &str, min: i64, max: i64, fallback: i64) -> i64 {
    raw.trim()
        .parse::<i64>()
        .ok()
        .map(|n| n.clamp(min, max))
        .unwrap_or(fallback)
}

#[component]
pub fn TriggerTimesEditor(
    value: Value,
    on_change: EventHandler<Value>,
    #[props(default)] id_prefix: Option<String>,
) -> Element {
    let _id_prefix = id_prefix.unwrap_or_else(|| "trigger-times".into());
    let items: Vec<Value> = match value.as_array() {
        Some(arr) if !arr.is_empty() => arr.clone(),
        _ => vec![default_item()],
    };

    let emit = move |next: Vec<Value>| {
        on_change.call(Value::Array(next));
    };

    rsx! {
        div { class: "flex flex-col gap-3",
            for (i, item) in items.iter().cloned().enumerate() {
                {
                    let mode = item_mode(&item);
                    let hour = item_num(&item, "hour", 9);
                    let minute = item_num(&item, "minute", 0);
                    let day_of_month = item_num(&item, "dayOfMonth", 1);
                    let weekday = item_str(&item, "weekday", "1");
                    let every_value = item_num(&item, "value", 15);
                    let unit = item_str(&item, "unit", "minutes");
                    let cron_expr = item_str(&item, "cronExpression", "0 9 * * *");
                    let items_all = items.clone();
                    let show_hour = !matches!(mode.as_str(), "custom" | "everyHour" | "everyMinute" | "everyX");
                    let show_minute = !matches!(mode.as_str(), "custom" | "everyMinute" | "everyX");
                    let show_weekday = mode == "everyWeek";
                    let show_dom = mode == "everyMonth";
                    let show_every_x = mode == "everyX";
                    let show_custom = mode == "custom";

                    rsx! {
                        div {
                            key: "{i}",
                            class: if i > 0 {
                                "flex flex-col gap-2 border-t border-dashed border-border pt-3"
                            } else {
                                "flex flex-col gap-2"
                            },
                            div { class: "flex items-center justify-between gap-2",
                                span { class: "text-[11px] font-medium text-muted-foreground", "Item {i + 1}" }
                                if items.len() > 1 {
                                    button {
                                        r#type: "button",
                                        class: "inline-flex h-7 items-center rounded-md px-2 text-[11px] text-muted-foreground hover:bg-muted",
                                        onclick: {
                                            let items = items_all.clone();
                                            move |_| {
                                                let next: Vec<_> = items
                                                    .iter()
                                                    .enumerate()
                                                    .filter(|(j, _)| *j != i)
                                                    .map(|(_, r)| r.clone())
                                                    .collect();
                                                emit(if next.is_empty() {
                                                    vec![default_item()]
                                                } else {
                                                    next
                                                });
                                            }
                                        },
                                        "Remove"
                                    }
                                }
                            }
                            div { class: "grid gap-1.5",
                                label { class: "text-[11px] text-muted-foreground", "Mode" }
                                Select {
                                    id: Some(format!("{_id_prefix}-{i}-mode")),
                                    key: "{_id_prefix}-{i}-mode-{mode}",
                                    class: Some("bf-select".into()),
                                    value: mode.clone(),
                                    onchange: {
                                        let mut items = items_all.clone();
                                        move |e: FormEvent| {
                                            if let Some(r) = items.get_mut(i) {
                                                if let Some(obj) = r.as_object_mut() {
                                                    obj.insert("mode".into(), Value::String(e.value()));
                                                }
                                            }
                                            emit(items.clone());
                                        }
                                    },
                                    for (val, label) in MODES {
                                        SelectOption {
                                            value: (*val).to_string(),
                                            selected: mode == *val,
                                            "{label}"
                                        }
                                    }
                                }
                            }
                            if show_weekday {
                                div { class: "grid gap-1.5",
                                    label { class: "text-[11px] text-muted-foreground", "Weekday" }
                                    Select {
                                        id: Some(format!("{_id_prefix}-{i}-weekday")),
                                        key: "{_id_prefix}-{i}-weekday-{weekday}",
                                        class: Some("bf-select".into()),
                                        value: weekday.clone(),
                                        onchange: {
                                            let mut items = items_all.clone();
                                            move |e: FormEvent| {
                                                if let Some(r) = items.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("weekday".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(items.clone());
                                            }
                                        },
                                        for (val, label) in WEEKDAYS {
                                            SelectOption {
                                                value: (*val).to_string(),
                                                selected: weekday == *val,
                                                "{label}"
                                            }
                                        }
                                    }
                                }
                            }
                            if show_dom {
                                div { class: "grid gap-1.5",
                                    label { class: "text-[11px] text-muted-foreground", "Day of Month" }
                                    Input {
                                        id: Some(format!("{_id_prefix}-{i}-dom")),
                                        r#type: Some("number".into()),
                                        value: "{day_of_month}",
                                        oninput: {
                                            let mut items = items_all.clone();
                                            move |e: FormEvent| {
                                                let n = clamp_num(&e.value(), 1, 31, 1);
                                                if let Some(r) = items.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("dayOfMonth".into(), json!(n));
                                                    }
                                                }
                                                emit(items.clone());
                                            }
                                        },
                                    }
                                }
                            }
                            if show_hour {
                                div { class: "grid gap-1.5",
                                    label { class: "text-[11px] text-muted-foreground", "Hour" }
                                    Input {
                                        id: Some(format!("{_id_prefix}-{i}-hour")),
                                        r#type: Some("number".into()),
                                        value: "{hour}",
                                        oninput: {
                                            let mut items = items_all.clone();
                                            move |e: FormEvent| {
                                                let n = clamp_num(&e.value(), 0, 23, 9);
                                                if let Some(r) = items.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("hour".into(), json!(n));
                                                    }
                                                }
                                                emit(items.clone());
                                            }
                                        },
                                    }
                                }
                            }
                            if show_minute {
                                div { class: "grid gap-1.5",
                                    label { class: "text-[11px] text-muted-foreground", "Minute" }
                                    Input {
                                        id: Some(format!("{_id_prefix}-{i}-minute")),
                                        r#type: Some("number".into()),
                                        value: "{minute}",
                                        oninput: {
                                            let mut items = items_all.clone();
                                            move |e: FormEvent| {
                                                let n = clamp_num(&e.value(), 0, 59, 0);
                                                if let Some(r) = items.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("minute".into(), json!(n));
                                                    }
                                                }
                                                emit(items.clone());
                                            }
                                        },
                                    }
                                }
                            }
                            if show_every_x {
                                div { class: "grid gap-1.5",
                                    label { class: "text-[11px] text-muted-foreground", "Value" }
                                    Input {
                                        id: Some(format!("{_id_prefix}-{i}-value")),
                                        r#type: Some("number".into()),
                                        value: "{every_value}",
                                        oninput: {
                                            let mut items = items_all.clone();
                                            move |e: FormEvent| {
                                                let n = clamp_num(&e.value(), 1, 1000, 15);
                                                if let Some(r) = items.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("value".into(), json!(n));
                                                    }
                                                }
                                                emit(items.clone());
                                            }
                                        },
                                    }
                                }
                                div { class: "grid gap-1.5",
                                    label { class: "text-[11px] text-muted-foreground", "Unit" }
                                    Select {
                                        id: Some(format!("{_id_prefix}-{i}-unit")),
                                        key: "{_id_prefix}-{i}-unit-{unit}",
                                        class: Some("bf-select".into()),
                                        value: unit.clone(),
                                        onchange: {
                                            let mut items = items_all.clone();
                                            move |e: FormEvent| {
                                                if let Some(r) = items.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert("unit".into(), Value::String(e.value()));
                                                    }
                                                }
                                                emit(items.clone());
                                            }
                                        },
                                        SelectOption {
                                            value: "minutes".to_string(),
                                            selected: unit == "minutes",
                                            "Minutes"
                                        }
                                        SelectOption {
                                            value: "hours".to_string(),
                                            selected: unit == "hours",
                                            "Hours"
                                        }
                                    }
                                }
                            }
                            if show_custom {
                                div { class: "grid gap-1.5",
                                    label { class: "text-[11px] text-muted-foreground", "Cron Expression" }
                                    Input {
                                        id: Some(format!("{_id_prefix}-{i}-cron")),
                                        value: "{cron_expr}",
                                        placeholder: Some("0 9 * * *".into()),
                                        oninput: {
                                            let mut items = items_all.clone();
                                            move |e: FormEvent| {
                                                if let Some(r) = items.get_mut(i) {
                                                    if let Some(obj) = r.as_object_mut() {
                                                        obj.insert(
                                                            "cronExpression".into(),
                                                            Value::String(e.value()),
                                                        );
                                                    }
                                                }
                                                emit(items.clone());
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }
            button {
                r#type: "button",
                class: "inline-flex h-9 w-full items-center justify-center rounded-md bg-primary px-3 text-xs font-medium text-primary-foreground hover:bg-primary/90",
                onclick: {
                    let mut items = items.clone();
                    move |_| {
                        items.push(default_item());
                        emit(items.clone());
                    }
                },
                "Add Cron Time"
            }
        }
    }
}
