//! n8n Form Trigger (`On form submission`) helpers — field identity, binary keys, HTML.

use serde_json::{json, Map, Value};

/// JS `\W` → `_` (same as n8n `fieldLabel.replace(/\W/g, '_')`).
pub fn binary_property_name(field_label: &str) -> String {
    field_label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Prefer `fieldName` when set (n8n ≥ 2.4); else `fieldLabel`.
pub fn field_identifier(field: &Value) -> String {
    let name = field
        .get("fieldName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(n) = name {
        return n.to_string();
    }
    field
        .get("fieldLabel")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

pub fn form_fields_from_params(params: &Value) -> Vec<Value> {
    if let Some(arr) = params.get("formFields").and_then(|v| v.as_array()) {
        return arr.clone();
    }
    // n8n fixedCollection shape: { values: [...] }
    if let Some(arr) = params
        .get("formFields")
        .and_then(|v| v.get("values"))
        .and_then(|v| v.as_array())
    {
        return arr.clone();
    }
    Vec::new()
}

pub fn human_file_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0usize;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{size:.0} {}", UNITS[unit])
    }
}

pub fn file_extension(file_name: &str) -> String {
    std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Build one binary bag entry matching n8n NDV Binary tab metadata.
pub fn binary_file_entry(bytes: &[u8], mime_type: &str, file_name: &str) -> Value {
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
    json!({
        "data": b64,
        "mimeType": mime_type,
        "fileName": file_name,
        "fileExtension": file_extension(file_name),
        "fileSize": human_file_size(bytes.len() as u64),
    })
}

#[derive(Debug, Clone)]
pub struct UploadedFile {
    pub field_index: usize,
    pub file_name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// Assemble Form Trigger output item (json + binary) from body fields and uploads.
/// Mirrors n8n `prepareFormReturnItem` / `addFormResponseDataToReturnItem` (separate binary mode).
pub fn prepare_form_return_item(
    form_fields: &[Value],
    body: &Map<String, Value>,
    files: &[UploadedFile],
    mode: &str,
) -> Value {
    let mut json_obj = Map::new();
    let mut binary = Map::new();

    // Group uploads by field index
    let mut by_index: std::collections::HashMap<usize, Vec<&UploadedFile>> =
        std::collections::HashMap::new();
    for f in files {
        by_index.entry(f.field_index).or_default().push(f);
    }

    for (index, field) in form_fields.iter().enumerate() {
        let field_type = field
            .get("fieldType")
            .and_then(|v| v.as_str())
            .unwrap_or("text");
        let id = field_identifier(field);
        let key = format!("field-{index}");

        if field_type == "html" {
            if let Some(el) = field
                .get("elementName")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                if let Some(v) = body.get(&key) {
                    json_obj.insert(el.to_string(), v.clone());
                }
            }
            continue;
        }

        if field_type == "file" {
            let uploads = by_index.get(&index).cloned().unwrap_or_default();
            let multiple = field
                .get("multipleFiles")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if uploads.is_empty() {
                json_obj.insert(id.clone(), Value::Null);
                continue;
            }
            let meta: Vec<Value> = uploads
                .iter()
                .map(|u| {
                    json!({
                        "filename": u.file_name,
                        "mimetype": u.mime_type,
                        "size": u.bytes.len(),
                    })
                })
                .collect();
            json_obj.insert(
                id.clone(),
                if multiple {
                    Value::Array(meta)
                } else {
                    meta.into_iter().next().unwrap_or(Value::Null)
                },
            );
            let base = binary_property_name(&id);
            for (i, u) in uploads.iter().enumerate() {
                let prop = if multiple {
                    format!("{base}_{i}")
                } else {
                    base.clone()
                };
                binary.insert(
                    prop,
                    binary_file_entry(&u.bytes, &u.mime_type, &u.file_name),
                );
            }
            continue;
        }

        let mut value = body.get(&key).cloned().unwrap_or(Value::Null);
        if value.is_null() {
            json_obj.insert(id, Value::Null);
            continue;
        }
        match field_type {
            "number" => {
                if let Some(s) = value.as_str() {
                    value = s
                        .parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                        .map(Value::Number)
                        .unwrap_or(value);
                }
            }
            "text" | "email" | "password" | "textarea" => {
                if let Some(s) = value.as_str() {
                    value = Value::String(s.trim().to_string());
                }
            }
            "date" => {
                if let Some(fmt) = field
                    .get("formatDate")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Some(raw) = value.as_str() {
                        // HTML date input is yyyy-mm-dd; reformat when Format Date As is set.
                        if let Ok(d) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
                            let luxonish = fmt
                                .replace("yyyy", "%Y")
                                .replace("yy", "%y")
                                .replace("mm", "%m")
                                .replace("dd", "%d");
                            value = Value::String(d.format(&luxonish).to_string());
                        }
                    }
                }
            }
            _ => {}
        }
        json_obj.insert(id, value);
    }

    json_obj.insert(
        "submittedAt".into(),
        Value::String(chrono::Utc::now().to_rfc3339()),
    );
    json_obj.insert("formMode".into(), Value::String(mode.to_string()));

    let mut item = Map::new();
    item.insert("json".into(), Value::Object(json_obj));
    if !binary.is_empty() {
        item.insert("binary".into(), Value::Object(binary));
    }
    Value::Object(item)
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormAccessDeny {
    IpForbidden,
    BotIgnored,
    Unauthorized,
}

/// n8n `ignoreBots` — common crawler / link-preview user agents.
pub fn is_bot_user_agent(ua: Option<&str>) -> bool {
    let Some(ua) = ua.map(|s| s.to_ascii_lowercase()) else {
        return false;
    };
    const BOTS: &[&str] = &[
        "bot",
        "spider",
        "crawl",
        "slurp",
        "facebookexternalhit",
        "linkedinbot",
        "twitterbot",
        "whatsapp",
        "telegram",
        "discordbot",
        "preview",
        "embedly",
        "quora link preview",
        "outbrain",
        "vkshare",
        "w3c_validator",
        "googlebot",
        "bingbot",
        "yandex",
        "baiduspider",
        "duckduckbot",
        "semrush",
        "ahrefs",
        "petalbot",
        "bytespider",
    ];
    BOTS.iter().any(|b| ua.contains(b))
}

fn ipv4_to_u32(ip: &str) -> Option<u32> {
    let parts: Vec<_> = ip.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut n = 0u32;
    for p in parts {
        let o: u32 = p.parse().ok()?;
        if o > 255 {
            return None;
        }
        n = (n << 8) | o;
    }
    Some(n)
}

fn ip_in_cidr(ip: &str, cidr: &str) -> bool {
    let (net, prefix) = match cidr.split_once('/') {
        Some((n, p)) => (n.trim(), p.trim().parse::<u32>().unwrap_or(32)),
        None => (cidr.trim(), 32),
    };
    let Some(ip_n) = ipv4_to_u32(ip.trim()) else {
        return ip.trim() == net;
    };
    let Some(net_n) = ipv4_to_u32(net) else {
        return false;
    };
    let prefix = prefix.min(32);
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    (ip_n & mask) == (net_n & mask)
}

/// n8n `ipWhitelist` — comma-separated IPs or CIDR. Empty = allow all.
pub fn is_ip_allowed(allowlist: Option<&str>, client_ip: Option<&str>) -> bool {
    let Some(list) = allowlist.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(ip) = client_ip.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|entry| ip_in_cidr(ip, entry))
}

/// Validate HTTP Basic credentials against node parameters (`basicAuthUser` / `basicAuthPassword`
/// or nested `options`).
pub fn check_basic_auth(params: &Value, authorization_header: Option<&str>) -> bool {
    let user = params
        .get("basicAuthUser")
        .or_else(|| params.get("options").and_then(|o| o.get("basicAuthUser")))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let pass = params
        .get("basicAuthPassword")
        .or_else(|| params.get("options").and_then(|o| o.get("basicAuthPassword")))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if user.is_empty() && pass.is_empty() {
        return true;
    }
    let Some(header) = authorization_header else {
        return false;
    };
    let Some(b64) = header
        .strip_prefix("Basic ")
        .or_else(|| header.strip_prefix("basic "))
    else {
        return false;
    };
    let Ok(raw) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64.trim())
    else {
        return false;
    };
    let Ok(decoded) = String::from_utf8(raw) else {
        return false;
    };
    match decoded.split_once(':') {
        Some((u, p)) => u == user && p == pass,
        None => false,
    }
}

/// Apply n8n Form Trigger access gates (IP → bots → basic auth).
pub fn evaluate_form_access(
    params: &Value,
    client_ip: Option<&str>,
    user_agent: Option<&str>,
    authorization: Option<&str>,
) -> Result<(), FormAccessDeny> {
    let ignore_bots = params
        .get("ignoreBots")
        .or_else(|| params.get("options").and_then(|o| o.get("ignoreBots")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let allowlist = params
        .get("ipWhitelist")
        .or_else(|| params.get("options").and_then(|o| o.get("ipWhitelist")))
        .and_then(|v| v.as_str());
    if !is_ip_allowed(allowlist, client_ip) {
        return Err(FormAccessDeny::IpForbidden);
    }
    if ignore_bots && is_bot_user_agent(user_agent) {
        return Err(FormAccessDeny::BotIgnored);
    }
    let auth = params
        .get("authentication")
        .and_then(|v| v.as_str())
        .unwrap_or("none");
    if auth == "basicAuth" && !check_basic_auth(params, authorization) {
        return Err(FormAccessDeny::Unauthorized);
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct FormRenderOptions<'a> {
    pub custom_css: &'a str,
    pub append_attribution: bool,
}

impl<'a> FormRenderOptions<'a> {
    pub fn from_params(params: &'a Value) -> Self {
        let custom_css = params
            .get("customCss")
            .or_else(|| params.get("options").and_then(|o| o.get("customCss")))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let append_attribution = params
            .get("appendAttribution")
            .or_else(|| params.get("options").and_then(|o| o.get("appendAttribution")))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        Self {
            custom_css,
            append_attribution,
        }
    }
}

/// Public form page HTML (n8n Form Trigger GET).
pub fn render_form_html(
    form_title: &str,
    form_description: &str,
    form_fields: &[Value],
    button_label: &str,
    action_url: &str,
) -> String {
    render_form_html_with_options(
        form_title,
        form_description,
        form_fields,
        button_label,
        action_url,
        FormRenderOptions {
            custom_css: "",
            append_attribution: true,
        },
    )
}

pub fn render_form_html_with_options(
    form_title: &str,
    form_description: &str,
    form_fields: &[Value],
    button_label: &str,
    action_url: &str,
    options: FormRenderOptions<'_>,
) -> String {
    let mut fields_html = String::new();
    for (index, field) in form_fields.iter().enumerate() {
        let field_type = field
            .get("fieldType")
            .and_then(|v| v.as_str())
            .unwrap_or("text");
        if field_type == "hiddenField" {
            let name = field
                .get("fieldName")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let val = field
                .get("fieldValue")
                .or_else(|| field.get("defaultValue"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            fields_html.push_str(&format!(
                r#"<input type="hidden" name="field-{index}" value="{}" data-field-name="{}" />"#,
                html_escape(val),
                html_escape(name)
            ));
            continue;
        }
        if field_type == "html" {
            let html = field.get("html").and_then(|v| v.as_str()).unwrap_or("");
            fields_html.push_str(&format!(r#"<div class="form-html">{html}</div>"#));
            continue;
        }
        let label = field
            .get("fieldLabel")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let required = field
            .get("requiredField")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let req = if required { " required" } else { "" };
        let req_mark = if required {
            r#" <span class="req">*</span>"#
        } else {
            ""
        };
        let placeholder = field
            .get("placeholder")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let default = field
            .get("defaultValue")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        fields_html.push_str(&format!(
            r#"<div class="form-field"><label for="field-{index}">{}{}</label>"#,
            html_escape(label),
            req_mark
        ));

        match field_type {
            "file" => {
                let multiple = field
                    .get("multipleFiles")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let accept = field
                    .get("acceptFileTypes")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let mult = if multiple { " multiple" } else { "" };
                let acc = if accept.is_empty() {
                    String::new()
                } else {
                    format!(r#" accept="{}""#, html_escape(accept))
                };
                fields_html.push_str(&format!(
                    r#"<input id="field-{index}" name="field-{index}" type="file"{mult}{acc}{req} />"#
                ));
            }
            "textarea" => {
                fields_html.push_str(&format!(
                    r#"<textarea id="field-{index}" name="field-{index}" placeholder="{}"{req}>{}</textarea>"#,
                    html_escape(placeholder),
                    html_escape(default)
                ));
            }
            "dropdown" => {
                fields_html.push_str(&format!(
                    r#"<select id="field-{index}" name="field-{index}"{req}>"#
                ));
                if let Some(opts) = field
                    .get("fieldOptions")
                    .and_then(|v| v.get("values"))
                    .and_then(|v| v.as_array())
                    .or_else(|| field.get("fieldOptions").and_then(|v| v.as_array()))
                {
                    for o in opts {
                        let opt = o
                            .get("option")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let selected = if !default.is_empty() && default == opt {
                            " selected"
                        } else {
                            ""
                        };
                        fields_html.push_str(&format!(
                            r#"<option value="{}"{selected}>{}</option>"#,
                            html_escape(opt),
                            html_escape(opt)
                        ));
                    }
                }
                fields_html.push_str("</select>");
            }
            "checkbox" | "radio" => {
                let input_type = if field_type == "radio" {
                    "radio"
                } else {
                    "checkbox"
                };
                if let Some(opts) = field
                    .get("fieldOptions")
                    .and_then(|v| v.get("values"))
                    .and_then(|v| v.as_array())
                    .or_else(|| field.get("fieldOptions").and_then(|v| v.as_array()))
                {
                    for (oi, o) in opts.iter().enumerate() {
                        let opt = o
                            .get("option")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        fields_html.push_str(&format!(
                            r#"<label class="opt"><input type="{input_type}" name="field-{index}" value="{}"{req} /> {}</label>"#,
                            html_escape(opt),
                            html_escape(opt)
                        ));
                        let _ = oi;
                    }
                }
            }
            "date" => {
                fields_html.push_str(&format!(
                    r#"<input id="field-{index}" name="field-{index}" type="date" value="{}"{req} />"#,
                    html_escape(default)
                ));
            }
            "number" => {
                fields_html.push_str(&format!(
                    r#"<input id="field-{index}" name="field-{index}" type="number" placeholder="{}" value="{}"{req} />"#,
                    html_escape(placeholder),
                    html_escape(default)
                ));
            }
            "email" => {
                fields_html.push_str(&format!(
                    r#"<input id="field-{index}" name="field-{index}" type="email" placeholder="{}" value="{}"{req} />"#,
                    html_escape(placeholder),
                    html_escape(default)
                ));
            }
            "password" => {
                fields_html.push_str(&format!(
                    r#"<input id="field-{index}" name="field-{index}" type="password" placeholder="{}"{req} />"#,
                    html_escape(placeholder)
                ));
            }
            _ => {
                fields_html.push_str(&format!(
                    r#"<input id="field-{index}" name="field-{index}" type="text" placeholder="{}" value="{}"{req} />"#,
                    html_escape(placeholder),
                    html_escape(default)
                ));
            }
        }
        fields_html.push_str("</div>");
    }

    let attribution = if options.append_attribution {
        r#"<p class="attr">Form automated with Otto1890 Flow</p>"#
    } else {
        ""
    };
    let custom = options.custom_css;
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<title>{title}</title>
<style>
  :root {{ color-scheme: light dark; font-family: system-ui, sans-serif; }}
  body {{ margin: 0; padding: 2rem 1rem; background: #0f1115; color: #e8eaed; }}
  .wrap {{ max-width: 32rem; margin: 0 auto; }}
  h1 {{ font-size: 1.5rem; margin: 0 0 .5rem; }}
  .desc {{ color: #9aa0a6; margin-bottom: 1.5rem; }}
  .form-field {{ margin-bottom: 1rem; display: flex; flex-direction: column; gap: .35rem; }}
  label {{ font-size: .875rem; }}
  .req {{ color: #f87171; }}
  input, textarea, select, button {{ font: inherit; padding: .55rem .65rem; border-radius: .4rem; border: 1px solid #3c4043; background: #1a1d23; color: inherit; }}
  textarea {{ min-height: 5rem; }}
  button {{ background: #ff6d5a; border-color: #ff6d5a; color: #111; font-weight: 600; cursor: pointer; width: 100%; margin-top: .5rem; }}
  .opt {{ display: flex; align-items: center; gap: .4rem; font-weight: 400; }}
  .attr {{ margin-top: 1.5rem; font-size: .75rem; color: #6b7280; text-align: center; }}
  {custom}
</style>
</head>
<body>
<div class="wrap">
  <h1>{title}</h1>
  <div class="desc">{desc}</div>
  <form method="post" action="{action}" enctype="multipart/form-data">
    {fields}
    <button type="submit">{button}</button>
  </form>
  {attribution}
</div>
</body>
</html>"#,
        title = html_escape(form_title),
        desc = form_description,
        action = html_escape(action_url),
        fields = fields_html,
        button = html_escape(button_label),
        custom = custom,
        attribution = attribution,
    )
}

/// Form Ending completion screen (text / showText).
pub fn render_completion_html(title: &str, message: &str, append_attribution: bool) -> String {
    let attr = if append_attribution {
        r#"<p class="attr">Form automated with Otto1890 Flow</p>"#
    } else {
        ""
    };
    format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"/><title>{t}</title>
<style>body{{font-family:system-ui,sans-serif;padding:2rem;background:#0f1115;color:#e8eaed}}.attr{{margin-top:1.5rem;font-size:.75rem;color:#6b7280}}</style>
</head><body><h1>{t}</h1><div>{m}</div>{a}</body></html>"#,
        t = html_escape(title),
        m = message,
        a = attr,
    )
}

/// Resolve Form Trigger respond-with options (text | redirect).
pub fn trigger_respond_with(params: &Value) -> (String, String, String) {
    let opts = params.get("options").cloned().unwrap_or(json!({}));
    let respond = params
        .get("respondWith")
        .or_else(|| opts.get("respondWith"))
        .or_else(|| {
            opts.get("respondWithOptions")
                .and_then(|v| v.get("values"))
                .and_then(|v| v.get("respondWith"))
        })
        .and_then(|v| v.as_str())
        .unwrap_or("text")
        .to_string();
    let text = params
        .get("formSubmittedText")
        .or_else(|| opts.get("formSubmittedText"))
        .or_else(|| {
            opts.get("respondWithOptions")
                .and_then(|v| v.get("values"))
                .and_then(|v| v.get("formSubmittedText"))
        })
        .and_then(|v| v.as_str())
        .unwrap_or("Your response has been recorded")
        .to_string();
    let redirect = params
        .get("redirectUrl")
        .or_else(|| opts.get("redirectUrl"))
        .or_else(|| {
            opts.get("respondWithOptions")
                .and_then(|v| v.get("values"))
                .and_then(|v| v.get("redirectUrl"))
        })
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    (respond, text, redirect)
}

/// Pull binary payload for Form Ending `returnBinary`.
pub fn binary_payload_for_field(item: &Value, field_name: &str) -> Option<(Vec<u8>, String, String)> {
    let bin = item.get("binary")?;
    let names: Vec<&str> = field_name
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let entry = names
        .iter()
        .find_map(|n| bin.get(*n))
        .or_else(|| {
            bin.as_object()
                .and_then(|o| o.values().next())
        })?;
    let data = entry.get("data").and_then(|v| v.as_str())?;
    let bytes =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).ok()?;
    let mime = entry
        .get("mimeType")
        .and_then(|v| v.as_str())
        .unwrap_or("application/octet-stream")
        .to_string();
    let name = entry
        .get("fileName")
        .and_then(|v| v.as_str())
        .unwrap_or("download.bin")
        .to_string();
    Some((bytes, mime, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn binary_key_matches_n8n_media_attachments() {
        assert_eq!(binary_property_name("Media Attachments"), "Media_Attachments");
        assert_eq!(binary_property_name("Schedule?"), "Schedule_");
    }

    #[test]
    fn file_upload_emits_binary_bag_and_json_meta() {
        let fields = vec![
            json!({
                "fieldLabel": "Media Attachments",
                "fieldType": "file",
                "requiredField": true,
                "multipleFiles": false,
            }),
            json!({
                "fieldLabel": "Schedule?",
                "fieldType": "date",
                "formatDate": "dd/mm/yyyy",
                "requiredField": false,
            }),
        ];
        let mut body = Map::new();
        body.insert("field-1".into(), json!("2026-03-15"));
        let files = vec![UploadedFile {
            field_index: 0,
            file_name: "Perfume-Free-Download-PNG.png".into(),
            mime_type: "image/png".into(),
            bytes: vec![0x89, 0x50, 0x4E, 0x47],
        }];
        let item = prepare_form_return_item(&fields, &body, &files, "test");
        let json = item.get("json").unwrap();
        assert!(json.get("Media Attachments").is_some());
        assert_eq!(json.get("Schedule?").and_then(|v| v.as_str()), Some("15/03/2026"));
        let bin = item.get("binary").unwrap();
        let media = bin.get("Media_Attachments").unwrap();
        assert_eq!(
            media.get("fileName").and_then(|v| v.as_str()),
            Some("Perfume-Free-Download-PNG.png")
        );
        assert_eq!(
            media.get("fileExtension").and_then(|v| v.as_str()),
            Some("png")
        );
        assert_eq!(
            media.get("mimeType").and_then(|v| v.as_str()),
            Some("image/png")
        );
        assert!(media.get("fileSize").is_some());
        assert!(media.get("data").and_then(|v| v.as_str()).is_some());
    }

    #[test]
    fn multiple_files_suffix_binary_keys() {
        let fields = vec![json!({
            "fieldLabel": "Docs",
            "fieldType": "file",
            "multipleFiles": true,
        })];
        let files = vec![
            UploadedFile {
                field_index: 0,
                file_name: "a.txt".into(),
                mime_type: "text/plain".into(),
                bytes: b"a".to_vec(),
            },
            UploadedFile {
                field_index: 0,
                file_name: "b.txt".into(),
                mime_type: "text/plain".into(),
                bytes: b"b".to_vec(),
            },
        ];
        let item = prepare_form_return_item(&fields, &Map::new(), &files, "production");
        let bin = item.get("binary").unwrap();
        assert!(bin.get("Docs_0").is_some());
        assert!(bin.get("Docs_1").is_some());
        assert!(item["json"]["Docs"].is_array());
    }

    #[test]
    fn render_includes_file_and_date_controls() {
        let html = render_form_html(
            "On form submission",
            "desc",
            &[
                json!({"fieldLabel":"Media Attachments","fieldType":"file","requiredField":true}),
                json!({"fieldLabel":"Schedule?","fieldType":"date"}),
            ],
            "Submit",
            "/form/demo",
        );
        assert!(html.contains(r#"type="file""#));
        assert!(html.contains(r#"type="date""#));
        assert!(html.contains("Media Attachments"));
        assert!(html.contains("Schedule?"));
        assert!(html.contains("enctype=\"multipart/form-data\""));
        assert!(html.contains("Form automated with Otto1890 Flow"));
    }

    #[test]
    fn access_ip_bots_basic_auth() {
        assert!(is_ip_allowed(None, Some("1.2.3.4")));
        assert!(is_ip_allowed(Some("10.0.0.0/8"), Some("10.1.2.3")));
        assert!(!is_ip_allowed(Some("10.0.0.0/8"), Some("11.1.2.3")));
        assert!(is_bot_user_agent(Some("Mozilla/5.0 Googlebot/2.1")));
        assert!(!is_bot_user_agent(Some("Mozilla/5.0 Chrome/120")));

        let params = json!({
            "authentication":"basicAuth",
            "ignoreBots": true,
            "ipWhitelist":"127.0.0.1",
            "basicAuthUser":"u",
            "basicAuthPassword":"p",
        });
        assert_eq!(
            evaluate_form_access(&params, Some("8.8.8.8"), Some("Chrome"), None),
            Err(FormAccessDeny::IpForbidden)
        );
        assert_eq!(
            evaluate_form_access(&params, Some("127.0.0.1"), Some("Googlebot"), None),
            Err(FormAccessDeny::BotIgnored)
        );
        let cred = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            b"u:p",
        );
        assert!(evaluate_form_access(
            &params,
            Some("127.0.0.1"),
            Some("Chrome"),
            Some(&format!("Basic {cred}")),
        )
        .is_ok());
        assert_eq!(
            evaluate_form_access(&params, Some("127.0.0.1"), Some("Chrome"), None),
            Err(FormAccessDeny::Unauthorized)
        );
    }

    #[test]
    fn custom_css_and_no_attribution() {
        let html = render_form_html_with_options(
            "T",
            "D",
            &[],
            "Go",
            "/form/x",
            FormRenderOptions {
                custom_css: ".wrap{max-width:40rem}",
                append_attribution: false,
            },
        );
        assert!(html.contains(".wrap{max-width:40rem}"));
        assert!(!html.contains("Form automated with Otto1890 Flow"));
    }

    #[test]
    fn binary_payload_for_return_file() {
        let item = json!({
            "binary": {
                "Media_Attachments": {
                    "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"PNG"),
                    "mimeType": "image/png",
                    "fileName": "a.png"
                }
            }
        });
        let (bytes, mime, name) = binary_payload_for_field(&item, "Media_Attachments").unwrap();
        assert_eq!(bytes, b"PNG");
        assert_eq!(mime, "image/png");
        assert_eq!(name, "a.png");
    }
}
