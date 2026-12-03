//! Fixed-column-width designer (Excel-style): Width + Starts/Ends, type conversion, ruler preview.

use dioxus::prelude::*;
use serde_json::{json, Map, Value};

use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Checkbox, Input, Select, SelectOption, Table, TableBody,
    TableCell, TableHead, TableHeader, TableRow, TableWrapper, Textarea,
};

/// UI type values persisted on the layout (`number` kept as `double` for clarity).
const FIELD_TYPES: &[(&str, &str)] = &[
    ("string", "string"),
    ("int", "int"),
    ("double", "double"),
    ("date", "date"),
    ("bool", "bool"),
];

const DATE_FORMATS: &[(&str, &str)] = &[
    ("YYYYMMDD", "YYYYMMDD"),
    ("YYMMDD", "YYMMDD"),
    ("DDMMYYYY", "DDMMYYYY"),
    ("MMDDYYYY", "MMDDYYYY"),
    ("YYYY-MM-DD", "YYYY-MM-DD"),
    ("DD/MM/YYYY", "DD/MM/YYYY"),
    ("MM/DD/YYYY", "MM/DD/YYYY"),
    ("DD-MM-YYYY", "DD-MM-YYYY"),
    ("MM-DD-YYYY", "MM-DD-YYYY"),
];

const ALIGNS: &[(&str, &str)] = &[("left", "Left"), ("right", "Right")];
const SIGNS: &[(&str, &str)] = &[
    ("none", "None"),
    ("leading", "Leading"),
    ("trailing", "Trailing"),
];

#[derive(Clone, Debug, PartialEq)]
struct LayoutRow {
    name: String,
    width: usize,
    field_type: String,
    decimals: String,
    format: String,
    align: String,
    pad: String,
    sign: String,
    output: bool,
}

impl LayoutRow {
    fn new(name: impl Into<String>, width: usize) -> Self {
        Self {
            name: name.into(),
            width: width.max(1),
            field_type: "string".into(),
            decimals: String::new(),
            format: "YYYYMMDD".into(),
            align: "left".into(),
            pad: String::new(),
            sign: "none".into(),
            output: true,
        }
    }

    fn from_value(v: &Value, index: usize) -> Self {
        let name = v
            .get("name")
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Column {}", index + 1));

        let width = width_of(v).max(1);

        let field_type = match v
            .get("type")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("int" | "integer" | "long" | "i64") => "int".into(),
            Some("number" | "float" | "double" | "decimal" | "numeric") => "double".into(),
            Some("date" | "datetime" | "timestamp") => "date".into(),
            Some("bool" | "boolean") => "bool".into(),
            _ => "string".into(),
        };

        let decimals = v
            .get("decimals")
            .or_else(|| v.get("decimalPlaces"))
            .map(|d| match d {
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.clone(),
                _ => String::new(),
            })
            .unwrap_or_default();

        let format = v
            .get("format")
            .or_else(|| v.get("dateFormat"))
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "YYYYMMDD".into());

        let align = match v
            .get("align")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("right" | "r") => "right".into(),
            _ => "left".into(),
        };

        let pad = v
            .get("pad")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();

        let sign = match v
            .get("sign")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("leading" | "left" | "prefix") => "leading".into(),
            Some("trailing" | "right" | "suffix") => "trailing".into(),
            _ => "none".into(),
        };

        let output = v.get("output").and_then(|x| x.as_bool()).unwrap_or(true);

        Self {
            name,
            width,
            field_type,
            decimals,
            format,
            align,
            pad,
            sign,
            output,
        }
    }

    fn to_value(&self, from: usize, to: usize) -> Value {
        let mut obj = Map::new();
        let name = self.name.trim();
        obj.insert(
            "name".into(),
            Value::String(if name.is_empty() {
                format!("col{}", from)
            } else {
                name.to_string()
            }),
        );
        obj.insert("from".into(), json!(from));
        obj.insert("to".into(), json!(to));

        let ty = self.field_type.trim();
        if !ty.is_empty() && ty != "string" {
            obj.insert("type".into(), Value::String(ty.to_string()));
        }

        if ty == "double" || ty == "number" {
            if let Ok(d) = self.decimals.trim().parse::<u32>() {
                if d > 0 {
                    obj.insert("decimals".into(), json!(d));
                }
            }
        }

        if ty == "date" {
            let fmt = self.format.trim();
            if !fmt.is_empty() && fmt != "YYYYMMDD" {
                obj.insert("format".into(), Value::String(fmt.to_string()));
            } else if fmt == "YYYYMMDD" {
                // Persist explicitly so reloads keep the default visible.
                obj.insert("format".into(), Value::String("YYYYMMDD".into()));
            }
        }

        if self.align == "right" {
            obj.insert("align".into(), Value::String("right".into()));
        }

        let pad = self.pad.trim();
        if !pad.is_empty() && pad != " " {
            obj.insert("pad".into(), Value::String(pad.chars().take(1).collect()));
        }

        if self.sign == "leading" || self.sign == "trailing" {
            obj.insert("sign".into(), Value::String(self.sign.clone()));
        }

        if !self.output {
            obj.insert("output".into(), Value::Bool(false));
        }

        Value::Object(obj)
    }
}

fn width_of(v: &Value) -> usize {
    if let Some(w) = v
        .get("length")
        .or_else(|| v.get("width"))
        .and_then(|x| x.as_u64())
    {
        return w as usize;
    }
    if let (Some(f), Some(t)) = (
        v.get("from").and_then(|x| x.as_u64()),
        v.get("to").and_then(|x| x.as_u64()),
    ) {
        if t >= f && f > 0 {
            return (t - f + 1) as usize;
        }
    }
    1
}

fn ranges(rows: &[LayoutRow]) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(rows.len());
    let mut cursor = 1usize;
    for row in rows {
        let w = row.width.max(1);
        let from = cursor;
        let to = cursor + w - 1;
        out.push((from, to));
        cursor = to + 1;
    }
    out
}

fn rows_from_value(value: &Value) -> Vec<LayoutRow> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, v)| LayoutRow::from_value(v, i))
        .collect()
}

fn emit_rows(rows: &[LayoutRow], on_change: &EventHandler<Value>) {
    let spans = ranges(rows);
    let cleaned: Vec<Value> = rows
        .iter()
        .zip(spans.iter())
        .map(|(r, (from, to))| r.to_value(*from, *to))
        .collect();
    on_change.call(Value::Array(cleaned));
}

fn clamp_sel(sel: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        sel.min(len - 1)
    }
}

fn ruler_lines(width: usize) -> (String, String, String) {
    let n = width.max(1);
    let mut hundreds = String::with_capacity(n);
    let mut tens = String::with_capacity(n);
    let mut units = String::with_capacity(n);
    for i in 1..=n {
        hundreds.push(if i % 100 == 0 {
            char::from_digit(((i / 100) % 10) as u32, 10).unwrap_or(' ')
        } else {
            ' '
        });
        tens.push(if i % 10 == 0 {
            char::from_digit(((i / 10) % 10) as u32, 10).unwrap_or(' ')
        } else {
            ' '
        });
        units.push(char::from_digit((i % 10) as u32, 10).unwrap_or('0'));
    }
    (hundreds, tens, units)
}

fn pad_line(line: &str, width: usize) -> String {
    let mut chars: Vec<char> = line.chars().collect();
    if chars.len() < width {
        chars.resize(width, ' ');
    } else {
        chars.truncate(width);
    }
    chars.into_iter().collect()
}

fn slice_chars(source: &str, from: usize, to: usize) -> String {
    let start = from.saturating_sub(1);
    source
        .chars()
        .skip(start)
        .take(to.saturating_sub(start))
        .collect()
}

fn chrono_pattern(fmt: &str) -> &str {
    match fmt.trim() {
        "" | "YYYYMMDD" | "yyyymmdd" => "%Y%m%d",
        "YYMMDD" | "yymmdd" => "%y%m%d",
        "DDMMYYYY" | "ddmmyyyy" => "%d%m%Y",
        "MMDDYYYY" | "mmddyyyy" => "%m%d%Y",
        "YYYY-MM-DD" | "yyyy-mm-dd" => "%Y-%m-%d",
        "DD/MM/YYYY" | "dd/mm/yyyy" => "%d/%m/%Y",
        "MM/DD/YYYY" | "mm/dd/yyyy" => "%m/%d/%Y",
        "DD-MM-YYYY" | "dd-mm-yyyy" => "%d-%m-%Y",
        "MM-DD-YYYY" | "mm-dd-yyyy" => "%m-%d-%Y",
        other if other.contains('%') => other,
        _ => "%Y%m%d",
    }
}

fn unpad(raw: &str, align: &str, pad: char) -> String {
    match align {
        "right" => raw.trim_start_matches(pad).to_string(),
        _ => raw.trim_end_matches(pad).to_string(),
    }
}

fn take_sign(raw: &str, sign: &str) -> (bool, String) {
    let s = raw.trim();
    match sign {
        "leading" => {
            let mut chars = s.chars();
            match chars.next() {
                Some('-') => (true, chars.collect()),
                Some('+' | ' ') => (false, chars.collect()),
                _ => (false, s.to_string()),
            }
        }
        "trailing" => {
            let mut chars = s.chars();
            match chars.next_back() {
                Some('-') => (true, chars.collect()),
                Some('+' | ' ') => (false, chars.collect()),
                _ => (false, s.to_string()),
            }
        }
        _ => {
            if let Some(body) = s.strip_prefix('-').or_else(|| s.strip_suffix('-')) {
                (true, body.to_string())
            } else if let Some(body) = s.strip_prefix('+').or_else(|| s.strip_suffix('+')) {
                (false, body.to_string())
            } else {
                (false, s.to_string())
            }
        }
    }
}

/// Lightweight typed preview (mirrors nodes-core fixed_width::format_value).
fn preview_convert(raw: &str, row: &LayoutRow) -> Value {
    let pad = row.pad.chars().next().unwrap_or(' ');
    let cleaned = unpad(raw, &row.align, pad);
    match row.field_type.as_str() {
        "int" => {
            let (neg, body) = take_sign(&cleaned, &row.sign);
            let body = body.trim();
            if body.is_empty() {
                return Value::Null;
            }
            match body.parse::<i64>() {
                Ok(mut n) => {
                    if let Ok(d) = row.decimals.trim().parse::<u32>() {
                        if d > 0 {
                            n /= 10i64.pow(d);
                        }
                    }
                    if neg {
                        n = -n;
                    }
                    json!(n)
                }
                Err(_) => Value::Null,
            }
        }
        "double" | "number" => {
            let (neg, body) = take_sign(&cleaned, &row.sign);
            let body = body.trim();
            if body.is_empty() {
                return Value::Null;
            }
            if let Ok(d) = row.decimals.trim().parse::<u32>() {
                if d > 0 {
                    return match body.parse::<i64>() {
                        Ok(n) => {
                            let mut v = n as f64 / 10f64.powi(d as i32);
                            if neg {
                                v = -v;
                            }
                            json!(v)
                        }
                        Err(_) => Value::Null,
                    };
                }
            }
            match body.parse::<f64>() {
                Ok(mut v) => {
                    if neg {
                        v = -v;
                    }
                    json!(v)
                }
                Err(_) => Value::Null,
            }
        }
        "date" => {
            let body = cleaned.trim();
            if body.is_empty() {
                return Value::Null;
            }
            let pattern = chrono_pattern(&row.format);
            match chrono::NaiveDate::parse_from_str(body, pattern) {
                Ok(d) => json!(d.format("%Y-%m-%d").to_string()),
                Err(_) => Value::Null,
            }
        }
        "bool" => {
            let s = cleaned.trim().to_ascii_lowercase();
            match s.as_str() {
                "" => Value::Null,
                "1" | "y" | "yes" | "true" | "t" => json!(true),
                "0" | "n" | "no" | "false" | "f" => json!(false),
                _ => Value::Null,
            }
        }
        _ => json!(cleaned),
    }
}

fn typed_preview_json(line: &str, rows: &[LayoutRow], spans: &[(usize, usize)]) -> String {
    let mut map = Map::new();
    for (row, (from, to)) in rows.iter().zip(spans.iter()) {
        if !row.output {
            continue;
        }
        let raw = slice_chars(line, *from, *to);
        map.insert(row.name.clone(), preview_convert(&raw, row));
    }
    serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_else(|_| "{}".into())
}

#[component]
fn PreviewLine(
    line: String,
    spans: Vec<(usize, usize)>,
    selected: Option<usize>,
) -> Element {
    let chars: Vec<char> = line.chars().collect();
    rsx! {
        div { class: "flex whitespace-pre font-mono text-[11px] leading-[1.15]",
            for (i, (from, to)) in spans.iter().copied().enumerate() {
                {
                    let a = from.saturating_sub(1).min(chars.len());
                    let b = to.min(chars.len());
                    let chunk: String = chars.get(a..b).unwrap_or(&[]).iter().collect();
                    let is_sel = Some(i) == selected;
                    let border = if i + 1 < spans.len() {
                        "border-r border-sky-500/70"
                    } else {
                        ""
                    };
                    let bg = if is_sel { "bg-sky-500/25" } else { "" };
                    rsx! {
                        span {
                            key: "{i}",
                            class: "box-border {border} {bg}",
                            "{chunk}"
                        }
                    }
                }
            }
            if spans.is_empty() {
                span { "{line}" }
            }
        }
    }
}

#[component]
pub fn FixedWidthFieldsEditor(
    value: Value,
    on_change: EventHandler<Value>,
    #[props(default)] id_prefix: Option<String>,
) -> Element {
    let id_prefix = id_prefix.unwrap_or_else(|| "fixed-width-fields".into());
    let rows = rows_from_value(&value);
    let spans = ranges(&rows);
    let mut selected = use_signal(|| 0usize);
    let mut sample = use_signal(String::new);

    let sel = clamp_sel(selected(), rows.len());
    if !rows.is_empty() && selected() != sel {
        selected.set(sel);
    }

    let total_width = spans.last().map(|(_, to)| *to).unwrap_or(80).max(40);
    let (hundreds, tens, units) = ruler_lines(total_width);

    let sample_raw = sample();
    let sample_lines: Vec<String> = if sample_raw.trim().is_empty() {
        Vec::new()
    } else {
        sample_raw
            .lines()
            .take(8)
            .map(|l| pad_line(l, total_width))
            .collect()
    };

    let typed_json = sample_lines
        .first()
        .map(|line| typed_preview_json(line, &rows, &spans));

    let can_merge = rows.len() >= 2 && sel + 1 < rows.len();
    let can_split = rows.get(sel).map(|r| r.width >= 2).unwrap_or(false);
    let can_edit = !rows.is_empty();
    let selected_row = rows.get(sel).cloned();
    let selected_opt = if rows.is_empty() { None } else { Some(sel) };
    let show_decimals = selected_row
        .as_ref()
        .map(|r| r.field_type == "double" || r.field_type == "number" || r.field_type == "int")
        .unwrap_or(false);
    let show_format = selected_row
        .as_ref()
        .map(|r| r.field_type == "date")
        .unwrap_or(false);

    rsx! {
        div { class: "flex flex-col gap-2",
            TableWrapper { class: Some("overflow-auto max-h-52 border-border".into()),
                Table { class: Some("text-xs max-w-none".into()),
                    TableHeader { class: Some("bg-muted/40 text-[10px] sticky top-0".into()),
                        TableRow {
                            TableHead { class: Some("h-8 w-[28%] px-2 py-1.5".into()), "Column" }
                            TableHead { class: Some("h-8 w-[14%] px-2 py-1.5".into()), "Width" }
                            TableHead { class: Some("h-8 w-[18%] px-2 py-1.5".into()), "Type" }
                            TableHead { class: Some("h-8 w-[14%] px-2 py-1.5".into()), "Starts at" }
                            TableHead { class: Some("h-8 w-[14%] px-2 py-1.5".into()), "Ends at" }
                        }
                    }
                    TableBody {
                        if rows.is_empty() {
                            TableRow {
                                TableCell { class: Some("px-2 py-3 text-muted-foreground".into()),
                                    "No columns yet — Insert Right to add one."
                                }
                                TableCell { class: Some("p-0".into()), "" }
                                TableCell { class: Some("p-0".into()), "" }
                                TableCell { class: Some("p-0".into()), "" }
                                TableCell { class: Some("p-0".into()), "" }
                            }
                        }
                        for (i, row) in rows.iter().cloned().enumerate() {
                            {
                                let (from, to) = spans.get(i).copied().unwrap_or((1, 1));
                                let is_sel = i == sel;
                                let row_bg = if is_sel {
                                    "bg-primary/10"
                                } else {
                                    "hover:bg-muted/40"
                                };
                                let rows_all = rows.clone();
                                rsx! {
                                    TableRow {
                                        key: "{i}",
                                        class: Some(format!("cursor-pointer {row_bg}")),
                                        onclick: move |_| selected.set(i),
                                        TableCell { class: Some("p-0 px-1 py-0.5".into()),
                                            Input {
                                                class: Some("h-8 border-0 bg-transparent px-1.5 shadow-none focus-visible:ring-0".into()),
                                                value: row.name.clone(),
                                                placeholder: Some(format!("Column {}", i + 1)),
                                                oninput: {
                                                    let mut next = rows_all.clone();
                                                    move |e: FormEvent| {
                                                        if let Some(r) = next.get_mut(i) {
                                                            r.name = e.value();
                                                        }
                                                        selected.set(i);
                                                        emit_rows(&next, &on_change);
                                                    }
                                                },
                                            }
                                        }
                                        TableCell { class: Some("p-0 px-1 py-0.5".into()),
                                            Input {
                                                r#type: Some("number".into()),
                                                class: Some("h-8 border-0 bg-transparent px-1.5 shadow-none focus-visible:ring-0".into()),
                                                value: row.width.to_string(),
                                                oninput: {
                                                    let mut next = rows_all.clone();
                                                    move |e: FormEvent| {
                                                        let w = e
                                                            .value()
                                                            .trim()
                                                            .parse::<usize>()
                                                            .unwrap_or(1)
                                                            .max(1);
                                                        if let Some(r) = next.get_mut(i) {
                                                            r.width = w;
                                                        }
                                                        selected.set(i);
                                                        emit_rows(&next, &on_change);
                                                    }
                                                },
                                            }
                                        }
                                        TableCell { class: Some("p-0 px-1 py-0.5".into()),
                                            Select {
                                                key: "row-type-{i}-{row.field_type}",
                                                class: Some("bf-select h-8 border-0 bg-transparent px-1 text-[11px] shadow-none".into()),
                                                value: row.field_type.clone(),
                                                onchange: {
                                                    let mut next = rows_all.clone();
                                                    move |e: FormEvent| {
                                                        if let Some(r) = next.get_mut(i) {
                                                            r.field_type = e.value();
                                                        }
                                                        selected.set(i);
                                                        emit_rows(&next, &on_change);
                                                    }
                                                },
                                                for (val, label) in FIELD_TYPES {
                                                    SelectOption {
                                                        value: (*val).to_string(),
                                                        selected: row.field_type == *val,
                                                        "{label}"
                                                    }
                                                }
                                            }
                                        }
                                        TableCell { class: Some("px-2 py-1.5 tabular-nums text-muted-foreground".into()),
                                            "{from}"
                                        }
                                        TableCell { class: Some("px-2 py-1.5 tabular-nums text-muted-foreground".into()),
                                            "{to}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "flex flex-wrap items-center gap-1.5",
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Outline,
                    class: Some("h-7 px-2 text-[11px]".into()),
                    disabled: !can_merge,
                    title: Some("Merge selected column with the next".into()),
                    onclick: {
                        let rows = rows.clone();
                        move |_| {
                            if sel + 1 >= rows.len() {
                                return;
                            }
                            let mut next = rows.clone();
                            let right_w = next[sel + 1].width;
                            next[sel].width = next[sel].width.saturating_add(right_w);
                            next.remove(sel + 1);
                            selected.set(clamp_sel(sel, next.len()));
                            emit_rows(&next, &on_change);
                        }
                    },
                    "Merge"
                }
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Outline,
                    class: Some("h-7 px-2 text-[11px]".into()),
                    disabled: !can_split,
                    title: Some("Split selected column in half".into()),
                    onclick: {
                        let rows = rows.clone();
                        move |_| {
                            let Some(cur) = rows.get(sel).cloned() else {
                                return;
                            };
                            if cur.width < 2 {
                                return;
                            }
                            let left = (cur.width / 2).max(1);
                            let right = (cur.width - left).max(1);
                            let mut next = rows.clone();
                            next[sel].width = left;
                            let mut inserted = cur;
                            inserted.name = format!("{}b", next[sel].name);
                            inserted.width = right;
                            next.insert(sel + 1, inserted);
                            emit_rows(&next, &on_change);
                        }
                    },
                    "Split"
                }
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Outline,
                    class: Some("h-7 px-2 text-[11px]".into()),
                    title: Some("Insert column to the left".into()),
                    onclick: {
                        let rows = rows.clone();
                        move |_| {
                            let mut next = rows.clone();
                            let name = format!("Column {}", next.len() + 1);
                            if next.is_empty() {
                                next.push(LayoutRow::new(name, 8));
                                selected.set(0);
                            } else {
                                next.insert(sel, LayoutRow::new(name, 1));
                                selected.set(sel);
                            }
                            emit_rows(&next, &on_change);
                        }
                    },
                    "Insert Left"
                }
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Outline,
                    class: Some("h-7 px-2 text-[11px]".into()),
                    title: Some("Insert column to the right".into()),
                    onclick: {
                        let rows = rows.clone();
                        move |_| {
                            let mut next = rows.clone();
                            let name = format!("Column {}", next.len() + 1);
                            if next.is_empty() {
                                next.push(LayoutRow::new(name, 8));
                                selected.set(0);
                            } else {
                                let idx = sel + 1;
                                next.insert(idx, LayoutRow::new(name, 1));
                                selected.set(idx);
                            }
                            emit_rows(&next, &on_change);
                        }
                    },
                    "Insert Right"
                }
                Button {
                    size: ButtonSize::Sm,
                    variant: ButtonVariant::Outline,
                    class: Some("h-7 px-2 text-[11px]".into()),
                    disabled: !can_edit,
                    title: Some("Delete selected column".into()),
                    onclick: {
                        let rows = rows.clone();
                        move |_| {
                            if rows.is_empty() {
                                return;
                            }
                            let mut next = rows.clone();
                            next.remove(sel);
                            selected.set(clamp_sel(sel, next.len()));
                            emit_rows(&next, &on_change);
                        }
                    },
                    "Delete"
                }
                span { class: "ml-auto text-[11px] text-muted-foreground tabular-nums",
                    "Columns: {rows.len()}"
                }
            }

            if let Some(row) = selected_row {
                {
                    let rows_all = rows.clone();
                    rsx! {
                        div { class: "flex flex-wrap items-end gap-2 rounded-md border border-border bg-muted/20 p-2",
                            if show_decimals {
                                div { class: "flex w-14 flex-col gap-0.5",
                                    span { class: "text-[10px] text-muted-foreground", "Dec" }
                                    Input {
                                        class: Some("h-8 px-1.5 text-center text-[11px]".into()),
                                        value: row.decimals.clone(),
                                        placeholder: Some("0".into()),
                                        oninput: {
                                            let mut next = rows_all.clone();
                                            move |e: FormEvent| {
                                                if let Some(r) = next.get_mut(sel) {
                                                    r.decimals = e.value();
                                                }
                                                emit_rows(&next, &on_change);
                                            }
                                        },
                                    }
                                }
                            }
                            if show_format {
                                div { class: "flex min-w-[120px] flex-col gap-0.5",
                                    span { class: "text-[10px] text-muted-foreground", "Date format" }
                                    Select {
                                        key: "fmt-{sel}-{row.format}",
                                        class: Some("bf-select h-8 text-[11px]".into()),
                                        value: row.format.clone(),
                                        onchange: {
                                            let mut next = rows_all.clone();
                                            move |e: FormEvent| {
                                                if let Some(r) = next.get_mut(sel) {
                                                    r.format = e.value();
                                                }
                                                emit_rows(&next, &on_change);
                                            }
                                        },
                                        for (val, label) in DATE_FORMATS {
                                            SelectOption {
                                                value: (*val).to_string(),
                                                selected: row.format == *val,
                                                "{label}"
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "flex min-w-[88px] flex-col gap-0.5",
                                span { class: "text-[10px] text-muted-foreground", "Align" }
                                Select {
                                    key: "align-{sel}-{row.align}",
                                    class: Some("bf-select h-8 text-[11px]".into()),
                                    value: row.align.clone(),
                                    onchange: {
                                        let mut next = rows_all.clone();
                                        move |e: FormEvent| {
                                            if let Some(r) = next.get_mut(sel) {
                                                r.align = e.value();
                                            }
                                            emit_rows(&next, &on_change);
                                        }
                                    },
                                    for (val, label) in ALIGNS {
                                        SelectOption {
                                            value: (*val).to_string(),
                                            selected: row.align == *val,
                                            "{label}"
                                        }
                                    }
                                }
                            }
                            div { class: "flex w-12 flex-col gap-0.5",
                                span { class: "text-[10px] text-muted-foreground", "Pad" }
                                Input {
                                    class: Some("h-8 px-1.5 text-center text-[11px]".into()),
                                    value: row.pad.clone(),
                                    placeholder: Some(" ".into()),
                                    oninput: {
                                        let mut next = rows_all.clone();
                                        move |e: FormEvent| {
                                            if let Some(r) = next.get_mut(sel) {
                                                r.pad = e.value();
                                            }
                                            emit_rows(&next, &on_change);
                                        }
                                    },
                                }
                            }
                            div { class: "flex min-w-[100px] flex-col gap-0.5",
                                span { class: "text-[10px] text-muted-foreground", "Sign" }
                                Select {
                                    key: "sign-{sel}-{row.sign}",
                                    class: Some("bf-select h-8 text-[11px]".into()),
                                    value: row.sign.clone(),
                                    onchange: {
                                        let mut next = rows_all.clone();
                                        move |e: FormEvent| {
                                            if let Some(r) = next.get_mut(sel) {
                                                r.sign = e.value();
                                            }
                                            emit_rows(&next, &on_change);
                                        }
                                    },
                                    for (val, label) in SIGNS {
                                        SelectOption {
                                            value: (*val).to_string(),
                                            selected: row.sign == *val,
                                            "{label}"
                                        }
                                    }
                                }
                            }
                            div { class: "flex items-center gap-1.5 pb-1",
                                Checkbox {
                                    checked: row.output,
                                    title: Some("Include in output".into()),
                                    aria_label: "Include in output".to_string(),
                                    on_checked_change: {
                                        let mut next = rows_all.clone();
                                        move |checked: bool| {
                                            if let Some(r) = next.get_mut(sel) {
                                                r.output = checked;
                                            }
                                            emit_rows(&next, &on_change);
                                        }
                                    },
                                }
                                span { class: "text-[11px] text-muted-foreground", "Out" }
                            }
                        }
                    }
                }
            }

            div { class: "flex flex-col gap-1",
                span { class: "text-[11px] font-medium", "Preview" }
                Textarea {
                    id: Some(format!("{id_prefix}-sample")),
                    class: Some("min-h-[56px] font-mono text-[11px] md:text-[11px]".into()),
                    value: sample(),
                    placeholder: Some("Paste sample fixed-width line(s)…".into()),
                    spellcheck: Some(false),
                    oninput: move |e: FormEvent| sample.set(e.value()),
                }
                if !sample_lines.is_empty() {
                    div { class: "overflow-x-auto rounded-md border border-border bg-background",
                        div { class: "min-w-max p-2",
                            pre { class: "m-0 whitespace-pre font-mono text-[11px] leading-[1.15] text-muted-foreground/80", "{hundreds}" }
                            pre { class: "m-0 whitespace-pre font-mono text-[11px] leading-[1.15] text-muted-foreground/80", "{tens}" }
                            pre { class: "m-0 whitespace-pre font-mono text-[11px] leading-[1.15] text-muted-foreground", "{units}" }
                            div { class: "mt-1 flex flex-col gap-0",
                                for (li, line) in sample_lines.into_iter().enumerate() {
                                    PreviewLine {
                                        key: "{li}",
                                        line,
                                        spans: spans.clone(),
                                        selected: selected_opt,
                                    }
                                }
                            }
                        }
                    }
                    if let Some(json) = typed_json {
                        div { class: "rounded-md border border-border bg-muted/20 p-2",
                            span { class: "text-[10px] font-medium text-muted-foreground", "Typed output (first line)" }
                            pre { class: "m-0 mt-1 max-h-36 overflow-auto whitespace-pre-wrap font-mono text-[11px] leading-snug",
                                "{json}"
                            }
                        }
                    }
                } else {
                    p { class: "text-[10px] text-muted-foreground",
                        "Paste a sample line to see cuts and typed conversions (int / double / date / bool)."
                    }
                }
            }
        }
    }
}
