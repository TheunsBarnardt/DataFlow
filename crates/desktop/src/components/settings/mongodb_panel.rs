use dioxus::prelude::*;

use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent, Input, Label,
    Switch, Toast,
};

#[derive(Clone, Default)]
struct MongoStatus {
    uri_masked: String,
    database: String,
    connected: bool,
    credentials_key_set: bool,
    server_env_path: String,
    guidance: String,
    collections: Vec<(String, u64)>,
}

fn parse_status(v: &serde_json::Value) -> MongoStatus {
    let collections = v
        .get("collections")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| {
            let name = c.get("name")?.as_str()?.to_string();
            let count = c.get("count")?.as_u64().or_else(|| c.get("count")?.as_i64().map(|n| n as u64))?;
            Some((name, count))
        })
        .collect();
    MongoStatus {
        uri_masked: v
            .get("uriMasked")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        database: v
            .get("database")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        connected: v
            .get("connected")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        credentials_key_set: v
            .get("credentialsKeySet")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        server_env_path: v
            .get("serverEnvPath")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        guidance: v
            .get("guidance")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        collections,
    }
}

fn download_text_file(filename: &str, text: &str) {
    let filename_js = serde_json::to_string(filename).unwrap_or_else(|_| "\"backup.json\"".into());
    let text_js = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    let _ = document::eval(&format!(
        r#"(function(){{
  const blob = new Blob([{text_js}], {{ type: "application/json" }});
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = {filename_js};
  a.click();
  URL.revokeObjectURL(url);
}})()"#
    ));
}

#[component]
pub fn MongodbPanel() -> Element {
    let mut status = use_signal(MongoStatus::default);
    let mut loading = use_signal(|| true);
    let mut busy = use_signal(|| false);
    let mut err = use_signal(|| None::<String>);
    let mut ok_msg = use_signal(|| None::<String>);

    let mut toast = use_signal(|| None::<(String, AlertVariant)>);
    let mut allow_invalid = use_signal(|| false);
    let mut allow_invalid_target = use_signal(|| false);

    let mut uri_draft = use_signal(String::new);
    let mut include_runs = use_signal(|| false);
    let mut include_audit = use_signal(|| false);
    let mut include_jobs = use_signal(|| false);

    let mut restore_text = use_signal(String::new);
    let mut restore_mode = use_signal(|| "merge".to_string());
    let mut target_uri = use_signal(String::new);
    let mut restore_filename = use_signal(|| None::<String>);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            match crate::api::get_json("/api/settings/mongodb").await {
                Ok(v) => {
                    status.set(parse_status(&v));
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            loading.set(false);
        });
    };

    use_effect(move || {
        reload();
    });

    let s = status();

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "border-b px-8 py-5",
                h1 { class: "text-[1.75rem] font-normal leading-[1.25]", "MongoDB Management" }
                p { class: "mt-1 text-sm leading-[1.35] text-muted-foreground",
                    "Connection settings, backup, and restore for moving Otto1890 Flow data between local and production."
                }
            }

            div { class: "flex min-h-0 flex-1 flex-col gap-6 p-6",
                if let Some(e) = err() {
                    Alert { variant: AlertVariant::Destructive,
                        AlertDescription { "{e}" }
                    }
                }
                if let Some(m) = ok_msg() {
                    Alert { variant: AlertVariant::Default,
                        AlertDescription { "{m}" }
                    }
                }

                if !s.guidance.is_empty() {
                    Card {
                        CardContent { class: Some("space-y-2 p-4 text-sm text-muted-foreground".into()),
                            p { class: "font-medium text-foreground", "Local → production" }
                            p { "{s.guidance}" }
                            p {
                                "Use the same "
                                code { class: "text-xs", "CREDENTIALS_KEY" }
                                " on both environments or restored credentials will not decrypt."
                            }
                        }
                    }
                }

                // Connection
                Card {
                    CardContent { class: Some("space-y-4 p-5".into()),
                        div {
                            div { class: "text-sm font-medium", "Connection" }
                            p { class: "mt-1 text-xs text-muted-foreground",
                                "Current engine database. Saving a new URI writes server.env and requires a restart."
                            }
                        }
                        div { class: "grid gap-3 sm:grid-cols-2",
                            div {
                                Label { "Active URI (masked)" }
                                Input {
                                    class: Some("mt-1 font-mono text-xs".into()),
                                    value: if loading() { "…".into() } else { s.uri_masked.clone() },
                                    readonly: true,
                                }
                            }
                            div {
                                Label { "Database" }
                                Input {
                                    class: Some("mt-1".into()),
                                    value: if loading() {
                                        "…".into()
                                    } else if s.connected {
                                        s.database.clone()
                                    } else {
                                        "disconnected".into()
                                    },
                                    readonly: true,
                                }
                            }
                        }
                        if !s.server_env_path.is_empty() {
                            p { class: "text-[11px] text-muted-foreground",
                                "Persisted to "
                                code { class: "text-[11px]", "{s.server_env_path}" }
                            }
                        }
                        div { class: "space-y-2",
                            Label { "New MongoDB URI" }
                            Input {
                                class: Some("mt-1 font-mono text-xs".into()),
                                value: uri_draft(),
                                placeholder: "mongodb://user:pass@prod-host:27017/botflow",
                                oninput: move |e: FormEvent| uri_draft.set(e.value()),
                            }
                            div { class: "flex items-center justify-between gap-4",
                                div {
                                    div { class: "text-sm", "Allow self-signed certificate" }
                                    p { class: "text-xs text-muted-foreground",
                                        "Skip TLS certificate validation (for private / self-signed servers). Only use on trusted networks."
                                    }
                                }
                                Switch {
                                    checked: allow_invalid(),
                                    on_checked_change: move |v: bool| allow_invalid.set(v),
                                }
                            }
                            div { class: "flex flex-wrap gap-2",
                                Button {
                                    variant: ButtonVariant::Outline,
                                    disabled: busy() || uri_draft().trim().is_empty(),
                                    onclick: move |_| {
                                        let uri = uri_draft();
                                        let allow = allow_invalid();
                                        spawn(async move {
                                            busy.set(true);
                                            ok_msg.set(None);
                                            match crate::api::post_json(
                                                "/api/settings/mongodb/test",
                                                serde_json::json!({
                                                    "uri": uri,
                                                    "allowInvalidCerts": allow,
                                                }),
                                            )
                                            .await
                                            {
                                                Ok(v) => {
                                                    let db = v
                                                        .get("database")
                                                        .and_then(|x| x.as_str())
                                                        .unwrap_or("?");
                                                    let msg = format!("Connection OK — database `{db}`");
                                                    ok_msg.set(Some(msg.clone()));
                                                    toast.set(Some((msg, AlertVariant::Success)));
                                                    err.set(None);
                                                }
                                                Err(e) => {
                                                    toast.set(Some((e.clone(), AlertVariant::Destructive)));
                                                    err.set(Some(e));
                                                    ok_msg.set(None);
                                                }
                                            }
                                            busy.set(false);
                                        });
                                    },
                                    if busy() { "Testing…" } else { "Test connection" }
                                }
                                Button {
                                    disabled: busy() || uri_draft().trim().is_empty(),
                                    onclick: move |_| {
                                        let uri = uri_draft();
                                        let allow = allow_invalid();
                                        spawn(async move {
                                            busy.set(true);
                                            ok_msg.set(None);
                                            match crate::api::patch_json(
                                                "/api/settings/mongodb",
                                                serde_json::json!({
                                                    "uri": uri,
                                                    "allowInvalidCerts": allow,
                                                }),
                                            )
                                            .await
                                            {
                                                Ok(v) => {
                                                    let msg = v
                                                        .get("message")
                                                        .and_then(|x| x.as_str())
                                                        .unwrap_or("Saved. Restart required.");
                                                    ok_msg.set(Some(msg.to_string()));
                                                    toast.set(Some((msg.to_string(), AlertVariant::Success)));
                                                    err.set(None);
                                                    uri_draft.set(String::new());
                                                    reload();
                                                }
                                                Err(e) => {
                                                    toast.set(Some((e.clone(), AlertVariant::Destructive)));
                                                    err.set(Some(e));
                                                    ok_msg.set(None);
                                                }
                                            }
                                            busy.set(false);
                                        });
                                    },
                                    "Save URI (restart required)"
                                }
                            }
                        }
                        if !s.collections.is_empty() {
                            div { class: "rounded-md border",
                                div { class: "border-b px-3 py-2 text-xs font-medium text-muted-foreground",
                                    "Collections"
                                }
                                div { class: "max-h-48 divide-y overflow-y-auto",
                                    for (name, count) in s.collections.clone() {
                                        div { class: "flex items-center justify-between gap-3 px-3 py-1.5 text-sm",
                                            code { class: "text-xs", "{name}" }
                                            span { class: "text-xs text-muted-foreground", "{count}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Backup
                Card {
                    CardContent { class: Some("space-y-4 p-5".into()),
                        div {
                            div { class: "text-sm font-medium", "Backup" }
                            p { class: "mt-1 text-xs text-muted-foreground",
                                "Export a portable JSON archive. Runs / audit / jobs are excluded by default (enable if you need them)."
                            }
                        }
                        div { class: "flex flex-col gap-3",
                            div { class: "flex items-center justify-between gap-4",
                                div {
                                    div { class: "text-sm", "Include runs" }
                                    p { class: "text-xs text-muted-foreground", "Execution history (can be large)" }
                                }
                                Switch {
                                    checked: include_runs(),
                                    on_checked_change: move |v: bool| include_runs.set(v),
                                }
                            }
                            div { class: "flex items-center justify-between gap-4",
                                div {
                                    div { class: "text-sm", "Include audit events" }
                                    p { class: "text-xs text-muted-foreground", "Audit trail collection" }
                                }
                                Switch {
                                    checked: include_audit(),
                                    on_checked_change: move |v: bool| include_audit.set(v),
                                }
                            }
                            div { class: "flex items-center justify-between gap-4",
                                div {
                                    div { class: "text-sm", "Include jobs / workers" }
                                    p { class: "text-xs text-muted-foreground", "Queue state (usually skip)" }
                                }
                                Switch {
                                    checked: include_jobs(),
                                    on_checked_change: move |v: bool| include_jobs.set(v),
                                }
                            }
                        }
                        Button {
                            disabled: busy(),
                            onclick: move |_| {
                                let runs = include_runs();
                                let audit = include_audit();
                                let jobs = include_jobs();
                                spawn(async move {
                                    busy.set(true);
                                    ok_msg.set(None);
                                    match crate::api::post_json(
                                        "/api/settings/mongodb/backup",
                                        serde_json::json!({
                                            "includeRuns": runs,
                                            "includeAudit": audit,
                                            "includeJobs": jobs,
                                        }),
                                    )
                                    .await
                                    {
                                        Ok(v) => {
                                            let filename = v
                                                .get("filename")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("botflow-mongo-backup.json");
                                            let text = v
                                                .get("archiveText")
                                                .and_then(|x| x.as_str())
                                                .map(|s| s.to_string())
                                                .or_else(|| {
                                                    v.get("archive").and_then(|a| {
                                                        serde_json::to_string(a).ok()
                                                    })
                                                });
                                            if let Some(text) = text {
                                                download_text_file(filename, &text);
                                                let docs = v
                                                    .get("documentCount")
                                                    .and_then(|x| x.as_u64())
                                                    .unwrap_or(0);
                                                let msg = format!("Backup downloaded ({docs} documents).");
                                                ok_msg.set(Some(msg.clone()));
                                                toast.set(Some((msg, AlertVariant::Success)));
                                                err.set(None);
                                            } else {
                                                err.set(Some("Backup response missing archive".into()));
                                            }
                                        }
                                        Err(e) => {
                                            toast.set(Some((e.clone(), AlertVariant::Destructive)));
                                            err.set(Some(e));
                                            ok_msg.set(None);
                                        }
                                    }
                                    busy.set(false);
                                });
                            },
                            if busy() { "Working…" } else { "Download backup" }
                        }
                    }
                }

                // Restore
                Card {
                    CardContent { class: Some("space-y-4 p-5".into()),
                        div {
                            div { class: "text-sm font-medium", "Restore / transfer" }
                            p { class: "mt-1 text-xs text-muted-foreground",
                                "Load a backup into the current database, or push it to a different environment via target URI."
                            }
                        }
                        div { class: "space-y-2",
                            Label { "Backup file" }
                            input {
                                r#type: "file",
                                accept: ".json,application/json",
                                class: "block w-full text-sm text-muted-foreground file:mr-3 file:rounded-md file:border-0 file:bg-secondary file:px-3 file:py-1.5 file:text-sm file:font-medium",
                                onchange: move |evt: FormEvent| {
                                    let files = evt.files();
                                    if let Some(file) = files.into_iter().next() {
                                        let name = file.name();
                                        restore_filename.set(Some(name.clone()));
                                        spawn(async move {
                                            match file.read_string().await {
                                                Ok(contents) => {
                                                    restore_text.set(contents);
                                                    err.set(None);
                                                    ok_msg.set(Some(format!("Loaded {name}")));
                                                }
                                                Err(e) => {
                                                    err.set(Some(format!(
                                                        "Could not read backup file: {e}"
                                                    )));
                                                }
                                            }
                                        });
                                    }
                                },
                            }
                            if let Some(name) = restore_filename() {
                                p { class: "text-xs text-muted-foreground", "Selected: {name}" }
                            }
                        }
                        div { class: "grid gap-3 sm:grid-cols-2",
                            div {
                                Label { "Mode" }
                                select {
                                    class: "mt-1 flex h-9 w-full rounded-md border border-input bg-transparent px-3 text-sm shadow-xs",
                                    value: restore_mode(),
                                    onchange: move |e: FormEvent| restore_mode.set(e.value()),
                                    option { value: "merge", "Merge (upsert by _id)" }
                                    option { value: "replace", "Replace (drop collections first)" }
                                }
                            }
                            div {
                                Label { "Target URI (optional)" }
                                Input {
                                    class: Some("mt-1 font-mono text-xs".into()),
                                    value: target_uri(),
                                    placeholder: "Leave empty = current DB; or prod URI",
                                    oninput: move |e: FormEvent| target_uri.set(e.value()),
                                }
                            }
                        }
                        div { class: "flex items-center justify-between gap-4",
                            div {
                                div { class: "text-sm", "Allow self-signed certificate (target)" }
                                p { class: "text-xs text-muted-foreground",
                                    "Only applies when a target URI is set."
                                }
                            }
                            Switch {
                                checked: allow_invalid_target(),
                                on_checked_change: move |v: bool| allow_invalid_target.set(v),
                            }
                        }
                        if !s.credentials_key_set {
                            p { class: "text-xs text-amber-600 dark:text-amber-400",
                                "CREDENTIALS_KEY is not set on this engine. Set the same key in prod before relying on restored credentials."
                            }
                        }
                        Button {
                            variant: ButtonVariant::Destructive,
                            disabled: busy() || restore_text().trim().is_empty(),
                            onclick: move |_| {
                                let text = restore_text();
                                let mode = restore_mode();
                                let target = target_uri();
                                let allow = allow_invalid_target();
                                spawn(async move {
                                    busy.set(true);
                                    ok_msg.set(None);
                                    let mut body = serde_json::json!({
                                        "archiveText": text,
                                        "mode": mode,
                                        "allowInvalidCerts": allow,
                                    });
                                    if !target.trim().is_empty() {
                                        body.as_object_mut().unwrap().insert(
                                            "targetUri".into(),
                                            serde_json::Value::String(target.trim().to_string()),
                                        );
                                    }
                                    match crate::api::post_json("/api/settings/mongodb/restore", body)
                                        .await
                                    {
                                        Ok(v) => {
                                            let note = v
                                                .get("note")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("Restore completed.");
                                            let target_db = v
                                                .pointer("/result/targetDatabase")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("?");
                                            let msg = format!("Restored into `{target_db}`. {note}");
                                            ok_msg.set(Some(msg.clone()));
                                            toast.set(Some((msg, AlertVariant::Success)));
                                            err.set(None);
                                            if target.trim().is_empty() {
                                                reload();
                                            }
                                        }
                                        Err(e) => {
                                            toast.set(Some((e.clone(), AlertVariant::Destructive)));
                                            err.set(Some(e));
                                            ok_msg.set(None);
                                        }
                                    }
                                    busy.set(false);
                                });
                            },
                            if busy() { "Restoring…" } else { "Restore backup" }
                        }
                    }
                }
            }

            if let Some((msg, variant)) = toast() {
                Toast {
                    message: msg,
                    variant: Some(variant),
                    on_dismiss: move |_| toast.set(None),
                }
            }
        }
    }
}
