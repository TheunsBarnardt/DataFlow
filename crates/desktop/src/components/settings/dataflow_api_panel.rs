use dioxus::prelude::*;

use super::principal_properties::{
    mappings_from_principal, role_ids_from_principal, ApiClientGeneralPage, EndpointRow,
    FlowRow, InstanceRolesPage, MappingPage, ProjectMappingDraft, ProjectRow, PropertiesActions,
    PropertiesPage, PropertiesSidebar, StatusPage, EXPIRES_WEEK_SECS,
};
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent,
    ConfirmDeleteDialog, Empty, EmptyDescription,
};

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn format_ts(v: &serde_json::Value) -> String {
    if let Some(s) = v.as_str() {
        return crate::components::panels::format_local_datetime(s);
    }
    "—".into()
}

fn parse_projects(v: &serde_json::Value) -> Vec<ProjectRow> {
    v.get("projects")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let id = p
                .get("_id")
                .and_then(|x| x.as_str())
                .or_else(|| p.get("id").and_then(|x| x.as_str()))?
                .to_string();
            let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
            let slug = p.get("slug").and_then(|x| x.as_str()).unwrap_or("");
            Some(ProjectRow {
                id,
                label: format!("{name} (/apis/{slug})"),
            })
        })
        .collect()
}

#[component]
pub fn DataFlowApiPanel() -> Element {
    let mut keys = use_signal(Vec::<serde_json::Value>::new);
    let mut roles_catalog = use_signal(Vec::<serde_json::Value>::new);
    let mut projects = use_signal(Vec::<ProjectRow>::new);
    let mut endpoints = use_signal(Vec::<EndpointRow>::new);
    let mut flows = use_signal(Vec::<FlowRow>::new);
    let mut companies = use_signal(Vec::<(String, String)>::new);
    let mut loading = use_signal(|| true);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut confirm_delete = use_signal(|| None::<(String, String)>);

    let mut editor_open = use_signal(|| false);
    let mut editing_id = use_signal(|| None::<String>);
    let mut page = use_signal(|| PropertiesPage::General);

    let mut name = use_signal(String::new);
    let mut company_id = use_signal(String::new);
    let mut expires_in = use_signal(|| EXPIRES_WEEK_SECS.to_string());
    let mut role_ids = use_signal(|| vec!["api_consumer".to_string()]);
    let mut mappings = use_signal(Vec::<ProjectMappingDraft>::new);
    let mut enabled = use_signal(|| true);
    let mut connect_grant = use_signal(|| true);
    let mut client_id_display = use_signal(String::new);
    let mut revealed_secret = use_signal(|| None::<String>);
    let mut revealed_password = use_signal(|| None::<String>);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            let keys_res = crate::api::get_json("/api/settings/api-keys").await;
            let roles_res = crate::api::get_json("/api/roles").await;
            let projects_res = crate::api::get_json("/api/api-projects").await;
            let companies_res = crate::api::get_json("/api/companies").await;
            let workflows_res = crate::api::get_json("/api/workflows").await;
            match keys_res {
                Ok(v) => {
                    keys.set(
                        v.get("apiKeys")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default(),
                    );
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            if let Ok(v) = roles_res {
                roles_catalog.set(
                    v.get("roles")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            let mut project_rows = Vec::new();
            if let Ok(v) = projects_res {
                project_rows = parse_projects(&v);
                projects.set(project_rows.clone());
            }
            if let Ok(v) = companies_res {
                let arr = v
                    .get("companies")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default();
                companies.set(
                    arr.into_iter()
                        .filter_map(|c| {
                            let id = json_str(&c, "id");
                            if id.is_empty() {
                                return None;
                            }
                            Some((id, json_str(&c, "name")))
                        })
                        .collect(),
                );
            }
            let mut all_eps = Vec::new();
            for p in &project_rows {
                if let Ok(eps) =
                    crate::api::get_json(&format!("/api/api-projects/{}/endpoints", p.id)).await
                {
                    let arr = eps
                        .get("endpoints")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_else(|| eps.as_array().cloned().unwrap_or_default());
                    for ep in arr {
                        let id = ep
                            .get("id")
                            .and_then(|x| x.as_str())
                            .or_else(|| ep.get("_id").and_then(|x| x.as_str()))
                            .unwrap_or("")
                            .to_string();
                        if id.is_empty() {
                            continue;
                        }
                        let method = ep.get("method").and_then(|x| x.as_str()).unwrap_or("GET");
                        let path = ep.get("path").and_then(|x| x.as_str()).unwrap_or("");
                        all_eps.push(EndpointRow {
                            id,
                            project_id: p.id.clone(),
                            label: format!("{method} /{path}"),
                        });
                    }
                }
            }
            endpoints.set(all_eps);
            let mut flow_rows = Vec::new();
            if let Ok(v) = workflows_res {
                for w in v
                    .get("workflows")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default()
                {
                    let id = w
                        .get("id")
                        .and_then(|x| x.as_str())
                        .or_else(|| w.get("_id").and_then(|x| x.as_str()))
                        .unwrap_or("")
                        .to_string();
                    let wname = w
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let label = if wname.is_empty() {
                        id.clone()
                    } else {
                        wname
                    };
                    let pid = w
                        .get("apiProjectId")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    if id.is_empty() || pid.is_empty() {
                        continue;
                    }
                    flow_rows.push(FlowRow {
                        id,
                        project_id: pid,
                        label,
                    });
                }
            }
            flows.set(flow_rows);
            loading.set(false);
        });
    };

    use_effect(move || {
        reload();
    });

    let open_create = move |_| {
        editing_id.set(None);
        name.set(String::new());
        company_id.set(String::new());
        expires_in.set(EXPIRES_WEEK_SECS.to_string());
        role_ids.set(vec!["api_consumer".into()]);
        mappings.set(Vec::new());
        enabled.set(true);
        connect_grant.set(true);
        client_id_display.set(String::new());
        revealed_secret.set(None);
        revealed_password.set(None);
        page.set(PropertiesPage::General);
        editor_open.set(true);
    };

    let save = move |_| {
        // After create, credentials are shown once — second OK only closes.
        if editing_id().is_none()
            && (revealed_secret().is_some() || revealed_password().is_some())
        {
            editor_open.set(false);
            revealed_secret.set(None);
            revealed_password.set(None);
            return;
        }
        let trimmed = name().trim().to_string();
        if trimmed.is_empty() {
            err.set(Some("Enter a name".into()));
            return;
        }
        busy.set(true);
        let edit_id = editing_id();
        let is_edit = edit_id.is_some();
        let company = company_id();
        let exp = expires_in();
        let roles = role_ids();
        let maps: Vec<_> = mappings()
            .into_iter()
            .filter(|m| m.mapped)
            .map(|m| m.to_json())
            .collect();
        let status = if enabled() { "active" } else { "disabled" };
        let connect = if connect_grant() { "grant" } else { "deny" };
        spawn(async move {
            let mut meta = serde_json::json!({
                "projectMappings": maps.clone(),
            });
            if !company.trim().is_empty() {
                meta.as_object_mut().unwrap().insert(
                    "companyId".into(),
                    serde_json::Value::String(company.trim().to_string()),
                );
            }
            let result = if let Some(key_id) = edit_id {
                crate::api::patch_json(
                    &format!("/api/settings/api-keys/{key_id}"),
                    serde_json::json!({
                        "name": trimmed,
                        "enabled": status == "active",
                        "metadata": meta,
                        "projectMappings": maps,
                        "instanceRoleIds": roles,
                        "status": status,
                        "connect": connect,
                    }),
                )
                .await
            } else {
                let mut body = serde_json::json!({
                    "name": trimmed.clone(),
                    "metadata": meta.clone(),
                });
                if let Ok(secs) = exp.parse::<i64>() {
                    if secs > 0 {
                        body["expiresIn"] = serde_json::json!(secs);
                    }
                }
                crate::api::post_json("/api/settings/api-keys", body).await
            };
            match result {
                Ok(v) => {
                    if !is_edit {
                        if let Some(sec) = v.pointer("/key/key").and_then(|x| x.as_str()) {
                            revealed_secret.set(Some(sec.to_string()));
                        }
                        if let Some(pw) = v.pointer("/key/clientPassword").and_then(|x| x.as_str()) {
                            revealed_password.set(Some(pw.to_string()));
                        }
                        if let Some(cid) = v.pointer("/key/clientId").and_then(|x| x.as_str()) {
                            client_id_display.set(cid.to_string());
                        }
                        // Switch to edit mode so further OK saves/closes instead of creating again.
                        let new_id = v
                            .pointer("/key/id")
                            .and_then(|x| x.as_str())
                            .or_else(|| v.pointer("/key/_id").and_then(|x| x.as_str()))
                            .map(str::to_string);
                        if let Some(key_id) = new_id {
                            editing_id.set(Some(key_id.clone()));
                            let _ = crate::api::patch_json(
                                &format!("/api/settings/api-keys/{key_id}"),
                                serde_json::json!({
                                    "name": trimmed,
                                    "enabled": status == "active",
                                    "metadata": meta,
                                    "projectMappings": maps,
                                    "instanceRoleIds": roles,
                                    "status": status,
                                    "connect": connect,
                                }),
                            )
                            .await;
                        }
                        // First OK after create: show General so one-time credentials are visible.
                        page.set(PropertiesPage::General);
                        // Stay open so the user can copy one-time credentials.
                    } else {
                        editor_open.set(false);
                        revealed_secret.set(None);
                        revealed_password.set(None);
                    }
                    err.set(None);
                    if let Ok(list) = crate::api::get_json("/api/settings/api-keys").await {
                        keys.set(
                            list.get("apiKeys")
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
                        "API Integration"
                    }
                    p { class: "mt-1 text-sm text-muted-foreground",
                        "Company clients get clientId, password, and apiKey/secret (optional expiry). Same roles and mapping as users — Studio UI is not available to them."
                    }
                }
                Button { onclick: open_create, "New API client" }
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
                        "API client properties — New"
                    } else {
                        "API client properties"
                    };
                    rsx! {
                        div { class: "fixed inset-0 z-[200]", "data-api-client-properties": "1",
                            button {
                                r#type: "button",
                                class: "absolute inset-0 bg-black/45",
                                "aria-label": "Close API client properties",
                                onclick: move |_| {
                                    editor_open.set(false);
                                    err.set(None);
                                    revealed_secret.set(None);
                                    revealed_password.set(None);
                                },
                            }
                            aside {
                                role: "dialog",
                                "aria-modal": "true",
                                "aria-label": "{dialog_title}",
                                class: "absolute inset-4 flex flex-col overflow-hidden rounded-xl border bg-background shadow-2xl sm:inset-5 md:inset-6",
                                onclick: move |e| e.stop_propagation(),
                                div { class: "shrink-0 border-b px-4 py-3 text-sm font-medium",
                                    "{dialog_title}"
                                }
                                div { class: "flex min-h-0 flex-1",
                                    PropertiesSidebar {
                                        page: page(),
                                        on_select: move |p| page.set(p),
                                    }
                                    div { class: "flex min-h-0 min-w-0 flex-1 flex-col overflow-auto",
                                        match page() {
                                            PropertiesPage::General => rsx! {
                                                ApiClientGeneralPage {
                                                    name,
                                                    company_id,
                                                    companies: companies(),
                                                    expires_in,
                                                    creating,
                                                    client_id: client_id_display(),
                                                    revealed_secret: revealed_secret(),
                                                    revealed_password: revealed_password(),
                                                }
                                            },
                                            PropertiesPage::InstanceRoles => rsx! {
                                                InstanceRolesPage {
                                                    catalog: roles_catalog(),
                                                    selected: role_ids,
                                                }
                                            },
                                            PropertiesPage::Mapping => rsx! {
                                                MappingPage {
                                                    projects: projects(),
                                                    endpoints: endpoints(),
                                                    flows: flows(),
                                                    mappings,
                                                }
                                            },
                                            PropertiesPage::Status => rsx! {
                                                StatusPage {
                                                    enabled,
                                                    connect_grant,
                                                }
                                            },
                                        }
                                    }
                                }
                                PropertiesActions {
                                    busy: busy(),
                                    error: err(),
                                    on_save: save,
                                    on_cancel: move |_| {
                                        editor_open.set(false);
                                        err.set(None);
                                        revealed_secret.set(None);
                                        revealed_password.set(None);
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
                } else if keys().is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No API clients yet." }
                    }
                } else {
                    for row in keys() {
                        {
                            let id = {
                                let i = json_str(&row, "id");
                                if i.is_empty() { json_str(&row, "_id") } else { i }
                            };
                            let display = {
                                let n = json_str(&row, "name");
                                if n.is_empty() { "Untitled".into() } else { n }
                            };
                            let cid = json_str(&row, "clientId");
                            let roles = role_ids_from_principal(&row).join(", ");
                            let map_n = mappings_from_principal(&row).into_iter().filter(|m| m.mapped).count();
                            let enabled_flag = row.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true);
                            let expires = row.get("expiresAt").map(format_ts).unwrap_or_else(|| "never".into());
                            let id_edit = id.clone();
                            let row_edit = row.clone();
                            let id_del = id.clone();
                            let name_del = display.clone();
                            rsx! {
                                Card { class: Some("p-0".into()),
                                    CardContent { class: Some("flex flex-wrap items-center justify-between gap-3 px-4 py-3".into()),
                                        div { class: "min-w-0",
                                            div { class: "font-medium", "{display}" }
                                            div { class: "text-xs text-muted-foreground",
                                                if cid.is_empty() { "—" } else { "{cid}" }
                                                " · roles {roles} · {map_n} projects · expires {expires}"
                                                if !enabled_flag { " · disabled" }
                                            }
                                        }
                                        div { class: "flex gap-2",
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                class: Some("h-8 text-xs".into()),
                                                onclick: move |_| {
                                                    editing_id.set(Some(id_edit.clone()));
                                                    name.set(json_str(&row_edit, "name"));
                                                    company_id.set(
                                                        row_edit
                                                            .pointer("/metadata/companyId")
                                                            .and_then(|x| x.as_str())
                                                            .unwrap_or("")
                                                            .to_string(),
                                                    );
                                                    client_id_display.set(json_str(&row_edit, "clientId"));
                                                    role_ids.set(role_ids_from_principal(&row_edit));
                                                    mappings.set(mappings_from_principal(&row_edit));
                                                    enabled.set(
                                                        row_edit
                                                            .get("enabled")
                                                            .and_then(|x| x.as_bool())
                                                            .unwrap_or(true),
                                                    );
                                                    connect_grant.set(json_str(&row_edit, "connect") != "deny");
                                                    revealed_secret.set(None);
                                                    revealed_password.set(None);
                                                    page.set(PropertiesPage::General);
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
                    title: "Delete API client?".to_string(),
                    description: format!("Delete {label}? This cannot be undone."),
                    on_cancel: move |_| confirm_delete.set(None),
                    on_confirm: move |_| {
                        let id = id.clone();
                        spawn(async move {
                            let _ = crate::api::delete_json(&format!("/api/settings/api-keys/{id}")).await;
                            confirm_delete.set(None);
                            if let Ok(list) = crate::api::get_json("/api/settings/api-keys").await {
                                keys.set(
                                    list.get("apiKeys")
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
