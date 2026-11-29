use dioxus::prelude::*;

use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent, Input, Label,
};

#[derive(Clone, PartialEq)]
struct AgentForm {
    provider: String,
    model: String,
    base_url: String,
    api_key: String,
    has_api_key: bool,
}

impl Default for AgentForm {
    fn default() -> Self {
        Self {
            provider: "microsoft_copilot".into(),
            model: "gpt-4o".into(),
            base_url: String::new(),
            api_key: String::new(),
            has_api_key: false,
        }
    }
}

#[derive(Clone, Copy)]
struct ProviderInfo {
    id: &'static str,
    title: &'static str,
    badge: &'static str,
    summary: &'static str,
    howto: &'static str,
    /// What BotFlow can do today without an org-provided API.
    reality: &'static str,
    needs_key: bool,
}

fn providers() -> [ProviderInfo; 4] {
    [
        ProviderInfo {
            id: "microsoft_copilot",
            title: "Microsoft Copilot",
            badge: "Company",
            summary: "Microsoft 365 Copilot / Azure OpenAI that your company already licenses.",
            howto: "The Copilot *app* is not an API. Ask IT for the Azure OpenAI or Microsoft Foundry endpoint + key (or deployment) that backs Copilot for apps.",
            reality: "Works once IT gives you an Azure OpenAI endpoint + key. Sign-in with Microsoft (no key) is not wired yet.",
            needs_key: true,
        },
        ProviderInfo {
            id: "claude",
            title: "Claude",
            badge: "Anthropic",
            summary: "Claude models (Sonnet / Opus) for flow authoring.",
            howto: "Claude Desktop / claude.ai is not an API. Use an Anthropic Console API key, or route Claude through OpenRouter.",
            reality: "Easiest today: pick OpenRouter and model anthropic/claude-sonnet-4. Or paste an Anthropic/OpenRouter key here with OpenRouter as the base.",
            needs_key: true,
        },
        ProviderInfo {
            id: "cursor",
            title: "Cursor",
            badge: "App only",
            summary: "Same models you use in Cursor — but Cursor does not expose them to other apps.",
            howto: "There is no Cursor API key for BotFlow. Use OpenRouter (or your company gateway) with the model you use in Cursor.",
            reality: "Selecting Cursor switches you to OpenRouter-style setup so you can match Cursor’s models.",
            needs_key: true,
        },
        ProviderInfo {
            id: "openrouter",
            title: "OpenRouter",
            badge: "Ready",
            summary: "One API key for Claude, GPT, and more — works with BotFlow today.",
            howto: "Create a key at openrouter.ai and paste it below.",
            reality: "Best option when you have apps (Claude / Cursor) but no direct vendor API keys.",
            needs_key: true,
        },
    ]
}

fn info_for(id: &str) -> ProviderInfo {
    for p in providers() {
        if p.id == id {
            return p;
        }
    }
    providers()[3]
}

fn default_model_for(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "gpt-4o",
        "claude" | "cursor" | "openrouter" => "anthropic/claude-sonnet-4",
        _ => "gpt-4o-mini",
    }
}

fn default_base_hint(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
        "claude" | "cursor" | "openrouter" => "https://openrouter.ai/api/v1",
        _ => "https://api.openai.com/v1",
    }
}

fn show_endpoint(provider: &str) -> bool {
    matches!(provider, "microsoft_copilot" | "openai_compatible")
        || provider == "claude"
        || provider == "cursor"
}

fn key_label(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "Azure OpenAI API key",
        "claude" => "Anthropic or OpenRouter API key",
        "cursor" => "OpenRouter (or gateway) API key",
        "openrouter" => "OpenRouter API key",
        _ => "API key",
    }
}

#[component]
pub fn AssistantPanel() -> Element {
    let mut form = use_signal(AgentForm::default);
    let mut loading = use_signal(|| true);
    let mut saving = use_signal(|| false);
    let mut testing = use_signal(|| false);
    let mut err = use_signal(|| None::<String>);
    let mut ok_msg = use_signal(|| None::<String>);

    use_effect(move || {
        spawn(async move {
            loading.set(true);
            match crate::api::get_json("/api/settings/agent").await {
                Ok(v) => {
                    let root = v.get("settings").cloned().unwrap_or(v);
                    let provider = root
                        .get("provider")
                        .and_then(|x| x.as_str())
                        .unwrap_or("microsoft_copilot")
                        .to_string();
                    let model = root
                        .get("model")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| default_model_for(&provider))
                        .to_string();
                    let base_url = root
                        .get("baseUrl")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let has_api_key = root
                        .get("hasApiKey")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false);
                    form.set(AgentForm {
                        provider,
                        model,
                        base_url,
                        api_key: String::new(),
                        has_api_key,
                    });
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            loading.set(false);
        });
    });

    let f = form();
    let meta = info_for(&f.provider);

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "border-b px-8 py-5",
                h1 { class: "text-[1.75rem] font-normal leading-[1.25]", "Assistant" }
                p { class: "mt-1 max-w-2xl text-sm leading-[1.35] text-muted-foreground",
                    "Choose how the workflow Agent uses AI. Apps (Copilot, Claude, Cursor) are licenses for those products — BotFlow needs an API path underneath. OpenRouter is the simplest bridge when you only have apps."
                }
            }

            div { class: "flex min-h-0 flex-1 flex-col gap-6 p-6",
                if let Some(message) = err() {
                    Alert {
                        variant: AlertVariant::Destructive,
                        AlertDescription { "{message}" }
                    }
                }
                if let Some(message) = ok_msg() {
                    Alert {
                        AlertDescription { "{message}" }
                    }
                }

                if loading() {
                    p { class: "text-sm text-muted-foreground", "Loading…" }
                } else {
                    Card { class: Some("border-dashed bg-muted/20".into()),
                        CardContent { class: Some("space-y-2 p-4 text-sm".into()),
                            p { class: "font-medium text-foreground", "Apps vs API" }
                            p { class: "text-muted-foreground",
                                "Having Microsoft Copilot, Claude, or Cursor installed means you can use those products — it does not automatically give BotFlow a key. IT can share Azure OpenAI for Copilot, or you can use OpenRouter for Claude/Cursor-class models."
                            }
                        }
                    }

                    div { class: "space-y-3",
                        Label { "Provider" }
                        div { class: "grid gap-3 sm:grid-cols-2",
                            for p in providers() {
                                {
                                    let id = p.id;
                                    let selected = f.provider == id;
                                    rsx! {
                                        button {
                                            key: "{id}",
                                            r#type: "button",
                                            class: if selected {
                                                "rounded-xl border-2 border-primary bg-primary/5 p-4 text-left transition-colors"
                                            } else {
                                                "rounded-xl border bg-card p-4 text-left transition-colors hover:bg-muted/40"
                                            },
                                            onclick: move |_| {
                                                let mut next = form();
                                                next.provider = id.to_string();
                                                next.model = default_model_for(id).into();
                                                // Cursor/Claude default through OpenRouter base (blank = server default)
                                                next.base_url = if id == "microsoft_copilot" {
                                                    String::new()
                                                } else {
                                                    String::new()
                                                };
                                                form.set(next);
                                                ok_msg.set(None);
                                            },
                                            div { class: "flex items-center justify-between gap-2",
                                                span { class: "text-sm font-medium", "{p.title}" }
                                                span { class: "text-[10px] uppercase tracking-wide text-muted-foreground", "{p.badge}" }
                                            }
                                            p { class: "mt-2 text-xs text-muted-foreground", "{p.summary}" }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    Card {
                        CardContent { class: Some("space-y-4 p-5".into()),
                            div { class: "rounded-lg bg-muted/40 px-3 py-2 text-xs text-muted-foreground",
                                p { class: "font-medium text-foreground", "{meta.title}" }
                                p { class: "mt-1", "{meta.howto}" }
                                p { class: "mt-1", "{meta.reality}" }
                            }

                            if f.provider == "cursor" {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    class: Some("w-full sm:w-auto".into()),
                                    onclick: move |_| {
                                        let mut next = form();
                                        next.provider = "openrouter".into();
                                        next.model = "anthropic/claude-sonnet-4".into();
                                        next.base_url.clear();
                                        form.set(next);
                                        ok_msg.set(Some(
                                            "Switched to OpenRouter — paste an OpenRouter key to use Claude/GPT like in Cursor.".into(),
                                        ));
                                    },
                                    "Use OpenRouter instead (recommended)"
                                }
                            }

                            if f.provider == "claude" {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    class: Some("w-full sm:w-auto".into()),
                                    onclick: move |_| {
                                        let mut next = form();
                                        next.provider = "openrouter".into();
                                        next.model = "anthropic/claude-sonnet-4".into();
                                        next.base_url.clear();
                                        form.set(next);
                                        ok_msg.set(Some(
                                            "Switched to OpenRouter for Claude — paste your OpenRouter key and Save.".into(),
                                        ));
                                    },
                                    "Use Claude via OpenRouter (recommended)"
                                }
                            }

                            if show_endpoint(&f.provider) || f.provider == "microsoft_copilot" {
                                div { class: "space-y-2",
                                    Label { r#for: Some("agent-base".into()),
                                        if f.provider == "microsoft_copilot" {
                                            "Azure OpenAI / Foundry endpoint"
                                        } else {
                                            "API base URL (optional)"
                                        }
                                    }
                                    Input {
                                        id: Some("agent-base".into()),
                                        value: f.base_url.clone(),
                                        placeholder: Some(default_base_hint(&f.provider).into()),
                                        oninput: move |e: FormEvent| {
                                            let mut next = form();
                                            next.base_url = e.value();
                                            form.set(next);
                                        },
                                    }
                                }
                            }

                            div { class: "space-y-2",
                                Label { r#for: Some("agent-model".into()),
                                    if f.provider == "microsoft_copilot" { "Deployment name" } else { "Model" }
                                }
                                Input {
                                    id: Some("agent-model".into()),
                                    value: f.model.clone(),
                                    placeholder: Some(default_model_for(&f.provider).into()),
                                    oninput: move |e: FormEvent| {
                                        let mut next = form();
                                        next.model = e.value();
                                        form.set(next);
                                    },
                                }
                            }

                            if meta.needs_key {
                                div { class: "space-y-2",
                                    Label { r#for: Some("agent-key".into()), "{key_label(&f.provider)}" }
                                    Input {
                                        id: Some("agent-key".into()),
                                        r#type: Some("password".into()),
                                        value: f.api_key.clone(),
                                        placeholder: Some(if f.has_api_key {
                                            "••••••••  (saved — leave blank to keep)".into()
                                        } else {
                                            "Paste key…".into()
                                        }),
                                        autocomplete: Some("off".into()),
                                        oninput: move |e: FormEvent| {
                                            let mut next = form();
                                            next.api_key = e.value();
                                            form.set(next);
                                        },
                                    }
                                }
                            }
                        }
                    }

                    div { class: "flex flex-wrap items-center gap-2",
                        Button {
                            disabled: saving() || testing(),
                            onclick: move |_| {
                                let body = {
                                    let f = form();
                                    let mut v = serde_json::json!({
                                        "provider": f.provider,
                                        "model": f.model,
                                        "baseUrl": f.base_url,
                                    });
                                    if !f.api_key.trim().is_empty() {
                                        v["apiKey"] = serde_json::json!(f.api_key.trim());
                                    }
                                    v
                                };
                                saving.set(true);
                                ok_msg.set(None);
                                err.set(None);
                                spawn(async move {
                                    match crate::api::patch_json("/api/settings/agent", body).await {
                                        Ok(v) => {
                                            let root = v.get("settings").cloned().unwrap_or(v);
                                            let mut next = form();
                                            next.has_api_key = root
                                                .get("hasApiKey")
                                                .and_then(|x| x.as_bool())
                                                .unwrap_or(next.has_api_key);
                                            next.api_key.clear();
                                            if let Some(m) = root.get("model").and_then(|x| x.as_str()) {
                                                next.model = m.to_string();
                                            }
                                            if let Some(b) = root.get("baseUrl").and_then(|x| x.as_str()) {
                                                next.base_url = b.to_string();
                                            }
                                            if let Some(p) = root.get("provider").and_then(|x| x.as_str()) {
                                                next.provider = p.to_string();
                                            }
                                            form.set(next);
                                            ok_msg.set(Some("Saved.".into()));
                                        }
                                        Err(e) => err.set(Some(e)),
                                    }
                                    saving.set(false);
                                });
                            },
                            if saving() { "Saving…" } else { "Save" }
                        }
                        Button {
                            variant: ButtonVariant::Outline,
                            disabled: saving() || testing(),
                            onclick: move |_| {
                                testing.set(true);
                                ok_msg.set(None);
                                err.set(None);
                                spawn(async move {
                                    match crate::api::post_json(
                                        "/api/settings/agent/test",
                                        serde_json::json!({}),
                                    )
                                    .await
                                    {
                                        Ok(v) => {
                                            let msg = v
                                                .get("message")
                                                .and_then(|m| m.as_str())
                                                .unwrap_or("Connection OK");
                                            ok_msg.set(Some(msg.to_string()));
                                        }
                                        Err(e) => err.set(Some(e)),
                                    }
                                    testing.set(false);
                                });
                            },
                            if testing() { "Testing…" } else { "Test connection" }
                        }
                    }
                }
            }
        }
    }
}
