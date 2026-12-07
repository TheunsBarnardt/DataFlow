use dioxus::prelude::*;

use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonSize, ButtonVariant, Card, CardContent,
    ConfirmDeleteDialog, Input, Label, Switch,
};

fn server_url() -> String {
    format!(
        "{}/mcp-server/http",
        crate::api::base_url().trim_end_matches('/')
    )
}

fn cursor_snippet(url: &str, api_key: &str, client_id: &str, client_password: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "botflow": {{
      "type": "streamable-http",
      "url": "{url}",
      "headers": {{
        "Authorization": "Bearer {api_key}",
        "X-Client-Id": "{client_id}",
        "X-Client-Password": "{client_password}"
      }}
    }}
  }}
}}"#
    )
}

#[derive(Clone, PartialEq)]
struct McpClient {
    id: String,
    name: String,
    client_id: String,
    api_key: Option<String>,
    client_password: Option<String>,
}

fn parse_clients(v: &serde_json::Value) -> Vec<McpClient> {
    let opt = |c: &serde_json::Value, k: &str| {
        c.get(k)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    v.get("clients")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| McpClient {
                    id: opt(c, "id").unwrap_or_default(),
                    name: opt(c, "name").unwrap_or_default(),
                    client_id: opt(c, "clientId").unwrap_or_default(),
                    api_key: opt(c, "apiKey"),
                    client_password: opt(c, "clientPassword"),
                })
                .collect()
        })
        .unwrap_or_default()
}

#[component]
pub fn McpPanel() -> Element {
    let mut enabled = use_signal(|| false);
    let mut loading = use_signal(|| true);
    let mut busy = use_signal(|| false);
    let mut err = use_signal(|| None::<String>);
    let mut ok_msg = use_signal(|| None::<String>);
    let mut clients = use_signal(Vec::<McpClient>::new);
    let mut rotate_target = use_signal(|| None::<McpClient>);
    let mut rotating = use_signal(|| false);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            if let Ok(v) = crate::api::get_json("/api/settings/mcp/clients").await {
                clients.set(parse_clients(&v));
            }
            match crate::api::get_json("/api/settings/mcp").await {
                Ok(v) => {
                    let root = v.get("settings").cloned().unwrap_or(v);
                    enabled.set(
                        root.get("enabled")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                    );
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
    let snippet = cursor_snippet(
        &url,
        "bf_YOUR_API_KEY",
        "bfc_YOUR_CLIENT_ID",
        "bfp_YOUR_CLIENT_PASSWORD",
    );
    let client_snippets: Vec<(McpClient, String)> = clients()
        .into_iter()
        .map(|c| {
            let s = cursor_snippet(
                &url,
                c.api_key.as_deref().unwrap_or("bf_YOUR_API_KEY"),
                &c.client_id,
                c.client_password
                    .as_deref()
                    .unwrap_or("bfp_YOUR_CLIENT_PASSWORD"),
            );
            (c, s)
        })
        .collect();

    let rotate_pending = rotate_target();

    rsx! {
        if let Some(target) = rotate_pending {
            ConfirmDeleteDialog {
                title: "Regenerate credentials?".to_string(),
                description: format!(
                    "This issues a new API key and password for {}. The current ones stop working immediately, so update every agent that uses them.",
                    if target.name.is_empty() { "this client" } else { target.name.as_str() }
                ),
                confirm_label: "Regenerate".to_string(),
                busy: rotating(),
                on_cancel: move |_| rotate_target.set(None),
                on_confirm: move |_| {
                    let id = target.id.clone();
                    rotating.set(true);
                    spawn(async move {
                        match crate::api::post_json(
                            &format!("/api/settings/mcp/clients/{id}/rotate"),
                            serde_json::json!({}),
                        )
                        .await
                        {
                            Ok(_) => {
                                err.set(None);
                                ok_msg.set(Some(
                                    "Credentials regenerated. Update the snippet in your agent.".into(),
                                ));
                                reload();
                            }
                            Err(e) => err.set(Some(e)),
                        }
                        rotating.set(false);
                        rotate_target.set(None);
                    });
                },
            }
        }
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
                                    "When enabled, authenticated clients get tools matching their permissions. Enable access type mcp on Mapping — it reuses that project's checked Allow API calls / Allow flows."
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
                                            "On the client's "
                                            span { class: "font-medium text-foreground", "Mapping" }
                                            " page, map the API project(s), enable access type "
                                            span { class: "font-medium text-foreground", "mcp" }
                                            ", and leave Allow flows / endpoints empty for all or list the ones the agent may use."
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
                                            "Reload MCP in the agent (or restart Cursor/Claude). The agent can then search, create/update workflows, and execute flows allowed by Mapping without Studio UI."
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

                                for (client , client_snippet) in client_snippets.iter().cloned() {
                                    div { class: "space-y-2", key: "{client.client_id}",
                                        Label { class: Some("text-xs".into()),
                                            "Cursor mcp.json snippet — {client.name}"
                                        }
                                        div { class: "rounded-md border bg-muted/30 p-3",
                                            pre { class: "overflow-x-auto whitespace-pre-wrap break-all text-[11px] leading-relaxed text-foreground",
                                                "{client_snippet}"
                                            }
                                            div { class: "mt-2",
                                                Button {
                                                    variant: ButtonVariant::Secondary,
                                                    size: ButtonSize::Sm,
                                                    onclick: {
                                                        let client_snippet = client_snippet.clone();
                                                        move |_| {
                                                            if crate::clipboard::copy_text(&client_snippet) {
                                                                ok_msg.set(Some("Cursor mcp.json snippet copied.".into()));
                                                            } else {
                                                                err.set(Some("Could not copy to clipboard.".into()));
                                                            }
                                                        }
                                                    },
                                                    "Copy Cursor snippet"
                                                }
                                                if client.api_key.is_none() || client.client_password.is_none() {
                                                    Button {
                                                        variant: ButtonVariant::Outline,
                                                        size: ButtonSize::Sm,
                                                        class: Some("ml-2".into()),
                                                        disabled: rotating(),
                                                        onclick: {
                                                            let target = client.clone();
                                                            move |_| rotate_target.set(Some(target.clone()))
                                                        },
                                                        "Regenerate credentials"
                                                    }
                                                }
                                            }
                                        }
                                        if client.api_key.is_none() || client.client_password.is_none() {
                                            p { class: "text-xs text-muted-foreground",
                                                "Credentials for this client were created before they could be shown here. Click Regenerate credentials to issue new ones, which will be shown in the snippet above. The old key and password stop working."
                                            }
                                        }
                                    }
                                }

                                if client_snippets.is_empty() {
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
                                            "No API client has MCP access yet. Create one in Settings → API Integration and enable access type mcp on its Mapping page — it will appear here with its credentials filled in."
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
        }
    }
}
