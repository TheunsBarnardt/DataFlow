use dioxus::prelude::*;

use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonSize, ButtonVariant, Card, CardContent,
    ConfirmDeleteDialog, Empty, EmptyDescription, Label, Switch, Textarea,
};

#[derive(Clone, PartialEq)]
struct PrefRow {
    id: String,
    text: String,
}

fn parse_prefs(v: &serde_json::Value) -> Vec<PrefRow> {
    v.get("preferences")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let id = p
                .get("id")
                .and_then(|x| x.as_str())
                .or_else(|| p.get("_id").and_then(|x| x.as_str()))?
                .to_string();
            let text = p.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
            Some(PrefRow { id, text })
        })
        .collect()
}

#[component]
pub fn ContextPanel() -> Element {
    let mut enabled = use_signal(|| false);
    let mut prefs = use_signal(Vec::<PrefRow>::new);
    let mut loading = use_signal(|| true);
    let mut busy = use_signal(|| false);
    let mut err = use_signal(|| None::<String>);
    let mut ok_msg = use_signal(|| None::<String>);
    let mut draft = use_signal(String::new);
    let mut editing_id = use_signal(|| None::<String>);
    let mut confirm_delete = use_signal(|| None::<(String, String)>);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            match crate::api::get_json("/api/settings/context").await {
                Ok(v) => {
                    let root = v.get("settings").cloned().unwrap_or(v);
                    enabled.set(
                        root.get("enabled")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                    );
                    prefs.set(parse_prefs(&root));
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

    let count = prefs().len();

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "border-b px-8 py-5",
                h1 { class: "text-[1.75rem] font-normal leading-[1.25]", "Context" }
                p { class: "mt-1 text-sm leading-[1.35] text-muted-foreground",
                    "Shared preferences that the Assistant and MCP clients apply when working in this instance."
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
                    CardContent { class: Some("space-y-3 p-5".into()),
                        div { class: "flex items-start justify-between gap-4",
                            div { class: "min-w-0 flex-1",
                                div { class: "text-sm font-medium", "Preferences" }
                                p { class: "mt-1 text-xs text-muted-foreground",
                                    "Short standing instructions such as “Name nodes in English”. Injected into the Agent system prompt and exposed to MCP as get_user_preferences when enabled."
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
                                        match crate::api::patch_json("/api/settings/context", body).await {
                                            Ok(v) => {
                                                let root = v.get("settings").cloned().unwrap_or(v);
                                                enabled.set(
                                                    root.get("enabled")
                                                        .and_then(|x| x.as_bool())
                                                        .unwrap_or(next),
                                                );
                                                prefs.set(parse_prefs(&root));
                                                err.set(None);
                                                ok_msg.set(Some(if next {
                                                    "Preferences enabled for Assistant and MCP.".into()
                                                } else {
                                                    "Preferences disabled (saved prefs kept).".into()
                                                }));
                                            }
                                            Err(e) => err.set(Some(e)),
                                        }
                                        busy.set(false);
                                    });
                                },
                            }
                        }
                    }
                }

                Card {
                    CardContent { class: Some("space-y-4 p-5".into()),
                        div { class: "flex items-baseline justify-between gap-3",
                            div {
                                Label { class: Some("text-sm font-medium".into()),
                                    if editing_id().is_some() { "Edit preference" } else { "Add preference" }
                                }
                                p { class: "mt-0.5 text-xs text-muted-foreground",
                                    "{count} saved · up to 50 · 2000 characters each"
                                }
                            }
                        }

                        Textarea {
                            value: draft(),
                            rows: 3,
                            placeholder: Some("e.g. Always add an error workflow".into()),
                            disabled: busy(),
                            oninput: move |e: FormEvent| draft.set(e.value()),
                        }

                        div { class: "flex flex-wrap gap-2",
                            Button {
                                size: ButtonSize::Sm,
                                disabled: busy() || draft().trim().is_empty(),
                                onclick: move |_| {
                                    let text = draft().trim().to_string();
                                    if text.is_empty() {
                                        return;
                                    }
                                    busy.set(true);
                                    ok_msg.set(None);
                                    let edit = editing_id();
                                    spawn(async move {
                                        let result = if let Some(id) = edit {
                                            let path = format!("/api/settings/context/preferences/{id}");
                                            crate::api::patch_json(
                                                &path,
                                                serde_json::json!({ "text": text }),
                                            )
                                            .await
                                        } else {
                                            crate::api::post_json(
                                                "/api/settings/context/preferences",
                                                serde_json::json!({ "text": text }),
                                            )
                                            .await
                                        };
                                        match result {
                                            Ok(_) => {
                                                draft.set(String::new());
                                                editing_id.set(None);
                                                err.set(None);
                                                ok_msg.set(Some("Preference saved.".into()));
                                                match crate::api::get_json("/api/settings/context").await {
                                                    Ok(v) => {
                                                        let root = v.get("settings").cloned().unwrap_or(v);
                                                        prefs.set(parse_prefs(&root));
                                                        enabled.set(
                                                            root.get("enabled")
                                                                .and_then(|x| x.as_bool())
                                                                .unwrap_or(enabled()),
                                                        );
                                                    }
                                                    Err(e) => err.set(Some(e)),
                                                }
                                            }
                                            Err(e) => err.set(Some(e)),
                                        }
                                        busy.set(false);
                                    });
                                },
                                if editing_id().is_some() { "Update" } else { "Add" }
                            }
                            if editing_id().is_some() {
                                Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Sm,
                                    disabled: busy(),
                                    onclick: move |_| {
                                        editing_id.set(None);
                                        draft.set(String::new());
                                    },
                                    "Cancel"
                                }
                            }
                        }

                        if loading() {
                            p { class: "text-sm text-muted-foreground", "Loading…" }
                        } else if prefs().is_empty() {
                            Empty {
                                EmptyDescription {
                                    "No preferences yet. Add standing instructions for the Assistant and MCP clients."
                                }
                            }
                        } else {
                            div { class: "divide-y rounded-md border",
                                for p in prefs() {
                                    {
                                        let id = p.id.clone();
                                        let text = p.text.clone();
                                        rsx! {
                                            div { class: "flex items-start justify-between gap-3 px-4 py-3",
                                                p { class: "min-w-0 flex-1 whitespace-pre-wrap text-sm leading-relaxed",
                                                    "{text}"
                                                }
                                                div { class: "flex shrink-0 gap-1",
                                                    Button {
                                                        variant: ButtonVariant::Ghost,
                                                        size: ButtonSize::Sm,
                                                        disabled: busy(),
                                                        onclick: {
                                                            let id = id.clone();
                                                            let text = text.clone();
                                                            move |_| {
                                                                editing_id.set(Some(id.clone()));
                                                                draft.set(text.clone());
                                                                ok_msg.set(None);
                                                            }
                                                        },
                                                        "Edit"
                                                    }
                                                    Button {
                                                        variant: ButtonVariant::Ghost,
                                                        size: ButtonSize::Sm,
                                                        disabled: busy(),
                                                        onclick: {
                                                            let id = id.clone();
                                                            let text = text.clone();
                                                            move |_| {
                                                                let label: String = text.chars().take(48).collect();
                                                                confirm_delete.set(Some((id.clone(), label)));
                                                            }
                                                        },
                                                        "Delete"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !enabled() {
                                p { class: "text-xs text-muted-foreground",
                                    "Preferences are saved but not applied until the switch above is on."
                                }
                            }
                        }
                    }
                }
            }

            if let Some((id, label)) = confirm_delete() {
                ConfirmDeleteDialog {
                    title: "Delete preference?".to_string(),
                    description: format!("Remove “{label}”? Assistant and MCP will stop using it."),
                    busy: busy(),
                    on_cancel: move |_| confirm_delete.set(None),
                    on_confirm: move |_| {
                        let id = id.clone();
                        confirm_delete.set(None);
                        busy.set(true);
                        spawn(async move {
                            let path = format!("/api/settings/context/preferences/{id}");
                            match crate::api::delete_json(&path).await {
                                Ok(_) => {
                                    prefs.with_mut(|list| list.retain(|p| p.id != id));
                                    if editing_id().as_deref() == Some(id.as_str()) {
                                        editing_id.set(None);
                                        draft.set(String::new());
                                    }
                                    err.set(None);
                                    ok_msg.set(Some("Preference deleted.".into()));
                                }
                                Err(e) => err.set(Some(e)),
                            }
                            busy.set(false);
                        });
                    },
                }
            }
        }
    }
}
