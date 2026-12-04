use dioxus::prelude::*;

use crate::components::icons::{ChevronDown, ChevronRight, Download, RefreshCw, ScrollText};
use crate::components::panels::{json_id, json_string};
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant,
    Card, CardSize, Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
    PageLoader,
};

fn action_variant(action: &str) -> BadgeVariant {
    if action.ends_with(".delete") || action.ends_with(".deleted") || action == "run.failed" {
        BadgeVariant::Destructive
    } else if action == "run.completed" {
        BadgeVariant::Success
    } else if action.starts_with("run.") {
        BadgeVariant::Outline
    } else {
        BadgeVariant::Default
    }
}

fn format_event_time(at: &str) -> String {
    crate::components::panels::format_local_datetime_short(at)
}

fn pretty_json(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

fn value_preview(v: Option<&serde_json::Value>) -> String {
    match v {
        None => "—".into(),
        Some(serde_json::Value::Null) => "null".into(),
        Some(serde_json::Value::String(s)) => {
            if s.len() > 160 {
                format!("{}…", &s[..157])
            } else {
                s.clone()
            }
        }
        Some(serde_json::Value::Bool(b)) => b.to_string(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(obj) if obj.get("added").is_some() || obj.get("updated").is_some() => {
            // Workflow nodes summary from storage::summarize_workflow_nodes
            let added = obj
                .get("added")
                .and_then(|a| a.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let removed = obj
                .get("removed")
                .and_then(|a| a.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let updated = obj
                .get("updated")
                .and_then(|a| a.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let count = obj.get("count").and_then(|c| c.as_u64());
            match count {
                Some(c) => format!("count={c}; +{added} ~{updated} -{removed}"),
                None => format!("+{added} ~{updated} -{removed}"),
            }
        }
        Some(other) => {
            let s = serde_json::to_string(other).unwrap_or_default();
            if s.len() > 160 {
                format!("{}…", &s[..157])
            } else {
                s
            }
        }
    }
}

fn event_changes(e: &serde_json::Value) -> Vec<serde_json::Value> {
    e.get("changes")
        .or_else(|| e.pointer("/details/changes"))
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default()
}

fn event_detail_note(e: &serde_json::Value) -> String {
    e.get("detail")
        .or_else(|| e.pointer("/details/detail"))
        .map(json_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn snapshot_present(v: Option<&serde_json::Value>) -> bool {
    match v {
        None | Some(serde_json::Value::Null) => false,
        Some(_) => true,
    }
}

fn change_summary_line(changes: &[serde_json::Value], max_fields: usize) -> String {
    if changes.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    for ch in changes.iter().take(max_fields) {
        let path = ch.get("path").map(json_string).unwrap_or_default();
        let path = if path.is_empty() {
            "(root)".to_string()
        } else {
            path
        };
        let from = value_preview(ch.get("from"));
        let to = value_preview(ch.get("to"));
        if from == "—" && to != "—" {
            parts.push(format!("{path} → {to}"));
        } else if to == "—" && from != "—" {
            parts.push(format!("{path} removed ({from})"));
        } else {
            parts.push(format!("{path}: {from} → {to}"));
        }
    }
    let remaining = changes.len().saturating_sub(parts.len());
    if remaining > 0 {
        parts.push(format!("+{remaining} more"));
    }
    parts.join(" · ")
}

fn resource_label(event: &serde_json::Value) -> (String, String) {
    let name = event
        .get("resourceName")
        .or_else(|| event.get("resource"))
        .map(json_string)
        .unwrap_or_default();
    let id = event.get("resourceId").map(json_string).unwrap_or_default();
    if !name.is_empty() && name != id {
        (name, id)
    } else if !name.is_empty() {
        (name, String::new())
    } else {
        (id, String::new())
    }
}

fn build_audit_query(limit: u32, resource_type: &str, resource_id: &str, actor: &str) -> String {
    let mut q = format!("/api/audit?limit={limit}");
    let rt = resource_type.trim();
    if !rt.is_empty() && rt != "all" {
        q.push_str(&format!("&resourceType={}", urlencoding_quote(rt)));
    }
    let rid = resource_id.trim();
    if !rid.is_empty() {
        q.push_str(&format!("&resourceId={}", urlencoding_quote(rid)));
    }
    let a = actor.trim();
    if !a.is_empty() {
        q.push_str(&format!("&actorId={}", urlencoding_quote(a)));
    }
    q
}

fn urlencoding_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[component]
pub fn AuditEventCard(event: serde_json::Value) -> Element {
    let mut expanded = use_signal(|| false);
    let id = json_id(&event);
    let action = event.get("action").map(json_string).unwrap_or_default();
    let (resource, resource_id) = resource_label(&event);
    let resource_type = event.get("resourceType").map(json_string).unwrap_or_default();
    let actor = event.get("actor").map(json_string).unwrap_or_default();
    let at_raw = event.get("at").map(json_string).unwrap_or_default();
    let at = format_event_time(&at_raw);
    let action_v = action_variant(&action);
    let changes = event_changes(&event);
    let change_count = changes.len();
    let summary = change_summary_line(&changes, 3);
    let note = event_detail_note(&event);
    let before = event.get("before").cloned();
    let after = event.get("after").cloned();
    let has_snapshots = snapshot_present(before.as_ref()) || snapshot_present(after.as_ref());
    let has_field_diff = change_count > 0;
    let has_note = !note.is_empty();
    // Always allow expand so legacy thin events can explain why no diff exists.
    let can_expand = true;

    rsx! {
        Card {
            key: "{id}",
            size: CardSize::Sm,
            class: Some("gap-0 p-2 text-sm shadow-none".into()),
            button {
                r#type: "button",
                class: "flex w-full flex-col gap-1 text-left",
                disabled: !can_expand,
                onclick: move |_| {
                    expanded.set(!expanded());
                },
                div { class: "flex flex-wrap items-center gap-2",
                    if expanded() {
                        ChevronDown { class: Some("h-3.5 w-3.5 shrink-0 text-muted-foreground".into()) }
                    } else {
                        ChevronRight { class: Some("h-3.5 w-3.5 shrink-0 text-muted-foreground".into()) }
                    }
                    Badge { variant: action_v, "{action}" }
                    span { class: "min-w-0 font-medium break-all", "{resource}" }
                    if !resource_type.is_empty() {
                        Badge { variant: BadgeVariant::Outline, "{resource_type}" }
                    }
                    if has_field_diff {
                        span { class: "rounded bg-emerald-500/15 px-1.5 py-0.5 text-[10px] font-medium text-emerald-700 dark:text-emerald-300",
                            if change_count == 1 {
                                "1 field changed"
                            } else {
                                "{change_count} fields changed"
                            }
                        }
                    } else if !has_snapshots && !has_note {
                        span { class: "rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground",
                            "no diff recorded"
                        }
                    }
                }
                div { class: "text-xs text-muted-foreground",
                    span { class: "font-medium text-foreground", "{actor}" }
                    " · {at}"
                    if !resource_id.is_empty() {
                        " · "
                        span { class: "font-mono text-[10px]", "{resource_id}" }
                    }
                }
                if !summary.is_empty() {
                    div { class: "text-[11px] leading-snug text-foreground/80 break-all",
                        "{summary}"
                    }
                }
            }
            if expanded() {
                div { class: "mt-2 space-y-2 border-t border-border/60 pt-2",
                    if has_field_diff {
                        div { class: "overflow-x-auto rounded-md border border-border/60",
                            table { class: "w-full text-left text-[11px]",
                                thead {
                                    tr { class: "bg-muted/40 text-muted-foreground",
                                        th { class: "px-2 py-1.5 font-medium", "Field" }
                                        th { class: "px-2 py-1.5 font-medium", "From" }
                                        th { class: "px-2 py-1.5 font-medium", "To" }
                                    }
                                }
                                tbody {
                                    for (i, ch) in changes.iter().enumerate() {
                                        {
                                            let path = ch.get("path").map(json_string).unwrap_or_else(|| "(root)".into());
                                            let path = if path.is_empty() { "(root)".into() } else { path };
                                            let from = value_preview(ch.get("from"));
                                            let to = value_preview(ch.get("to"));
                                            rsx! {
                                                tr {
                                                    key: "{i}",
                                                    class: "align-top border-t border-border/40",
                                                    td { class: "px-2 py-1.5 font-mono text-[10px] whitespace-nowrap", "{path}" }
                                                    td { class: "px-2 py-1.5 font-mono text-[10px] text-muted-foreground break-all", "{from}" }
                                                    td { class: "px-2 py-1.5 font-mono text-[10px] break-all text-foreground", "{to}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else if has_note {
                        p { class: "text-xs text-muted-foreground", "{note}" }
                    } else if !has_snapshots {
                        p { class: "text-xs text-muted-foreground",
                            "This event was stored without a before/after snapshot, so field-level changes are unavailable. New edits record diffs automatically — expand those rows to inspect From → To."
                        }
                    }

                    if snapshot_present(before.as_ref()) {
                        if let Some(b) = before.as_ref() {
                            details { class: "rounded-md border border-border/60 bg-muted/20 p-2",
                                summary { class: "cursor-pointer text-xs font-medium", "Before snapshot" }
                                pre { class: "mt-1 max-h-48 overflow-auto whitespace-pre-wrap break-all font-mono text-[10px] text-muted-foreground",
                                    "{pretty_json(b)}"
                                }
                            }
                        }
                    }
                    if snapshot_present(after.as_ref()) {
                        if let Some(a) = after.as_ref() {
                            details { class: "rounded-md border border-border/60 bg-muted/20 p-2",
                                summary { class: "cursor-pointer text-xs font-medium", "After snapshot" }
                                pre { class: "mt-1 max-h-48 overflow-auto whitespace-pre-wrap break-all font-mono text-[10px] text-muted-foreground",
                                    "{pretty_json(a)}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn AuditPanel(
    #[props(default)] refresh_key: u32,
    #[props(default = "admin".to_string())] actor_name: String,
) -> Element {
    let mut events = use_signal(Vec::<serde_json::Value>::new);
    let mut scope = use_signal(|| "own".to_string());
    let mut err = use_signal(|| None::<String>);
    let mut loading = use_signal(|| true);
    let mut exporting = use_signal(|| false);
    let mut fetch_epoch = use_signal(|| 0_u32);

    let mut filter_type = use_signal(|| "all".to_string());
    let mut filter_resource = use_signal(String::new);
    let mut filter_actor = use_signal(String::new);
    let mut applied_type = use_signal(|| "all".to_string());
    let mut applied_resource = use_signal(String::new);
    let mut applied_actor = use_signal(String::new);

    let mut refresh_sig = use_signal(|| refresh_key);
    if *refresh_sig.peek() != refresh_key {
        refresh_sig.set(refresh_key);
    }

    use_effect(move || {
        let _ = refresh_sig();
        let _ = fetch_epoch();
        let _ = applied_type();
        let _ = applied_resource();
        let _ = applied_actor();
        let epoch = fetch_epoch();
        let rt = applied_type();
        let rid = applied_resource();
        let actor = applied_actor();
        loading.set(true);
        spawn(async move {
            let path = format!(
                "{}&_={epoch}",
                build_audit_query(80, &rt, &rid, &actor)
            );
            let result = crate::api::get_json(&path).await;
            if fetch_epoch() != epoch {
                return;
            }
            match result {
                Ok(v) => {
                    events.set(
                        v.get("events")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default(),
                    );
                    scope.set(
                        v.get("scope")
                            .and_then(|x| x.as_str())
                            .unwrap_or("own")
                            .to_string(),
                    );
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            loading.set(false);
        });
    });

    rsx! {
        div { class: "flex h-full flex-col gap-3 p-3",
            div { class: "flex flex-wrap items-start justify-between gap-3",
                div { class: "min-w-0",
                    h2 { class: "text-sm font-semibold",
                        if scope() == "all" { "Audit trail — all activity" } else { "Audit trail — your activity" }
                    }
                    p { class: "mt-0.5 text-xs text-muted-foreground",
                        if scope() == "all" {
                            "Admins see every principal's changes. Each row shows a From → To summary; expand for the full field table. Signed in as "
                        } else {
                            "You only see your own changes. Each row shows a From → To summary; expand for the full field table. Signed in as "
                        }
                        span { class: "font-medium text-foreground", "{actor_name}" }
                        "."
                    }
                }
                div { class: "flex flex-wrap items-center gap-2",
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        disabled: exporting() || (events().is_empty() && !loading()),
                        onclick: move |_| {
                            if exporting() {
                                return;
                            }
                            exporting.set(true);
                            let rt = applied_type();
                            let rid = applied_resource();
                            let actor = applied_actor();
                            spawn(async move {
                                let path = build_audit_query(5000, &rt, &rid, &actor);
                                match crate::api::get_json(&path).await {
                                    Ok(v) => {
                                        let list = v
                                            .get("events")
                                            .and_then(|x| x.as_array())
                                            .cloned()
                                            .unwrap_or_default();
                                        let payload = serde_json::json!({
                                            "exportedAt": chrono::Utc::now().to_rfc3339(),
                                            "count": list.len(),
                                            "events": list,
                                        });
                                        let stamp = chrono::Utc::now().format("%Y-%m-%d-%H-%M-%S");
                                        let pretty =
                                            serde_json::to_string_pretty(&payload).unwrap_or_default();
                                        #[cfg(feature = "desktop")]
                                        {
                                            let path = std::env::temp_dir()
                                                .join(format!("dataflow-audit-{stamp}.json"));
                                            let _ = std::fs::write(&path, &pretty);
                                            tracing::info!(
                                                "Audit export written to {}",
                                                path.display()
                                            );
                                        }
                                        #[cfg(feature = "web")]
                                        {
                                            let filename = format!("dataflow-audit-{stamp}.json");
                                            let _ = document::eval(&format!(
                                                concat!(
                                                    "(function(){{\n",
                                                    "  var blob = new Blob([{json}], {{type:'application/json'}});\n",
                                                    "  var a = document.createElement('a');\n",
                                                    "  a.href = URL.createObjectURL(blob);\n",
                                                    "  a.download = {name};\n",
                                                    "  a.click();\n",
                                                    "  URL.revokeObjectURL(a.href);\n",
                                                    "  return true;\n",
                                                    "}})()"
                                                ),
                                                json = serde_json::to_string(&pretty)
                                                    .unwrap_or_else(|_| "\"\"".into()),
                                                name = serde_json::to_string(&filename)
                                                    .unwrap_or_else(|_| "\"audit.json\"".into()),
                                            ))
                                            .await;
                                        }
                                    }
                                    Err(e) => err.set(Some(e)),
                                }
                                exporting.set(false);
                            });
                        },
                        Download { class: Some("h-3.5 w-3.5".into()) }
                        "Export"
                    }
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        disabled: loading(),
                        onclick: move |_| {
                            if loading() {
                                return;
                            }
                            fetch_epoch.with_mut(|e| *e += 1);
                        },
                        RefreshCw {
                            class: Some(if loading() {
                                "h-3.5 w-3.5 animate-spin".into()
                            } else {
                                "h-3.5 w-3.5".into()
                            })
                        }
                        "Refresh"
                    }
                }
            }

            div { class: "flex flex-wrap items-end gap-2 rounded-md border border-border/70 bg-card/40 p-2",
                div { class: "flex min-w-[8rem] flex-col gap-1",
                    label { class: "text-[10px] font-medium uppercase tracking-wide text-muted-foreground", "Type" }
                    select {
                        class: "h-8 rounded-md border bg-background px-2 text-xs",
                        value: "{filter_type()}",
                        onchange: move |e| filter_type.set(e.value()),
                        option { value: "all", "All" }
                        option { value: "workflow", "Workflow" }
                        option { value: "user", "User" }
                        option { value: "credential", "Credential" }
                        option { value: "variable", "Variable" }
                        option { value: "schedule", "Schedule" }
                        option { value: "webhook", "Webhook" }
                        option { value: "apiProject", "API project" }
                        option { value: "apiEndpoint", "API endpoint" }
                        option { value: "apiKey", "API key" }
                        option { value: "authSettings", "Auth settings" }
                        option { value: "company", "Company" }
                        option { value: "role", "Role" }
                    }
                }
                div { class: "flex min-w-[10rem] flex-1 flex-col gap-1",
                    label { class: "text-[10px] font-medium uppercase tracking-wide text-muted-foreground", "Resource id / name" }
                    input {
                        class: "h-8 rounded-md border bg-background px-2 text-xs",
                        placeholder: "Filter by resource…",
                        value: "{filter_resource()}",
                        oninput: move |e| filter_resource.set(e.value()),
                    }
                }
                if scope() == "all" {
                    div { class: "flex min-w-[8rem] flex-1 flex-col gap-1",
                        label { class: "text-[10px] font-medium uppercase tracking-wide text-muted-foreground", "Actor" }
                        input {
                            class: "h-8 rounded-md border bg-background px-2 text-xs",
                            placeholder: "Filter by actor…",
                            value: "{filter_actor()}",
                            oninput: move |e| filter_actor.set(e.value()),
                        }
                    }
                }
                Button {
                    variant: ButtonVariant::Default,
                    size: ButtonSize::Sm,
                    onclick: move |_| {
                        applied_type.set(filter_type());
                        applied_resource.set(filter_resource());
                        applied_actor.set(filter_actor());
                        fetch_epoch.with_mut(|e| *e += 1);
                    },
                    "Apply"
                }
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    onclick: move |_| {
                        filter_type.set("all".into());
                        filter_resource.set(String::new());
                        filter_actor.set(String::new());
                        applied_type.set("all".into());
                        applied_resource.set(String::new());
                        applied_actor.set(String::new());
                        fetch_epoch.with_mut(|e| *e += 1);
                    },
                    "Reset"
                }
            }

            if let Some(message) = err() {
                Alert {
                    variant: AlertVariant::Destructive,
                    AlertDescription {
                        class: Some("text-destructive".into()),
                        "{message}"
                    }
                }
            }

            if loading() && events().is_empty() {
                PageLoader { label: "Loading audit events…", class: Some("min-h-[6rem] flex-1".into()) }
            } else {
                div { class: "min-h-0 flex-1 overflow-y-auto",
                    div { class: "flex flex-col gap-2",
                        for e in events().iter().cloned() {
                            AuditEventCard { event: e }
                        }
                        if events().is_empty() && err().is_none() && !loading() {
                            Empty { class: Some("border border-dashed".into()),
                                EmptyHeader {
                                    EmptyMedia { variant: EmptyMediaVariant::Icon,
                                        ScrollText { class: Some("size-5".into()) }
                                    }
                                    EmptyTitle { class: Some("text-sm".into()), "No audit events yet" }
                                    EmptyDescription {
                                        "Create or edit workflows, users, credentials, and other resources to populate this trail."
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
