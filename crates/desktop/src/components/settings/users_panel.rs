use dioxus::prelude::*;

use super::principal_properties::{
    mappings_from_principal, role_ids_from_principal, EndpointRow, FlowRow, InstanceRolesPage,
    MappingPage, ProjectMappingDraft, ProjectRow, PropertiesActions, PropertiesPage,
    PropertiesSidebar, StatusPage, UserGeneralPage,
};
use crate::components::icons::Search;
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card, CardContent,
    ConfirmDeleteDialog, Empty, EmptyDescription, Input,
};

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::to_string)
        .or_else(|| v.get(key).map(|x| x.to_string()))
        .unwrap_or_default()
}

fn user_id(v: &serde_json::Value) -> String {
    json_str(v, "id")
}

fn user_active(v: &serde_json::Value) -> bool {
    let status = json_str(v, "status");
    if status.is_empty() {
        !v.get("banned").and_then(|x| x.as_bool()).unwrap_or(false)
    } else {
        status == "active"
    }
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
pub fn UsersPanel() -> Element {
    let mut users = use_signal(Vec::<serde_json::Value>::new);
    let mut roles_catalog = use_signal(Vec::<serde_json::Value>::new);
    let mut projects = use_signal(Vec::<ProjectRow>::new);
    let mut endpoints = use_signal(Vec::<EndpointRow>::new);
    let mut flows = use_signal(Vec::<FlowRow>::new);
    let mut companies = use_signal(Vec::<(String, String)>::new);
    let mut loading = use_signal(|| true);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);

    let mut confirm_delete = use_signal(|| None::<(String, String)>);
    let mut query = use_signal(String::new);
    let mut editor_open = use_signal(|| false);
    let mut editing_id = use_signal(|| None::<String>);
    let mut page = use_signal(|| PropertiesPage::General);

    let mut name = use_signal(String::new);
    let mut username = use_signal(String::new);
    let mut email = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut company_id = use_signal(String::new);
    let mut role_ids = use_signal(Vec::<String>::new);
    let mut mappings = use_signal(Vec::<ProjectMappingDraft>::new);
    let mut enabled = use_signal(|| true);
    let mut connect_grant = use_signal(|| true);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            let users_res = crate::api::get_json("/api/users").await;
            let roles_res = crate::api::get_json("/api/roles").await;
            let projects_res = crate::api::get_json("/api/api-projects").await;
            let companies_res = crate::api::get_json("/api/companies").await;
            let workflows_res = crate::api::get_json("/api/workflows").await;
            match users_res {
                Ok(v) => {
                    users.set(
                        v.get("users")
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
                let arr = v
                    .get("workflows")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default();
                for w in arr {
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
        username.set(String::new());
        email.set(String::new());
        password.set(String::new());
        company_id.set(String::new());
        role_ids.set(vec!["editor".into()]);
        mappings.set(Vec::new());
        enabled.set(true);
        connect_grant.set(true);
        page.set(PropertiesPage::General);
        editor_open.set(true);
    };

    let save = move |_| {
        let creating = editing_id().is_none();
        let eid = editing_id();
        let body_name = name();
        let body_user = username();
        let body_email = email().trim().to_string();
        let body_pass = password();
        let body_company_id = company_id();
        let body_company_name = companies()
            .into_iter()
            .find(|(id, _)| id == &body_company_id)
            .map(|(_, label)| label)
            .unwrap_or_default();
        let roles = role_ids();
        let maps: Vec<_> = mappings()
            .into_iter()
            .filter(|m| m.mapped)
            .map(|m| m.to_json())
            .collect();
        let status = if enabled() { "active" } else { "disabled" };
        let connect = if connect_grant() { "grant" } else { "deny" };

        if let Err(msg) = botflow_security::credentials::validate_email(&body_email) {
            err.set(Some(msg.into()));
            return;
        }
        if creating {
            if let Err(msg) = botflow_security::credentials::validate_password(&body_pass) {
                err.set(Some(msg.into()));
                return;
            }
        } else if !body_pass.is_empty() {
            if let Err(msg) = botflow_security::credentials::validate_password(&body_pass) {
                err.set(Some(msg.into()));
                return;
            }
        }

        busy.set(true);
        spawn(async move {
            let primary = roles.first().cloned().unwrap_or_else(|| "editor".into());
            let result = if creating {
                crate::api::post_json(
                    "/api/users",
                    serde_json::json!({
                        "name": body_name,
                        "username": body_user,
                        "email": body_email,
                        "password": body_pass,
                        "companyId": body_company_id,
                        "companyName": body_company_name,
                        "role": primary,
                        "instanceRoleIds": roles,
                        "projectMappings": maps,
                        "status": status,
                        "connect": connect,
                    }),
                )
                .await
            } else if let Some(uid) = eid {
                let mut body = serde_json::json!({
                    "name": body_name,
                    "email": body_email,
                    "companyId": body_company_id,
                    "companyName": body_company_name,
                    "role": primary,
                    "instanceRoleIds": roles,
                    "projectMappings": maps,
                    "status": status,
                    "connect": connect,
                });
                if !body_pass.is_empty() {
                    body["password"] = serde_json::json!(body_pass);
                }
                crate::api::patch_json(&format!("/api/users/{uid}"), body).await
            } else {
                Err("missing id".into())
            };
            match result {
                Ok(_) => {
                    editor_open.set(false);
                    err.set(None);
                    if let Ok(v) = crate::api::get_json("/api/users").await {
                        users.set(
                            v.get("users")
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
    let q = query().trim().to_lowercase();
    let filtered_users: Vec<serde_json::Value> = users()
        .into_iter()
        .filter(|u| {
            if q.is_empty() {
                return true;
            }
            let hay = [
                json_str(u, "username"),
                json_str(u, "name"),
                json_str(u, "email"),
                json_str(u, "companyName"),
                json_str(u, "companyId"),
                json_str(u, "id"),
                role_ids_from_principal(u).join(" "),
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
                        "Users"
                    }
                    p { class: "mt-1 text-sm text-muted-foreground",
                        "Individuals who sign in with JWT + refresh. Configure instance roles, project mapping, and status like SQL Login Properties."
                    }
                }
                div { class: "flex items-center gap-2",
                    div { class: "relative",
                        Search { class: Some("pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-muted-foreground".into()) }
                        Input {
                            class: Some("w-56 pl-8".into()),
                            placeholder: Some("Search users…".into()),
                            value: query(),
                            oninput: move |e: FormEvent| query.set(e.value()),
                        }
                    }
                    Button { onclick: open_create, "New user" }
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
                        "Login Properties — New user".to_string()
                    } else {
                        format!("Login Properties — {}", username())
                    };
                    rsx! {
                        div { class: "fixed inset-0 z-[200]", "data-user-properties": "1",
                            button {
                                r#type: "button",
                                class: "absolute inset-0 bg-black/45",
                                "aria-label": "Close user properties",
                                onclick: move |_| {
                                    editor_open.set(false);
                                    err.set(None);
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
                                                UserGeneralPage {
                                                    name,
                                                    username,
                                                    email,
                                                    password,
                                                    company_id,
                                                    companies: companies(),
                                                    creating,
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
                } else if users().is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No users yet." }
                    }
                } else if filtered_users.is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No users match your search." }
                    }
                } else {
                    for u in filtered_users {
                        {
                            let id = user_id(&u);
                            let display = {
                                let un = json_str(&u, "username");
                                if un.is_empty() { json_str(&u, "name") } else { un }
                            };
                            let mail = json_str(&u, "email");
                            let roles = role_ids_from_principal(&u).join(", ");
                            let map_count = mappings_from_principal(&u)
                                .into_iter()
                                .filter(|m| m.mapped)
                                .count();
                            let active = user_active(&u);
                            let uid_edit = id.clone();
                            let uid_del = id.clone();
                            let name_del = display.clone();
                            let u_edit = u.clone();
                            rsx! {
                                Card { class: Some("p-0".into()),
                                    CardContent { class: Some("flex flex-wrap items-center justify-between gap-3 px-4 py-3".into()),
                                        div { class: "min-w-0",
                                            div { class: "font-medium", "{display}" }
                                            div { class: "text-xs text-muted-foreground",
                                                if mail.is_empty() { "—" } else { "{mail}" }
                                                " · roles {roles} · {map_count} projects"
                                                if !active { " · disabled" }
                                            }
                                        }
                                        div { class: "flex gap-2",
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                class: Some("h-8 text-xs".into()),
                                                onclick: move |_| {
                                                    editing_id.set(Some(uid_edit.clone()));
                                                    name.set(json_str(&u_edit, "name"));
                                                    username.set(json_str(&u_edit, "username"));
                                                    email.set(json_str(&u_edit, "email"));
                                                    password.set(String::new());
                                                    company_id.set(json_str(&u_edit, "companyId"));
                                                    role_ids.set(role_ids_from_principal(&u_edit));
                                                    mappings.set(mappings_from_principal(&u_edit));
                                                    enabled.set(user_active(&u_edit));
                                                    connect_grant.set(json_str(&u_edit, "connect") != "deny");
                                                    page.set(PropertiesPage::General);
                                                    editor_open.set(true);
                                                },
                                                "Properties"
                                            }
                                            Button {
                                                variant: ButtonVariant::Ghost,
                                                class: Some("h-8 text-xs text-destructive".into()),
                                                onclick: move |_| {
                                                    confirm_delete.set(Some((uid_del.clone(), name_del.clone())));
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
                    title: "Delete user?".to_string(),
                    description: format!(
                        "Delete {label}? Linked identities, sessions, and owned API clients are removed too."
                    ),
                    on_cancel: move |_| confirm_delete.set(None),
                    on_confirm: move |_| {
                        let id = id.clone();
                        spawn(async move {
                            match crate::api::delete_json(&format!("/api/users/{id}")).await {
                                Ok(_) => {
                                    confirm_delete.set(None);
                                    err.set(None);
                                    if let Ok(v) = crate::api::get_json("/api/users").await {
                                        users.set(
                                            v.get("users")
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
