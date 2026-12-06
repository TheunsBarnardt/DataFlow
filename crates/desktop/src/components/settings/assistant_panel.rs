use dioxus::prelude::*;

use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent, Input, Label,
    Select, SelectOption, Toast,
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
    /// What Otto1890 Flow can do today without an org-provided API.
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
            id: "cursor",
            title: "Cursor",
            badge: "CLI",
            summary: "Uses your Cursor subscription via the local Agent CLI (`agent`).",
            howto: "1) Install Agent CLI  2) In a terminal run `agent login` (browser sign-in)  3) Confirm with `agent status`  4) Refresh status here, Load models, Test connection.",
            reality: "Everyday auth is `agent login` on this machine — preferred over a CI API key. Otto1890 Flow then spawns `agent` in ask/print mode against your Cursor plan.",
            needs_key: false,
        },
        ProviderInfo {
            id: "claude",
            title: "Claude",
            badge: "CLI",
            summary: "Uses your Claude Pro/Max subscription via Claude Code (`claude`).",
            howto: "Install Claude Code, sign in with your Claude account (or Sign in below), then pick a model.",
            reality: "Otto1890 Flow spawns `claude -p`. Keep ANTHROPIC_API_KEY unset so usage stays on your plan.",
            needs_key: false,
        },
        ProviderInfo {
            id: "openrouter",
            title: "OpenRouter",
            badge: "Ready",
            summary: "One API key for Claude, GPT, and more — HTTP API path.",
            howto: "Create a key at openrouter.ai and paste it below.",
            reality: "Separate API billing. Use when you prefer keys instead of Cursor/Claude CLI login.",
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
        "cursor" => "auto",
        "claude" => "sonnet",
        "openrouter" => "anthropic/claude-sonnet-4",
        "agnes" => "agnes-2.5-flash",
        "openai" | "openai_compatible" => "gpt-4o-mini",
        _ => "gpt-4o-mini",
    }
}

fn default_base_hint(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
        "openrouter" => "https://openrouter.ai/api/v1",
        "agnes" => "https://apihub.agnes-ai.com/v1",
        "openai" => "https://api.openai.com/v1",
        "openai_compatible" => "https://your-gateway.example/v1",
        _ => "https://api.openai.com/v1",
    }
}

fn is_cli_provider(provider: &str) -> bool {
    matches!(provider, "cursor" | "claude")
}

fn show_endpoint(provider: &str) -> bool {
    matches!(
        provider,
        "microsoft_copilot" | "openai_compatible" | "agnes" | "openai" | "openrouter"
    )
}

fn key_label(provider: &str) -> &'static str {
    match provider {
        "microsoft_copilot" => "Azure OpenAI API key",
        "cursor" => "CURSOR_API_KEY (optional, CI)",
        "claude" => "CLAUDE_CODE_OAUTH_TOKEN (optional, CI)",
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

fn refresh_cli_status(
    provider: String,
    mut cli_status: Signal<Option<serde_json::Value>>,
    mut cli_busy: Signal<bool>,
    mut cli_req_id: Signal<u64>,
    mut err: Signal<Option<String>>,
) {
    if !is_cli_provider(&provider) {
        cli_status.set(None);
        return;
    }
    // Drop prior provider status immediately so Cursor never shows a stale Claude probe (and vice versa).
    cli_status.set(None);
    let req_id = {
        let next = cli_req_id() + 1;
        cli_req_id.set(next);
        next
    };
    cli_busy.set(true);
    spawn(async move {
        let path = format!("/api/settings/agent/cli-status?provider={provider}");
        match crate::api::get_json(&path).await {
            Ok(v) => {
                if cli_req_id() == req_id {
                    let matched = v
                        .get("provider")
                        .and_then(|p| p.as_str())
                        .map(|p| p.eq_ignore_ascii_case(&provider))
                        .unwrap_or(false);
                    if matched {
                        cli_status.set(Some(v));
                        err.set(None);
                    } else {
                        cli_status.set(None);
                        err.set(Some(format!(
                            "CLI status mismatch: requested {provider}, got a different provider."
                        )));
                    }
                }
            }
            Err(e) => {
                if cli_req_id() == req_id {
                    cli_status.set(None);
                    err.set(Some(e));
                }
            }
        }
        if cli_req_id() == req_id {
            cli_busy.set(false);
        }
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
    let mut cli_status = use_signal(|| None::<serde_json::Value>);
    let mut cli_busy = use_signal(|| false);
    let cli_req_id = use_signal(|| 0u64);
    let mut show_cli_token = use_signal(|| false);
    let mut toast = use_signal(|| None::<(String, AlertVariant)>);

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
                    let is_cli = is_cli_provider(&provider);
                    form.set(AgentForm {
                        provider: provider.clone(),
                        model,
                        base_url,
                        api_key: String::new(),
                        has_api_key,
                    });
                    err.set(None);
                    if is_cli {
                        refresh_cli_status(provider, cli_status, cli_busy, cli_req_id, err);
                    } else {
                        cli_status.set(None);
                    }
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
                    "Choose how the workflow Agent talks to AI. Cursor and Claude use your local CLI subscription login. Agnes, OpenAI, OpenRouter, and custom gateways use pasted API keys."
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
                            p { class: "font-medium text-foreground", "CLI subscription vs API keys" }
                            p { class: "text-muted-foreground",
                                "Cursor and Claude run the installed `agent` / `claude` CLI after you sign in — usage comes from those plans. Agnes, OpenAI, OpenRouter, Copilot (Azure), and custom gateways still need an API key."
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
                                                show_cli_token.set(false);
                                                if is_cli_provider(id) {
                                                    refresh_cli_status(
                                                        id.to_string(),
                                                        cli_status,
                                                        cli_busy,
                                                        cli_req_id,
                                                        err,
                                                    );
                                                } else {
                                                    cli_status.set(None);
                                                }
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

                            if is_cli_provider(&f.provider) {
                                div { class: "space-y-3 rounded-lg border border-dashed bg-muted/20 p-3",
                                    if f.provider == "cursor" {
                                        div { class: "space-y-1 rounded-md bg-background/60 px-3 py-2 text-xs text-muted-foreground",
                                            p { class: "font-medium text-foreground", "Setup (everyday)" }
                                            p { "1. Install CLI if needed (Windows: irm 'https://cursor.com/install?win32=true' | iex)." }
                                            p { "2. In PowerShell run: agent login — complete browser sign-in." }
                                            p { "3. Confirm: agent status (should not say Not logged in)." }
                                            p { "4. Click Refresh status → Load models → Test connection." }
                                            p { class: "pt-1", "Prefer terminal `agent login` for everyday use. CI API key is optional (Advanced below)." }
                                        }
                                    }
                                    div { class: "flex flex-wrap items-center justify-between gap-2",
                                        p { class: "text-sm font-medium", "CLI status" }
                                        div { class: "flex flex-wrap gap-2",
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                class: Some("h-8 px-3 text-xs".into()),
                                                disabled: cli_busy(),
                                                onclick: move |_| {
                                                    refresh_cli_status(
                                                        form().provider.clone(),
                                                        cli_status,
                                                        cli_busy,
                                                        cli_req_id,
                                                        err,
                                                    );
                                                },
                                                if cli_busy() { "Checking…" } else { "Refresh status" }
                                            }
                                            Button {
                                                variant: ButtonVariant::Secondary,
                                                class: Some("h-8 px-3 text-xs".into()),
                                                disabled: cli_busy(),
                                                onclick: move |_| {
                                                    let provider = form().provider.clone();
                                                    cli_busy.set(true);
                                                    ok_msg.set(None);
                                                    err.set(None);
                                                    spawn(async move {
                                                        match crate::api::post_json(
                                                            "/api/settings/agent/cli-login",
                                                            serde_json::json!({ "provider": provider }),
                                                        )
                                                        .await
                                                        {
                                                            Ok(v) => {
                                                                let msg = v
                                                                    .get("message")
                                                                    .and_then(|m| m.as_str())
                                                                    .unwrap_or("Login started.");
                                                                ok_msg.set(Some(msg.to_string()));
                                                            }
                                                            Err(e) => err.set(Some(e)),
                                                        }
                                                        cli_busy.set(false);
                                                        refresh_cli_status(
                                                            form().provider.clone(),
                                                            cli_status,
                                                            cli_busy,
                                                            cli_req_id,
                                                            err,
                                                        );
                                                    });
                                                },
                                                if f.provider == "cursor" { "Sign in (agent login)" } else { "Sign in" }
                                            }
                                        }
                                    }
                                    {
                                        // Ignore stale probes from the other CLI provider.
                                        let matched_status = cli_status().and_then(|st| {
                                            let p = st
                                                .get("provider")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("");
                                            if p.eq_ignore_ascii_case(&f.provider) {
                                                Some(st)
                                            } else {
                                                None
                                            }
                                        });
                                        if let Some(st) = matched_status {
                                            let installed = st
                                                .get("installed")
                                                .and_then(|x| x.as_bool())
                                                .unwrap_or(false);
                                            let authenticated = st
                                                .get("authenticated")
                                                .and_then(|x| x.as_bool())
                                                .unwrap_or(false);
                                            let binary = st
                                                .get("binary")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("?");
                                            let version = st
                                                .get("version")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("");
                                            let detail = st
                                                .get("detail")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("");
                                            let hint = st
                                                .get("installHint")
                                                .and_then(|x| x.as_str())
                                                .unwrap_or("");
                                            rsx! {
                                                p { class: "text-xs text-muted-foreground",
                                                    if installed {
                                                        if version.is_empty() {
                                                            "Binary: {binary} — "
                                                        } else {
                                                            "Binary: {binary} ({version}) — "
                                                        }
                                                    } else {
                                                        "Not installed — "
                                                    }
                                                    if authenticated {
                                                        "signed in"
                                                    } else if installed {
                                                        "not signed in"
                                                    } else {
                                                        "install required"
                                                    }
                                                }
                                                p { class: "text-xs text-muted-foreground", "{detail}" }
                                                if !authenticated {
                                                    p { class: "text-xs text-muted-foreground", "{hint}" }
                                                }
                                            }
                                        } else if cli_busy() {
                                            rsx! {
                                                p { class: "text-xs text-muted-foreground", "Checking CLI…" }
                                            }
                                        } else {
                                            rsx! {
                                                p { class: "text-xs text-muted-foreground",
                                                    "Click Refresh status to detect the local CLI."
                                                }
                                            }
                                        }
                                    }
                                    Button {
                                        variant: ButtonVariant::Outline,
                                        class: Some("h-8 px-3 text-xs".into()),
                                        onclick: move |_| {
                                            show_cli_token.set(!show_cli_token());
                                        },
                                        if show_cli_token() {
                                            "Hide CI token field"
                                        } else {
                                            "Advanced: CI token (optional)"
                                        }
                                    }
                                    if show_cli_token() {
                                        div { class: "space-y-2",
                                            Label { r#for: Some("agent-cli-token".into()),
                                                "{key_label(&f.provider)}"
                                            }
                                            Input {
                                                id: Some("agent-cli-token".into()),
                                                r#type: Some("password".into()),
                                                value: f.api_key.clone(),
                                                placeholder: Some(if f.has_api_key {
                                                    "••••••••  (saved — leave blank to keep)".into()
                                                } else {
                                                    "Optional — only for CI / headless".into()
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
                                                        "Saved CI token.".into(),
                                                    );
                                                },
                                            }
                                            p { class: "text-xs text-muted-foreground",
                                                "Everyday: run `agent login` (or Sign in above). Save a CURSOR_API_KEY only for CI / headless."
                                            }
                                        }
                                    }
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
                                        if f.provider == "cursor" {
                                            "After `agent login` + `agent status` OK, Refresh status, then Load models. Choosing a model saves it to Assistant setup."
                                        } else if is_cli_provider(&f.provider) {
                                            "Sign in to the CLI, then Load models. Choosing a model saves it to Assistant setup."
                                        } else {
                                            "Paste your key, then Load models. Choosing a model saves it to Assistant setup. Use Save for the API key / endpoint."
                                        }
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

                            div { class: "flex flex-wrap items-center gap-2 pt-1",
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
                                                    toast.set(Some((msg.to_string(), AlertVariant::Success)));
                                                }
                                                Err(e) => {
                                                    toast.set(Some((e.clone(), AlertVariant::Destructive)));
                                                    err.set(Some(e));
                                                }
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
