use dioxus::prelude::*;

use super::principal_properties::PropertiesActions;
use crate::components::icons::Search;
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent, Checkbox,
    ConfirmDeleteDialog, Empty, EmptyDescription, Input, Label,
};

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn perm_ids(v: &serde_json::Value) -> Vec<String> {
    v.get("permissions")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

#[component]
pub fn RolesPanel() -> Element {
    let mut roles = use_signal(Vec::<serde_json::Value>::new);
    let mut catalog = use_signal(Vec::<serde_json::Value>::new);
    let mut loading = use_signal(|| true);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut confirm_delete = use_signal(|| None::<(String, String)>);
    let mut query = use_signal(String::new);

    let mut editor_open = use_signal(|| false);
    let mut editing_id = use_signal(|| None::<String>);
    let mut role_id = use_signal(String::new);
    let mut role_name = use_signal(String::new);
    let mut role_desc = use_signal(String::new);
    let mut selected_perms = use_signal(Vec::<String>::new);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            let roles_res = crate::api::get_json("/api/roles").await;
            let perms_res = crate::api::get_json("/api/permissions").await;
            match roles_res {
                Ok(v) => {
                    roles.set(
                        v.get("roles")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default(),
                    );
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            if let Ok(v) = perms_res {
                catalog.set(
                    v.get("permissions")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            loading.set(false);
        });
    };

    use_effect(move || {
        reload();
    });

    let open_create = move |_| {
        editing_id.set(None);
        role_id.set(String::new());
        role_name.set(String::new());
        role_desc.set(String::new());
        selected_perms.set(Vec::new());
        editor_open.set(true);
    };

    let save = move |_| {
        let id = role_id().trim().to_string();
        let name = role_name().trim().to_string();
        if id.is_empty() || name.is_empty() {
            err.set(Some("Role id and name required".into()));
            return;
        }
        busy.set(true);
        let desc = role_desc();
        let perms = selected_perms();
        let edit = editing_id();
        spawn(async move {
            let result = if let Some(rid) = edit {
                crate::api::patch_json(
                    &format!("/api/roles/{rid}"),
                    serde_json::json!({
                        "name": name,
                        "description": desc,
                        "permissions": perms,
                    }),
                )
                .await
            } else {
                crate::api::post_json(
                    "/api/roles",
                    serde_json::json!({
                        "id": id,
                        "name": name,
                        "description": desc,
                        "permissions": perms,
                    }),
                )
                .await
            };
            match result {
                Ok(_) => {
                    editor_open.set(false);
                    editing_id.set(None);
                    role_id.set(String::new());
                    role_name.set(String::new());
                    role_desc.set(String::new());
                    selected_perms.set(Vec::new());
                    if let Ok(v) = crate::api::get_json("/api/roles").await {
                        roles.set(
                            v.get("roles")
                                .and_then(|x| x.as_array())
                                .cloned()
                                .unwrap_or_default(),
                        );
                    }
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            busy.set(false);
        });
    };

    let creating = editing_id().is_none();
    let q = query().trim().to_lowercase();
    let filtered_roles: Vec<serde_json::Value> = roles()
        .into_iter()
        .filter(|r| {
            if q.is_empty() {
                return true;
            }
            let hay = [
                json_str(r, "id"),
                json_str(r, "name"),
                json_str(r, "description"),
                perm_ids(r).join(" "),
            ]
            .join(" ")
            .to_lowercase();
            hay.contains(&q)
        })
        .collect();

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "flex flex-wrap items-start justify-between gap-4 border-b px-8 py-5",
                div {
                    h1 { class: "text-[1.75rem] font-normal leading-[1.25] tracking-normal",
                        "Instance Roles"
                    }
                    p { class: "mt-1 text-sm text-muted-foreground",
                        "Studio-wide permissions (like SQL Server roles). API project access is configured per user or API client under Mapping."
                    }
                }
                div { class: "flex items-center gap-2",
                    div { class: "relative",
                        Search { class: Some("pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-muted-foreground".into()) }
                        Input {
                            class: Some("w-56 pl-8".into()),
                            placeholder: Some("Search roles…".into()),
                            value: query(),
                            oninput: move |e: FormEvent| query.set(e.value()),
                        }
                    }
                    Button { onclick: open_create, "New role" }
                }
            }

            if !editor_open() {
                if let Some(message) = err() {
                    Alert {
                        variant: AlertVariant::Destructive,
                        class: Some("mx-6 mt-2".into()),
                        AlertDescription { class: Some("text-destructive".into()), "{message}" }
                    }
                }
            }

            if editor_open() {
                {
                    let dialog_title = if creating {
                        "Role properties — New".to_string()
                    } else {
                        format!("Role properties — {}", role_id())
                    };
                    rsx! {
                        div { class: "fixed inset-0 z-[200]", "data-role-properties": "1",
                            button {
                                r#type: "button",
                                class: "absolute inset-0 bg-black/45",
                                "aria-label": "Close role properties",
                                onclick: move |_| {
                                    editor_open.set(false);
                                    err.set(None);
                                },
                            }
                            aside {
                                role: "dialog",
                                "aria-modal": "true",
                                "aria-label": "{dialog_title}",
                                class: "absolute inset-4 flex flex-col overflow-hidden rounded-xl border bg-background shadow-2xl sm:inset-5 md:inset-6 md:inset-x-[18%] md:inset-y-10 lg:inset-x-[22%]",
                                onclick: move |e| e.stop_propagation(),
                                div { class: "shrink-0 border-b px-4 py-3 text-sm font-medium",
                                    "{dialog_title}"
                                }
                                div { class: "min-h-0 flex-1 space-y-3 overflow-auto p-4",
                                    div { class: "flex flex-col gap-1.5",
                                        Label { class: Some("text-xs text-muted-foreground".into()), "Id" }
                                        Input {
                                            value: role_id(),
                                            placeholder: Some("portfolio_viewer".into()),
                                            disabled: !creating,
                                            oninput: move |e: FormEvent| role_id.set(e.value()),
                                        }
                                    }
                                    div { class: "flex flex-col gap-1.5",
                                        Label { class: Some("text-xs text-muted-foreground".into()), "Name" }
                                        Input {
                                            value: role_name(),
                                            placeholder: Some("Portfolio viewer".into()),
                                            oninput: move |e: FormEvent| role_name.set(e.value()),
                                        }
                                    }
                                    div { class: "flex flex-col gap-1.5",
                                        Label { class: Some("text-xs text-muted-foreground".into()), "Description" }
                                        Input {
                                            value: role_desc(),
                                            oninput: move |e: FormEvent| role_desc.set(e.value()),
                                        }
                                    }
                                    div { class: "flex flex-col gap-1.5",
                                        Label { class: Some("text-xs text-muted-foreground".into()), "Permissions" }
                                        div { class: "max-h-64 space-y-0.5 overflow-y-auto rounded-md border p-1.5",
                                            for p in catalog() {
                                                {
                                                    let pid = json_str(&p, "id");
                                                    let label = json_str(&p, "label");
                                                    let checked = selected_perms().iter().any(|x| x == &pid);
                                                    let pid_t = pid.clone();
                                                    rsx! {
                                                        label { class: "flex cursor-pointer items-start gap-2 rounded-sm px-1.5 py-1.5 text-sm hover:bg-muted/50",
                                                            Checkbox {
                                                                class: Some("mt-0.5".into()),
                                                                checked,
                                                                aria_label: label.clone(),
                                                                on_checked_change: move |next| {
                                                                    selected_perms.with_mut(|ids| {
                                                                        if next {
                                                                            if !ids.iter().any(|x| x == &pid_t) {
                                                                                ids.push(pid_t.clone());
                                                                            }
                                                                        } else {
                                                                            ids.retain(|x| x != &pid_t);
                                                                        }
                                                                    });
                                                                },
                                                            }
                                                            span { class: "min-w-0 leading-snug",
                                                                span { class: "block", "{label}" }
                                                                code { class: "text-[11px] text-muted-foreground", "{pid}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                PropertiesActions {
                                    busy: busy(),
                                    error: err(),
                                    on_dismiss_error: move |_| err.set(None),
                                    on_save: save,
                                    on_cancel: move |_| {
                                        editor_open.set(false);
                                        err.set(None);
                                    },
                                }
                            }
                        }
                    }
                }
            }

            div { class: "min-h-0 flex-1 space-y-2 overflow-auto p-6",
                if loading() {
                    p { class: "text-sm text-muted-foreground", "Loading…" }
                } else if roles().is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No roles yet." }
                    }
                } else if filtered_roles.is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No roles match your search." }
                    }
                } else {
                    for role in filtered_roles {
                        {
                            let name = json_str(&role, "name");
                            let id = json_str(&role, "id");
                            let desc = json_str(&role, "description");
                            let builtin = role.get("builtin").and_then(|x| x.as_bool()).unwrap_or(false);
                            let perms = perm_ids(&role);
                            let perm_count = perms.len();
                            let id_edit = id.clone();
                            let id_del = id.clone();
                            let name_del = name.clone();
                            let name_edit = name.clone();
                            let desc_edit = desc.clone();
                            let perms_edit = perms.clone();
                            rsx! {
                                Card { class: Some("p-0".into()),
                                    CardContent { class: Some("flex flex-wrap items-center justify-between gap-3 px-4 py-3".into()),
                                        div { class: "min-w-0",
                                            div { class: "font-medium", "{name}" }
                                            div { class: "text-xs text-muted-foreground",
                                                "{id}"
                                                if builtin { " · built-in" }
                                                " · {perm_count} permissions"
                                                if !desc.is_empty() { " · {desc}" }
                                            }
                                        }
                                        div { class: "flex gap-2",
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                class: Some("h-8 text-xs".into()),
                                                onclick: move |_| {
                                                    editing_id.set(Some(id_edit.clone()));
                                                    role_id.set(id_edit.clone());
                                                    role_name.set(name_edit.clone());
                                                    role_desc.set(desc_edit.clone());
                                                    selected_perms.set(perms_edit.clone());
                                                    editor_open.set(true);
                                                },
                                                "Properties"
                                            }
                                            if !builtin {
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
            }

            if let Some((id, label)) = confirm_delete() {
                ConfirmDeleteDialog {
                    title: "Delete role?".to_string(),
                    description: format!(
                        "Delete {label}? It is removed from every user and API client that had it."
                    ),
                    on_cancel: move |_| confirm_delete.set(None),
                    on_confirm: move |_| {
                        let id = id.clone();
                        spawn(async move {
                            match crate::api::delete_json(&format!("/api/roles/{id}")).await {
                                Ok(_) => {
                                    confirm_delete.set(None);
                                    err.set(None);
                                    if let Ok(v) = crate::api::get_json("/api/roles").await {
                                        roles.set(
                                            v.get("roles")
                                                .and_then(|x| x.as_array())
                                                .cloned()
                                                .unwrap_or_default(),
                                        );
                                    }
                                }
                                Err(e) => {
                                    confirm_delete.set(None);
                                    err.set(Some(e));
                                }
                            }
                        });
                    },
                }
            }
        }
    }
}
