//! Standard fixed-width (flat file) field layout.
//!
//! Classic ETL column map: name, start/length (or from/to / sequential width),
//! type, implied decimals, date format, align, pad, sign. Shared by Fixed Cut and Partition File.

use botflow_node_api::NodeError;
use chrono::NaiveDate;
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    String,
    Int,
    Number,
    Date,
    Bool,
}

impl FieldType {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("int" | "integer" | "long" | "i64") => FieldType::Int,
            Some("number" | "float" | "double" | "decimal" | "numeric") => FieldType::Number,
            Some("date" | "datetime" | "timestamp") => FieldType::Date,
            Some("bool" | "boolean") => FieldType::Bool,
            _ => FieldType::String,
        }
    }
}

/// Map a human / config date pattern to a chrono strftime pattern.
pub fn chrono_date_pattern(raw: &str) -> &str {
    match raw.trim() {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

impl Align {
    fn parse(raw: Option<&str>) -> Self {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("right" | "r") => Align::Right,
            _ => Align::Left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    None,
    Leading,
    Trailing,
}

impl Sign {
    fn parse(raw: Option<&str>) -> Self {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("leading" | "left" | "prefix") => Sign::Leading,
            Some("trailing" | "right" | "suffix") => Sign::Trailing,
            _ => Sign::None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FixedField {
    pub name: String,
    pub from: usize, // 1-based inclusive
    pub to: usize,   // 1-based inclusive
    pub field_type: FieldType,
    /// Implied fractional digits (2 → `0001010` → 10.10). 0 = none.
    pub decimals: u32,
    /// Date parse pattern (`YYYYMMDD`, `YYYY-MM-DD`, chrono `%…`, …). Empty → `YYYYMMDD`.
    pub format: String,
    pub align: Align,
    pub pad: char,
    pub sign: Sign,
    /// When false, field is filler and omitted from output objects.
    pub output: bool,
}

fn pad_char(item: &Value) -> char {
    item.get("pad")
        .and_then(|v| v.as_str())
        .and_then(|s| s.chars().next())
        .unwrap_or(' ')
}

fn decimals_of(item: &Value, index: usize) -> Result<u32, NodeError> {
    if let Some(d) = item.get("decimals").or_else(|| item.get("decimalPlaces")) {
        let n = d.as_u64().ok_or_else(|| {
            NodeError::Config(format!(
                "fields[{index}].decimals must be a non-negative integer"
            ))
        })?;
        if n > 18 {
            return Err(NodeError::Config(format!(
                "fields[{index}].decimals too large ({n})"
            )));
        }
        return Ok(n as u32);
    }
    // scale / divideBy: 100 → decimals 2
    if let Some(scale) = item
        .get("scale")
        .or_else(|| item.get("divideBy"))
        .or_else(|| item.get("divisor"))
    {
        let n = scale.as_u64().ok_or_else(|| {
            NodeError::Config(format!("fields[{index}].scale must be a positive integer"))
        })?;
        if n == 0 {
            return Err(NodeError::Config(format!(
                "fields[{index}].scale must be > 0"
            )));
        }
        let mut d = 0u32;
        let mut x = n;
        while x > 1 {
            if x % 10 != 0 {
                return Err(NodeError::Config(format!(
                    "fields[{index}].scale must be a power of 10 (got {n})"
                )));
            }
            x /= 10;
            d += 1;
            if d > 18 {
                break;
            }
        }
        return Ok(d);
    }
    Ok(0)
}

fn positions_of(item: &Value, index: usize, cursor: &mut usize) -> Result<(usize, usize), NodeError> {
    if let (Some(f), Some(t)) = (
        item.get("from").and_then(|v| v.as_u64()),
        item.get("to").and_then(|v| v.as_u64()),
    ) {
        let from = f as usize;
        let to = t as usize;
        if from == 0 || to == 0 || to < from {
            return Err(NodeError::Config(format!(
                "fields[{index}] invalid from/to ({from}-{to}); use 1-based inclusive"
            )));
        }
        *cursor = to + 1;
        return Ok((from, to));
    }

    let start = item
        .get("start")
        .or_else(|| item.get("offset"))
        .or_else(|| item.get("from"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    let length = item
        .get("length")
        .or_else(|| item.get("width"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);

    if let (Some(start), Some(len)) = (start, length) {
        if start == 0 || len == 0 {
            return Err(NodeError::Config(format!(
                "fields[{index}] start/length must be > 0"
            )));
        }
        let to = start + len - 1;
        *cursor = to + 1;
        return Ok((start, to));
    }

    if let Some(len) = length {
        if len == 0 {
            return Err(NodeError::Config(format!(
                "fields[{index}].width must be > 0"
            )));
        }
        let from = *cursor;
        let to = from + len - 1;
        *cursor = to + 1;
        return Ok((from, to));
    }

    Err(NodeError::Config(format!(
        "fields[{index}] needs from+to, start+length, or width"
    )))
}

/// Parse a fixed-width layout array (or JSON string of one).
pub fn parse_layout(raw: &Value) -> Result<Vec<FixedField>, NodeError> {
    let arr = match raw {
        Value::Array(a) => a.clone(),
        Value::String(s) => serde_json::from_str(s)
            .map_err(|e| NodeError::Config(format!("fields JSON: {e}")))?,
        other => {
            return Err(NodeError::Config(format!(
                "fields must be array or JSON string, got {other}"
            )))
        }
    };

    let mut out = Vec::with_capacity(arr.len());
    let mut cursor = 1usize;
    for (i, item) in arr.iter().enumerate() {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| NodeError::Config(format!("fields[{i}].name required")))?
            .to_string();
        let (from, to) = positions_of(item, i, &mut cursor)?;
        let field_type = FieldType::parse(item.get("type").and_then(|v| v.as_str()));
        let decimals = decimals_of(item, i)?;
        let format = item
            .get("format")
            .or_else(|| item.get("dateFormat"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let align = Align::parse(item.get("align").and_then(|v| v.as_str()));
        let pad = pad_char(item);
        let sign = Sign::parse(item.get("sign").and_then(|v| v.as_str()));
        let output = item
            .get("output")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        out.push(FixedField {
            name,
            from,
            to,
            field_type,
            decimals,
            format,
            align,
            pad,
            sign,
            output,
        });
    }
    Ok(out)
}

fn unpad(raw: &str, align: Align, pad: char) -> String {
    match align {
        Align::Left => raw.trim_end_matches(pad).to_string(),
        Align::Right => raw.trim_start_matches(pad).to_string(),
    }
}

fn take_sign(raw: &str, sign: Sign) -> (bool, String) {
    let s = raw.trim();
    match sign {
        Sign::None => {
            if let Some(body) = s.strip_suffix('-') {
                return (true, body.to_string());
            }
            if let Some(body) = s.strip_suffix('+') {
                return (false, body.to_string());
            }
            if let Some(body) = s.strip_prefix('-') {
                return (true, body.to_string());
            }
            if let Some(body) = s.strip_prefix('+') {
                return (false, body.to_string());
            }
            (false, s.to_string())
        }
        Sign::Leading => {
            if s.is_empty() {
                return (false, String::new());
            }
            let mut chars = s.chars();
            let first = chars.next().unwrap_or(' ');
            let rest: String = chars.collect();
            match first {
                '-' => (true, rest),
                '+' | ' ' => (false, rest),
                _ => (false, s.to_string()),
            }
        }
        Sign::Trailing => {
            if s.is_empty() {
                return (false, String::new());
            }
            let mut chars = s.chars();
            let last = chars.next_back().unwrap_or(' ');
            let rest: String = chars.collect();
            match last {
                '-' => (true, rest),
                '+' | ' ' => (false, rest),
                _ => (false, s.to_string()),
            }
        }
    }
}

fn scale_of(decimals: u32) -> u64 {
    10u64.pow(decimals)
}

/// Convert one extracted field value using the layout rules.
pub fn format_value(raw: &str, field: &FixedField) -> Value {
    let cleaned = unpad(raw, field.align, field.pad);
    match field.field_type {
        FieldType::String => json!(cleaned),
        FieldType::Int => {
            let (neg, body) = take_sign(&cleaned, field.sign);
            let body = body.trim();
            if body.is_empty() {
                return Value::Null;
            }
            match body.parse::<i64>() {
                Ok(mut n) => {
                    if field.decimals > 0 {
                        n /= scale_of(field.decimals) as i64;
                    }
                    if neg {
                        n = -n;
                    }
                    json!(n)
                }
                Err(_) => Value::Null,
            }
        }
        FieldType::Number => {
            let (neg, body) = take_sign(&cleaned, field.sign);
            let body = body.trim();
            if body.is_empty() {
                return Value::Null;
            }
            if field.decimals > 0 {
                match body.parse::<i64>() {
                    Ok(n) => {
                        let mut v = n as f64 / scale_of(field.decimals) as f64;
                        if neg {
                            v = -v;
                        }
                        json!(v)
                    }
                    Err(_) => Value::Null,
                }
            } else {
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
        }
        FieldType::Date => {
            let body = cleaned.trim();
            if body.is_empty() {
                return Value::Null;
            }
            let pattern = chrono_date_pattern(&field.format);
            match NaiveDate::parse_from_str(body, pattern) {
                Ok(d) => json!(d.format("%Y-%m-%d").to_string()),
                Err(_) => Value::Null,
            }
        }
        FieldType::Bool => {
            let s = cleaned.trim().to_ascii_lowercase();
            match s.as_str() {
                "" => Value::Null,
                "1" | "y" | "yes" | "true" | "t" => json!(true),
                "0" | "n" | "no" | "false" | "f" => json!(false),
                _ => Value::Null,
            }
        }
    }
}

fn slice_chars(source: &str, from: usize, to: usize) -> String {
    // Positions are 1-based inclusive over Unicode scalar values (standard for flat files).
    let start = from.saturating_sub(1);
    source
        .chars()
        .skip(start)
        .take(to.saturating_sub(start))
        .collect()
}

/// Cut all layout fields from a line. Includes non-output fields when `include_filler` is true.
pub fn cut_line(source: &str, fields: &[FixedField], include_filler: bool) -> Map<String, Value> {
    let mut map = Map::new();
    for f in fields {
        if !f.output && !include_filler {
            continue;
        }
        let raw = slice_chars(source, f.from, f.to);
        map.insert(f.name.clone(), format_value(&raw, f));
    }
    map
}

/// String key from one or more already-cut fields (partition routing).
pub fn key_from_cut(cut: &Map<String, Value>, key_fields: &[&str]) -> String {
    if key_fields.is_empty() {
        return "unknown".into();
    }
    let parts: Vec<String> = key_fields
        .iter()
        .map(|name| match cut.get(*name) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_widths() {
        let fields = parse_layout(&json!([
            { "name": "a", "width": 3, "type": "string" },
            { "name": "b", "width": 4, "type": "int" }
        ]))
        .unwrap();
        assert_eq!(fields[0].from, 1);
        assert_eq!(fields[0].to, 3);
        assert_eq!(fields[1].from, 4);
        assert_eq!(fields[1].to, 7);
        let cut = cut_line("AB00007", &fields, false);
        assert_eq!(cut.get("a"), Some(&json!("AB0")));
        assert_eq!(cut.get("b"), Some(&json!(7)));
    }

    #[test]
    fn implied_decimals() {
        let fields = parse_layout(&json!([
            { "name": "price", "start": 1, "length": 7, "type": "number", "decimals": 2, "align": "right", "pad": "0" }
        ]))
        .unwrap();
        let cut = cut_line("0001010", &fields, false);
        assert_eq!(cut.get("price"), Some(&json!(10.1)));
    }

    #[test]
    fn trailing_sign() {
        let fields = parse_layout(&json!([
            { "name": "amt", "from": 1, "to": 8, "type": "number", "decimals": 2, "sign": "trailing" }
        ]))
        .unwrap();
        let cut = cut_line("0001010-", &fields, false);
        assert_eq!(cut.get("amt"), Some(&json!(-10.1)));
    }

    #[test]
    fn filler_skipped() {
        let fields = parse_layout(&json!([
            { "name": "id", "width": 2, "type": "string" },
            { "name": "gap", "width": 1, "output": false },
            { "name": "code", "width": 2, "type": "string" }
        ]))
        .unwrap();
        let cut = cut_line("ABxYZ", &fields, false);
        assert!(cut.get("gap").is_none());
        assert_eq!(cut.get("id"), Some(&json!("AB")));
        assert_eq!(cut.get("code"), Some(&json!("YZ")));
    }

    #[test]
    fn date_yyyymmdd() {
        let fields = parse_layout(&json!([
            { "name": "runDate", "width": 8, "type": "date", "format": "YYYYMMDD" }
        ]))
        .unwrap();
        let cut = cut_line("20260315", &fields, false);
        assert_eq!(cut.get("runDate"), Some(&json!("2026-03-15")));
    }

    #[test]
    fn date_slash_format() {
        let fields = parse_layout(&json!([
            { "name": "postDate", "from": 1, "to": 10, "type": "date", "format": "MM/DD/YYYY" }
        ]))
        .unwrap();
        let cut = cut_line("10/17/2012", &fields, false);
        assert_eq!(cut.get("postDate"), Some(&json!("2012-10-17")));
    }

    #[test]
    fn key_concat() {
        let fields = parse_layout(&json!([
            { "name": "recordType", "from": 11, "to": 12 },
            { "name": "subType", "from": 14, "to": 15 }
        ]))
        .unwrap();
        // positions: 1-based — build a 15-char line
        let line = "1234567890DE1AB";
        let cut = cut_line(line, &fields, true);
        assert_eq!(key_from_cut(&cut, &["recordType", "subType"]), "DEAB");
    }
}
