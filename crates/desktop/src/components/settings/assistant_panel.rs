use dioxus::prelude::*;

use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent, Input, Label,
    Select, SelectOption,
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

fn providers() -> [ProviderInfo; 7] {
    [
        ProviderInfo {
            id: "agnes",
            title: "Agnes AI",
            badge: "Ready",
            summary: "Agnes Platform models (Flash / Pro) via OpenAI-compatible API.",
            howto: "Create an API key in the Agnes AI developer console and paste it below.",
            reality: "Uses https://apihub.agnes-ai.com/v1 — billed against your Agnes account / plan.",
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
        ProviderInfo {
            id: "openai",
            title: "OpenAI",
            badge: "Ready",
            summary: "Official OpenAI API (GPT-4o, GPT-4o-mini, …).",
            howto: "Create a key at platform.openai.com and paste it below.",
            reality: "Direct OpenAI billing — not your ChatGPT Plus subscription.",
            needs_key: true,
        },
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
            howto: "Claude Desktop / claude.ai is not an API. Use OpenRouter (or Agnes) with a Claude-class model, or an Anthropic-compatible gateway.",
            reality: "Easiest today: OpenRouter + anthropic/claude-sonnet-4, or Agnes with your Agnes key.",
            needs_key: true,
        },
        ProviderInfo {
            id: "cursor",
            title: "Cursor",
            badge: "App only",
            summary: "Same models you use in Cursor — but Cursor does not expose them to other apps.",
            howto: "There is no Cursor API key for BotFlow. Use OpenRouter, Agnes, or OpenAI with the model you use in Cursor.",
            reality: "Selecting Cursor switches you to OpenRouter-style setup so you can match Cursor’s models.",
            needs_key: true,
        },
        ProviderInfo {
            id: "openai_compatible",
            title: "Custom (OpenAI-compatible)",
            badge: "Gateway",
            summary: "Any OpenAI-compatible endpoint (company gateway, LiteLLM, local proxy, …).",
            howto: "Paste the base URL (…/v1) and API key from your gateway.",
            reality: "Works for anything that speaks /v1/chat/completions with a Bearer key.",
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
    providers()[0]
}

fn default_model_for(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "gpt-4o",
        "claude" | "cursor" | "openrouter" => "anthropic/claude-sonnet-4",
        "agnes" => "agnes-2.5-flash",
        "openai" | "openai_compatible" => "gpt-4o-mini",
        _ => "gpt-4o-mini",
    }
}

fn default_base_hint(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
        "claude" | "cursor" | "openrouter" => "https://openrouter.ai/api/v1",
        "agnes" => "https://apihub.agnes-ai.com/v1",
        "openai" => "https://api.openai.com/v1",
        "openai_compatible" => "https://your-gateway.example/v1",
        _ => "https://api.openai.com/v1",
    }
}

fn show_endpoint(provider: &str) -> bool {
    matches!(
        provider,
        "microsoft_copilot"
            | "openai_compatible"
            | "claude"
            | "cursor"
            | "agnes"
            | "openai"
            | "openrouter"
    )
}

fn key_label(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "Azure OpenAI API key",
        "claude" => "Anthropic or OpenRouter API key",
        "cursor" => "OpenRouter (or gateway) API key",
        "agnes" => "Agnes AI API key",
        "openrouter" => "OpenRouter API key",
        "openai" => "OpenAI API key",
        "openai_compatible" => "Gateway API key",
        _ => "API key",
    }
}

fn supports_model_list(provider: &str) -> bool {
    provider != "microsoft_copilot"
}

fn apply_saved_settings(form: &mut AgentForm, root: &serde_json::Value) {
    form.has_api_key = root
        .get("hasApiKey")
        .and_then(|x| x.as_bool())
        .unwrap_or(form.has_api_key);
    form.api_key.clear();
    if let Some(m) = root.get("model").and_then(|x| x.as_str()) {
        form.model = m.to_string();
    }
    if let Some(b) = root.get("baseUrl").and_then(|x| x.as_str()) {
        form.base_url = b.to_string();
    }
    if let Some(p) = root.get("provider").and_then(|x| x.as_str()) {
        form.provider = p.to_string();
    }
}

/// Persist current Assistant form to `/api/settings/agent` (provider, model, base URL, optional key).
fn persist_agent_settings(
    mut form: Signal<AgentForm>,
    mut saving: Signal<bool>,
    mut err: Signal<Option<String>>,
    mut ok_msg: Signal<Option<String>>,
    success_msg: String,
) {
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
                apply_saved_settings(&mut next, &root);
                form.set(next);
                ok_msg.set(Some(success_msg));
            }
            Err(e) => err.set(Some(e)),
        }
        saving.set(false);
    });
}

#[component]
pub fn AssistantPanel() -> Element {
    let mut form = use_signal(AgentForm::default);
    let mut loading = use_signal(|| true);
    let saving = use_signal(|| false);
    let mut testing = use_signal(|| false);
    let mut loading_models = use_signal(|| false);
    let mut available_models = use_signal(Vec::<String>::new);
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
                    "Choose an API-backed provider for the workflow Agent. Agnes AI, OpenAI, and OpenRouter work with a pasted key. Copilot / Claude / Cursor apps still need an API path underneath."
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
                                "BotFlow uses API keys only. If you have an Agnes AI subscription, create a Platform API key and pick Agnes AI below. Copilot / Claude / Cursor apps do not supply a BotFlow key — use Azure, OpenRouter, Agnes, or OpenAI instead."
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
                                                if form().provider == id {
                                                    return;
                                                }
                                                let mut next = form();
                                                next.provider = id.to_string();
                                                next.model = default_model_for(id).into();
                                                // Blank base = server uses provider default (Agnes/OpenAI/OpenRouter/…).
                                                next.base_url = String::new();
                                                form.set(next);
                                                available_models.set(Vec::new());
                                                persist_agent_settings(
                                                    form,
                                                    saving,
                                                    err,
                                                    ok_msg,
                                                    format!("Saved provider: {}", info_for(id).title),
                                                );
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
                                        available_models.set(Vec::new());
                                        persist_agent_settings(
                                            form,
                                            saving,
                                            err,
                                            ok_msg,
                                            "Saved OpenRouter — paste an OpenRouter key and Save.".into(),
                                        );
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
                                        available_models.set(Vec::new());
                                        persist_agent_settings(
                                            form,
                                            saving,
                                            err,
                                            ok_msg,
                                            "Saved OpenRouter for Claude — paste your key and Save.".into(),
                                        );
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
                                        onblur: move |_| {
                                            persist_agent_settings(
                                                form,
                                                saving,
                                                err,
                                                ok_msg,
                                                "Saved endpoint.".into(),
                                            );
                                        },
                                    }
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
                                        onblur: move |_| {
                                            if form().api_key.trim().is_empty() {
                                                return;
                                            }
                                            persist_agent_settings(
                                                form,
                                                saving,
                                                err,
                                                ok_msg,
                                                "Saved API key.".into(),
                                            );
                                        },
                                    }
                                }
                            }

                            div { class: "space-y-2",
                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                    Label {
                                        r#for: Some(if supports_model_list(&f.provider) {
                                            "agent-model-pick".into()
                                        } else {
                                            "agent-model".into()
                                        }),
                                        if f.provider == "microsoft_copilot" { "Deployment name" } else { "Model" }
                                    }
                                    if supports_model_list(&f.provider) {
                                        Button {
                                            variant: ButtonVariant::Outline,
                                            class: Some("h-8 px-3 text-xs".into()),
                                            disabled: loading_models() || saving() || testing(),
                                            onclick: move |_| {
                                                let body = {
                                                    let f = form();
                                                    let mut v = serde_json::json!({
                                                        "provider": f.provider,
                                                        "baseUrl": f.base_url,
                                                    });
                                                    if !f.api_key.trim().is_empty() {
                                                        v["apiKey"] = serde_json::json!(f.api_key.trim());
                                                    }
                                                    v
                                                };
                                                loading_models.set(true);
                                                ok_msg.set(None);
                                                err.set(None);
                                                spawn(async move {
                                                    match crate::api::post_json(
                                                        "/api/settings/agent/models",
                                                        body,
                                                    )
                                                    .await
                                                    {
                                                        Ok(v) => {
                                                            let list = v
                                                                .get("models")
                                                                .and_then(|m| m.as_array())
                                                                .map(|arr| {
                                                                    arr.iter()
                                                                        .filter_map(|x| {
                                                                            x.as_str().map(|s| s.to_string())
                                                                        })
                                                                        .collect::<Vec<_>>()
                                                                })
                                                                .unwrap_or_default();
                                                            let count = list.len();
                                                            available_models.set(list);
                                                            if count == 0 {
                                                                err.set(Some(
                                                                    "No models returned. Check base URL and key."
                                                                        .into(),
                                                                ));
                                                            } else {
                                                                ok_msg.set(Some(format!(
                                                                    "Loaded {count} models."
                                                                )));
                                                            }
                                                        }
                                                        Err(e) => err.set(Some(e)),
                                                    }
                                                    loading_models.set(false);
                                                });
                                            },
                                            if loading_models() { "Loading models…" } else { "Load models" }
                                        }
                                    }
                                }
                                if supports_model_list(&f.provider) {
                                    {
                                        let mut models = available_models();
                                        let current = f.model.clone();
                                        if !current.is_empty()
                                            && !models.iter().any(|m| m == &current)
                                        {
                                            models.insert(0, current.clone());
                                        }
                                        if models.is_empty() {
                                            models.push(default_model_for(&f.provider).to_string());
                                        }
                                        let select_key =
                                            format!("{}:{}:{}", current, models.len(), available_models().len());
                                        rsx! {
                                            Select {
                                                id: Some("agent-model-pick".into()),
                                                key: "{select_key}",
                                                value: f.model.clone(),
                                                onchange: move |e: FormEvent| {
                                                    let chosen = e.value();
                                                    if chosen.trim().is_empty() {
                                                        return;
                                                    }
                                                    let mut next = form();
                                                    next.model = chosen.clone();
                                                    form.set(next);
                                                    persist_agent_settings(
                                                        form,
                                                        saving,
                                                        err,
                                                        ok_msg,
                                                        format!("Saved model: {chosen}"),
                                                    );
                                                },
                                                SelectOption {
                                                    value: String::new(),
                                                    selected: f.model.is_empty(),
                                                    disabled: true,
                                                    "Select a model…"
                                                }
                                                for m in models {
                                                    SelectOption {
                                                        key: "{m}",
                                                        value: m.clone(),
                                                        selected: f.model == m,
                                                        "{m}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    p { class: "text-xs text-muted-foreground",
                                        "Paste your key, then Load models. Choosing a model saves it to Assistant setup. Use Save for the API key / endpoint."
                                    }
                                } else {
                                    Input {
                                        id: Some("agent-model".into()),
                                        value: f.model.clone(),
                                        placeholder: Some(default_model_for(&f.provider).into()),
                                        oninput: move |e: FormEvent| {
                                            let mut next = form();
                                            next.model = e.value();
                                            form.set(next);
                                        },
                                        onblur: move |_| {
                                            let model = form().model.trim().to_string();
                                            if model.is_empty() {
                                                return;
                                            }
                                            persist_agent_settings(
                                                form,
                                                saving,
                                                err,
                                                ok_msg,
                                                format!("Saved model: {model}"),
                                            );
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
                                persist_agent_settings(
                                    form,
                                    saving,
                                    err,
                                    ok_msg,
                                    "Saved.".into(),
                                );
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
