use dioxus::prelude::*;

use super::principal_properties::PropertiesActions;
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent,
    ConfirmDeleteDialog, Empty, EmptyDescription, Input, Label,
};

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

#[component]
pub fn CompaniesPanel() -> Element {
    let mut companies = use_signal(Vec::<serde_json::Value>::new);
    let mut loading = use_signal(|| true);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut confirm_delete = use_signal(|| None::<(String, String)>);

    let mut editor_open = use_signal(|| false);
    let mut editing_id = use_signal(|| None::<String>);
    let mut name = use_signal(String::new);
    let mut external_ref = use_signal(String::new);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            match crate::api::get_json("/api/companies").await {
                Ok(v) => {
                    companies.set(
                        v.get("companies")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default(),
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

    let open_create = move |_| {
        editing_id.set(None);
        name.set(String::new());
        external_ref.set(String::new());
        editor_open.set(true);
    };

    let save = move |_| {
        let n = name().trim().to_string();
        if n.is_empty() {
            err.set(Some("Enter a company name".into()));
            return;
        }
        busy.set(true);
        let ext = external_ref();
        let edit = editing_id();
        spawn(async move {
            let result = if let Some(cid) = edit {
                let mut body = serde_json::json!({ "name": n });
                body["externalRef"] = serde_json::json!(ext.trim());
                crate::api::patch_json(&format!("/api/companies/{cid}"), body).await
            } else {
                let mut body = serde_json::json!({ "name": n });
                if !ext.trim().is_empty() {
                    body["externalRef"] = serde_json::json!(ext.trim());
                }
                crate::api::post_json("/api/companies", body).await
            };
            match result {
                Ok(_) => {
                    editor_open.set(false);
                    editing_id.set(None);
                    name.set(String::new());
                    external_ref.set(String::new());
                    err.set(None);
                    if let Ok(v) = crate::api::get_json("/api/companies").await {
                        companies.set(
                            v.get("companies")
                                .and_then(|x| x.as_array())
                                .cloned()
                                .unwrap_or_default(),
                        );
                    }
                }
                Err(e) => err.set(Some(e)),
            }
            busy.set(false);
        });
    };

    let creating = editing_id().is_none();

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "flex items-start justify-between gap-4 border-b px-8 py-5",
                div {
                    h1 { class: "text-[1.75rem] font-normal leading-[1.25] tracking-normal",
                        "Companies"
                    }
                    p { class: "mt-1 text-sm text-muted-foreground",
                        "Tenants that scope users, API keys, and access. External ref can map to a CRM company id when needed."
                    }
                }
                Button { onclick: open_create, "New company" }
            }

            if let Some(message) = err() {
                Alert {
                    variant: AlertVariant::Destructive,
                    class: Some("mx-6 mt-2".into()),
                    AlertDescription { class: Some("text-destructive".into()), "{message}" }
                }
            }

            if editor_open() {
                {
                    let dialog_title = if creating {
                        "Company properties — New".to_string()
                    } else {
                        format!("Company properties — {}", name())
                    };
                    rsx! {
                        div { class: "fixed inset-0 z-[200]", "data-company-properties": "1",
                            button {
                                r#type: "button",
                                class: "absolute inset-0 bg-black/45",
                                "aria-label": "Close company properties",
                                onclick: move |_| editor_open.set(false),
                            }
                            aside {
                                role: "dialog",
                                "aria-modal": "true",
                                "aria-label": "{dialog_title}",
                                class: "absolute inset-4 flex flex-col overflow-hidden rounded-xl border bg-background shadow-2xl sm:inset-5 md:inset-x-[20%] md:inset-y-16 lg:inset-x-[28%]",
                                onclick: move |e| e.stop_propagation(),
                                div { class: "shrink-0 border-b px-4 py-3 text-sm font-medium",
                                    "{dialog_title}"
                                }
                                div { class: "min-h-0 flex-1 space-y-3 overflow-auto p-4",
                                    div { class: "flex flex-col gap-1.5",
                                        Label { class: Some("text-xs text-muted-foreground".into()), "Name" }
                                        Input {
                                            value: name(),
                                            placeholder: Some("Acme Advisors".into()),
                                            oninput: move |e: FormEvent| name.set(e.value()),
                                        }
                                    }
                                    div { class: "flex flex-col gap-1.5",
                                        Label { class: Some("text-xs text-muted-foreground".into()), "External ref (optional)" }
                                        Input {
                                            value: external_ref(),
                                            placeholder: Some("dynamics-account-guid".into()),
                                            oninput: move |e: FormEvent| external_ref.set(e.value()),
                                        }
                                    }
                                    p { class: "text-xs text-muted-foreground",
                                        "Companies scope users and API clients. External ref can map to a CRM account id."
                                    }
                                }
                                PropertiesActions {
                                    busy: busy(),
                                    on_save: save,
                                    on_cancel: move |_| editor_open.set(false),
                                }
                            }
                        }
                    }
                }
            }

            div { class: "min-h-0 flex-1 space-y-2 overflow-auto p-6",
                if loading() {
                    p { class: "text-sm text-muted-foreground", "Loading…" }
                } else if companies().is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No companies yet." }
                    }
                } else {
                    for c in companies() {
                        {
                            let id = json_str(&c, "id");
                            let cname = json_str(&c, "name");
                            let ext = json_str(&c, "externalRef");
                            let status = json_str(&c, "status");
                            let id_edit = id.clone();
                            let name_edit = cname.clone();
                            let ext_edit = ext.clone();
                            let id_del = id.clone();
                            let name_del = cname.clone();
                            rsx! {
                                Card { class: Some("p-0".into()),
                                    CardContent { class: Some("flex flex-wrap items-center justify-between gap-3 px-4 py-3".into()),
                                        div { class: "min-w-0",
                                            div { class: "font-medium", "{cname}" }
                                            div { class: "text-xs text-muted-foreground",
                                                "{id}"
                                                if !ext.is_empty() { " · ref {ext}" }
                                                if !status.is_empty() { " · {status}" }
                                            }
                                        }
                                        div { class: "flex gap-2",
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                class: Some("h-8 text-xs".into()),
                                                onclick: move |_| {
                                                    editing_id.set(Some(id_edit.clone()));
                                                    name.set(name_edit.clone());
                                                    external_ref.set(ext_edit.clone());
                                                    editor_open.set(true);
                                                },
                                                "Properties"
                                            }
                                            Button {
                                                variant: ButtonVariant::Ghost,
                                                class: Some("h-8 text-xs text-destructive".into()),
                                                onclick: move |_| {
                                                    confirm_delete.set(Some((id_del.clone(), name_del.clone())));
                                                },
                                                "Delete"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some((id, label)) = confirm_delete() {
                ConfirmDeleteDialog {
                    title: "Delete company?".to_string(),
                    description: format!("Delete {label}? This cannot be undone."),
                    on_cancel: move |_| confirm_delete.set(None),
                    on_confirm: move |_| {
                        let id = id.clone();
                        spawn(async move {
                            let _ = crate::api::delete_json(&format!("/api/companies/{id}")).await;
                            confirm_delete.set(None);
                            if let Ok(v) = crate::api::get_json("/api/companies").await {
                                companies.set(
                                    v.get("companies")
                                        .and_then(|x| x.as_array())
                                        .cloned()
                                        .unwrap_or_default(),
                                );
                            }
                        });
                    },
                }
            }
        }
    }
}
