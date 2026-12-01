use dioxus::prelude::*;

use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonSize, ButtonVariant, Card, CardContent,
    Empty, EmptyDescription, Input, Label, Switch,
};

#[derive(Clone, PartialEq)]
struct McpWorkflowRow {
    id: String,
    name: String,
    description: String,
    available: bool,
    enabled: bool,
}

fn parse_workflows(v: &serde_json::Value) -> Vec<McpWorkflowRow> {
    v.get("workflows")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|w| {
            let id = w
                .get("id")
                .and_then(|x| x.as_str())
                .or_else(|| w.get("_id").and_then(|x| x.as_str()))?
                .to_string();
            let name = w
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("Untitled")
                .to_string();
            let description = w
                .get("description")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let available = w
                .get("availableInMcp")
                .or_else(|| w.get("availableInMCP"))
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let enabled = w
                .get("enabled")
                .and_then(|x| x.as_bool())
                .unwrap_or(true);
            Some(McpWorkflowRow {
                id,
                name,
                description,
                available,
                enabled,
            })
        })
        .collect()
}

fn server_url() -> String {
    format!(
        "{}/mcp-server/http",
        crate::api::base_url().trim_end_matches('/')
    )
}

fn cursor_snippet(url: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "botflow": {{
      "type": "streamable-http",
      "url": "{url}",
      "headers": {{
        "Authorization": "Bearer bf_YOUR_API_KEY",
        "X-Client-Id": "bfc_YOUR_CLIENT_ID",
        "X-Client-Password": "bfp_YOUR_CLIENT_PASSWORD"
      }}
    }}
  }}
}}"#
    )
}

#[component]
pub fn McpPanel() -> Element {
    let mut enabled = use_signal(|| false);
    let mut workflows = use_signal(Vec::<McpWorkflowRow>::new);
    let mut loading = use_signal(|| true);
    let mut busy = use_signal(|| false);
    let mut err = use_signal(|| None::<String>);
    let mut ok_msg = use_signal(|| None::<String>);
    let mut toggling_id = use_signal(|| None::<String>);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            match crate::api::get_json("/api/settings/mcp").await {
                Ok(v) => {
                    let root = v.get("settings").cloned().unwrap_or(v);
                    enabled.set(
                        root.get("enabled")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                    );
                    workflows.set(parse_workflows(&root));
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

    let url = server_url();
    let snippet = cursor_snippet(&url);
    let exposed = workflows().iter().filter(|w| w.available).count();

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "border-b px-8 py-5",
                h1 { class: "text-[1.75rem] font-normal leading-[1.25]", "Instance-level MCP" }
                p { class: "mt-1 text-sm leading-[1.35] text-muted-foreground",
                    "Expose Otto1890 Flow over MCP. Clients inherit the authenticated user or API Integration roles — they can only do what those roles allow."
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

                Card {
                    CardContent { class: Some("space-y-4 p-5".into()),
                        div { class: "flex items-start justify-between gap-4",
                            div { class: "min-w-0 flex-1",
                                div { class: "text-sm font-medium", "MCP access" }
                                p { class: "mt-1 text-xs text-muted-foreground",
                                    "When enabled, authenticated clients get tools matching their permissions: read/search flows & API projects, create/edit flows & endpoints, bind credentials, manage $vars, execute (Available in MCP), and Context prefs."
                                }
                            }
                            Switch {
                                checked: enabled(),
                                disabled: loading() || busy(),
                                on_checked_change: move |next: bool| {
                                    busy.set(true);
                                    ok_msg.set(None);
                                    spawn(async move {
                                        let body = serde_json::json!({ "enabled": next });
                                        match crate::api::patch_json("/api/settings/mcp", body).await {
                                            Ok(v) => {
                                                let root = v.get("settings").cloned().unwrap_or(v);
                                                enabled.set(
                                                    root.get("enabled")
                                                        .and_then(|x| x.as_bool())
                                                        .unwrap_or(next),
                                                );
                                                workflows.set(parse_workflows(&root));
                                                err.set(None);
                                                ok_msg.set(Some(if next {
                                                    "MCP access enabled.".into()
                                                } else {
                                                    "MCP access disabled.".into()
                                                }));
                                            }
                                            Err(e) => err.set(Some(e)),
                                        }
                                        busy.set(false);
                                    });
                                },
                            }
                        }

                        if enabled() {
                            div { class: "space-y-4 border-t pt-4",
                                div { class: "space-y-2",
                                    Label { class: Some("text-xs".into()), "How to connect an AI agent" }
                                    ol { class: "list-decimal space-y-2 pl-5 text-xs leading-relaxed text-muted-foreground",
                                        li {
                                            "In "
                                            span { class: "font-medium text-foreground", "Settings → API Integration" }
                                            ", create a "
                                            span { class: "font-medium text-foreground", "New API client" }
                                            ". Assign roles the agent needs (e.g. read, write, execute) and keep Connect granted."
                                        }
                                        li {
                                            "On create, copy the one-time credentials: "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "apiKey (bf_…)" }
                                            ", "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "clientId (bfc_…)" }
                                            ", and "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "clientPassword (bfp_…)" }
                                            ". They are not shown again."
                                        }
                                        li {
                                            "Below, mark workflows "
                                            span { class: "font-medium text-foreground", "Available in MCP" }
                                            " if the agent should run them (still requires the execute permission)."
                                        }
                                        li {
                                            "In Cursor or Claude Desktop, open "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "mcp.json" }
                                            " and paste the snippet. Replace the placeholders with the credentials from step 2 (or use env vars)."
                                        }
                                        li {
                                            "Auth options — use either "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "Authorization: Bearer bf_…" }
                                            " / "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "X-Api-Key" }
                                            ", or "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "X-Client-Id" }
                                            " + "
                                            code { class: "rounded bg-muted px-1 font-mono text-[11px]", "X-Client-Password" }
                                            ". MCP inherits that client's roles; there is no separate MCP grant."
                                        }
                                        li {
                                            "Reload MCP in the agent (or restart Cursor/Claude). The agent can then search, create/update workflows, and execute allowed flows without Studio UI."
                                        }
                                    }
                                    p { class: "text-xs text-muted-foreground",
                                        "Local desktop auth is off by default — headers are only required when instance auth is enabled."
                                    }
                                }

                                div { class: "space-y-2",
                                    Label { class: Some("text-xs".into()), "Server URL" }
                                    div { class: "flex gap-2",
                                        Input {
                                            value: url.clone(),
                                            readonly: true,
                                            class: Some("font-mono text-xs".into()),
                                        }
                                        Button {
                                            variant: ButtonVariant::Outline,
                                            size: ButtonSize::Sm,
                                            onclick: {
                                                let url = url.clone();
                                                move |_| {
                                                    if crate::clipboard::copy_text(&url) {
                                                        ok_msg.set(Some("Server URL copied.".into()));
                                                    } else {
                                                        err.set(Some("Could not copy to clipboard.".into()));
                                                    }
                                                }
                                            },
                                            "Copy"
                                        }
                                    }
                                }

                                div { class: "space-y-2",
                                    Label { class: Some("text-xs".into()), "Cursor mcp.json snippet" }
                                    div { class: "rounded-md border bg-muted/30 p-3",
                                        pre { class: "overflow-x-auto whitespace-pre-wrap break-all text-[11px] leading-relaxed text-foreground",
                                            "{snippet}"
                                        }
                                        div { class: "mt-2",
                                            Button {
                                                variant: ButtonVariant::Secondary,
                                                size: ButtonSize::Sm,
                                                onclick: {
                                                    let snippet = snippet.clone();
                                                    move |_| {
                                                        if crate::clipboard::copy_text(&snippet) {
                                                            ok_msg.set(Some("Cursor mcp.json snippet copied.".into()));
                                                        } else {
                                                            err.set(Some("Could not copy to clipboard.".into()));
                                                        }
                                                    }
                                                },
                                                "Copy Cursor snippet"
                                            }
                                        }
                                    }
                                    p { class: "text-xs text-muted-foreground",
                                        { "Prefer env vars for secrets (e.g. ${env:BOTFLOW_API_KEY}) instead of hardcoding keys in mcp.json." }
                                    }
                                }
                            }
                        }
                    }
                }

                Card {
                    CardContent { class: Some("space-y-3 p-5".into()),
                        div { class: "flex items-baseline justify-between gap-3",
                            div {
                                div { class: "text-sm font-medium", "Executable via MCP" }
                                p { class: "mt-0.5 text-xs text-muted-foreground",
                                    "{exposed} workflow(s) marked Available in MCP (clients still need the execute permission)"
                                }
                            }
                        }

                        if loading() {
                            p { class: "text-sm text-muted-foreground", "Loading workflows…" }
                        } else if workflows().is_empty() {
                            Empty {
                                EmptyDescription { "No workflows yet. Create a workflow, then enable Available in MCP here." }
                            }
                        } else {
                            div { class: "divide-y rounded-md border",
                                for w in workflows() {
                                    {
                                        let wid = w.id.clone();
                                        let name = w.name.clone();
                                        let desc = w.description.clone();
                                        let available = w.available;
                                        let wf_enabled = w.enabled;
                                        let toggling = toggling_id().as_deref() == Some(wid.as_str());
                                        rsx! {
                                            div { class: "flex items-start justify-between gap-4 px-4 py-3",
                                                div { class: "min-w-0 flex-1",
                                                    div { class: "truncate text-sm font-medium",
                                                        "{name}"
                                                        if !wf_enabled {
                                                            span { class: "ml-2 text-xs font-normal text-muted-foreground", "(disabled)" }
                                                        }
                                                    }
                                                    if !desc.is_empty() {
                                                        p { class: "mt-0.5 line-clamp-2 text-xs text-muted-foreground", "{desc}" }
                                                    } else {
                                                        p { class: "mt-0.5 font-mono text-[11px] text-muted-foreground", "{wid}" }
                                                    }
                                                }
                                                div { class: "flex shrink-0 items-center gap-2",
                                                    span { class: "text-xs text-muted-foreground", "Available in MCP" }
                                                    Switch {
                                                        checked: available,
                                                        disabled: !enabled() || busy() || toggling,
                                                        size: Some("sm".into()),
                                                        on_checked_change: move |next: bool| {
                                                            let id = wid.clone();
                                                            toggling_id.set(Some(id.clone()));
                                                            ok_msg.set(None);
                                                            spawn(async move {
                                                                let path = format!("/api/workflows/{id}/mcp");
                                                                let body = serde_json::json!({ "availableInMcp": next });
                                                                match crate::api::patch_json(&path, body).await {
                                                                    Ok(_) => {
                                                                        workflows.with_mut(|list| {
                                                                            if let Some(row) = list.iter_mut().find(|r| r.id == id) {
                                                                                row.available = next;
                                                                            }
                                                                        });
                                                                        err.set(None);
                                                                    }
                                                                    Err(e) => err.set(Some(e)),
                                                                }
                                                                toggling_id.set(None);
                                                            });
                                                        },
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !enabled() {
                                p { class: "text-xs text-muted-foreground",
                                    "Enable MCP access above before clients can use these workflows."
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
