//! MSSQL-style principal properties: General / Instance Roles / Mapping / Status.

use dioxus::prelude::*;

use crate::components::icons::Copy;
use crate::components::ui::{
    AlertVariant, Button, ButtonSize, ButtonVariant, Checkbox, DataTable,
    DataTableBody, DataTableCell, DataTableHead, DataTableHeader, DataTableRow, EmailValidationHint,
    Input, Label, PasswordRequirementsChecklist, Select, SelectOption, Switch, Toast,
};

/// Seconds for API client expiry presets (never = empty / omit).
pub const EXPIRES_WEEK_SECS: &str = "604800"; // 7 days
pub const EXPIRES_MONTH_SECS: &str = "2592000"; // 30 days
pub const EXPIRES_3_MONTH_SECS: &str = "7776000"; // 90 days
pub const EXPIRES_6_MONTH_SECS: &str = "15552000"; // 180 days
pub const EXPIRES_YEAR_SECS: &str = "31536000"; // 365 days

#[component]
fn CopyableValue(label: String, value: String) -> Element {
    let mut copied = use_signal(|| false);
    let value_display = value.clone();
    rsx! {
        div { class: "flex flex-col gap-1.5",
            Label { class: Some("text-xs text-muted-foreground".into()), "{label}" }
            div { class: "flex items-stretch gap-1",
                code { class: "min-w-0 flex-1 break-all rounded border bg-muted/40 px-2 py-1 text-xs",
                    "{value_display}"
                }
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::IconSm,
                    class: Some("h-8 w-8 shrink-0".into()),
                    title: Some("Copy".into()),
                    onclick: move |_| {
                        if !crate::clipboard::copy_text(&value) {
                            return;
                        }
                        copied.set(true);
                        spawn(async move {
                            crate::platform_sleep::sleep(std::time::Duration::from_millis(1500)).await;
                            copied.set(false);
                        });
                    },
                    if copied() {
                        span { class: "text-xs font-semibold", "✓" }
                    } else {
                        Copy { class: Some("h-3.5 w-3.5".into()) }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PropertiesPage {
    General,
    InstanceRoles,
    Mapping,
    Status,
}

#[derive(Clone, PartialEq)]
pub struct ProjectRow {
    pub id: String,
    pub label: String,
}

#[derive(Clone, PartialEq)]
pub struct EndpointRow {
    pub id: String,
    pub label: String,
    pub project_id: String,
}

#[derive(Clone, PartialEq)]
pub struct FlowRow {
    pub id: String,
    pub label: String,
    pub project_id: String,
}

/// Split linked workflows into Allow API calls (`kind=apiEndpoint`) vs Allow flows.
/// Prefer registry endpoint rows when present; use workflow id for allowlist matching (MCP + HTTP).
pub fn classify_project_resources(
    project_id: &str,
    registry_endpoints: &[serde_json::Value],
    workflows: &[serde_json::Value],
) -> (Vec<EndpointRow>, Vec<FlowRow>) {
    let mut endpoint_ids = std::collections::HashSet::new();
    let mut endpoints = Vec::new();

    for ep in registry_endpoints {
        let workflow_id = ep
            .get("workflowId")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let registry_id = ep
            .get("_id")
            .and_then(|x| x.as_str())
            .or_else(|| ep.get("id").and_then(|x| x.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        // Prefer workflow id so MCP execute + HTTP flow_id checks hit the same allowlist entry.
        let id = workflow_id.or(registry_id).unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        let method = ep
            .get("method")
            .and_then(|x| x.as_str())
            .unwrap_or("GET");
        let path = ep.get("path").and_then(|x| x.as_str()).unwrap_or("");
        let label = if path.is_empty() {
            ep.get("summary")
                .and_then(|x| x.as_str())
                .unwrap_or(id.as_str())
                .to_string()
        } else {
            format!("{method} {path}")
        };
        if endpoint_ids.insert(id.clone()) {
            endpoints.push(EndpointRow {
                id,
                project_id: project_id.to_string(),
                label,
            });
        }
    }

    let mut flows = Vec::new();
    for w in workflows {
        let id = w
            .get("id")
            .and_then(|x| x.as_str())
            .or_else(|| w.get("_id").and_then(|x| x.as_str()))
            .unwrap_or("")
            .to_string();
        let pid = w
            .get("apiProjectId")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if id.is_empty() || pid != project_id {
            continue;
        }
        let kind = w
            .get("kind")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let wname = w
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if kind == "apiEndpoint" {
            if endpoint_ids.insert(id.clone()) {
                let label = if wname.is_empty() {
                    id.clone()
                } else {
                    wname
                };
                endpoints.push(EndpointRow {
                    id,
                    project_id: pid,
                    label,
                });
            }
            continue;
        }
        let label = if wname.is_empty() {
            id.clone()
        } else {
            wname
        };
        flows.push(FlowRow {
            id,
            project_id: pid,
            label,
        });
    }

    endpoints.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    flows.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    (endpoints, flows)
}

#[derive(Clone, PartialEq)]
pub struct ProjectMappingDraft {
    pub project_id: String,
    pub mapped: bool,
    pub access_types: Vec<String>,
    pub allowed_endpoint_ids: Vec<String>,
    pub allowed_flow_ids: Vec<String>,
}

impl ProjectMappingDraft {
    pub fn from_json(v: &serde_json::Value) -> Self {
        Self {
            project_id: v
                .get("projectId")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            mapped: v.get("mapped").and_then(|x| x.as_bool()).unwrap_or(true),
            access_types: v
                .get("accessTypes")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|i| i.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_else(|| vec!["public".into()]),
            allowed_endpoint_ids: v
                .get("allowedEndpointIds")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|i| i.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            allowed_flow_ids: v
                .get("allowedFlowIds")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|i| i.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "projectId": self.project_id,
            "mapped": self.mapped,
            "accessTypes": self.access_types,
            "allowedEndpointIds": self.allowed_endpoint_ids,
            "allowedFlowIds": self.allowed_flow_ids,
        })
    }
}

pub fn mappings_from_principal(v: &serde_json::Value) -> Vec<ProjectMappingDraft> {
    v.get("projectMappings")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().map(ProjectMappingDraft::from_json).collect())
        .unwrap_or_default()
}

pub fn role_ids_from_principal(v: &serde_json::Value) -> Vec<String> {
    let ids = v
        .get("instanceRoleIds")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|i| i.as_str().map(String::from))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if !ids.is_empty() {
        return ids;
    }
    let r = v.get("role").and_then(|x| x.as_str()).unwrap_or("editor");
    vec![r.to_string()]
}

const ACCESS_TYPES: &[(&str, &str)] = &[
    ("public", "Project membership only — no API invoke by itself"),
    ("reader", "Read-only calls: GET, HEAD, OPTIONS"),
    ("writer", "Invoke any HTTP method on allowed APIs"),
    ("owner", "Full invoke plus manage project settings"),
    ("mcp", "Reuse Allow API calls / Allow flows via MCP"),
];

/// Hierarchy rank: higher fully includes lower (owner > writer > reader > public).
/// `mcp` is orthogonal (channel flag) and is never implied by owner/writer/reader.
fn access_type_rank(id: &str) -> Option<u8> {
    match id {
        "public" => Some(0),
        "reader" => Some(1),
        "writer" => Some(2),
        "owner" => Some(3),
        _ => None,
    }
}

/// Access types fully covered by a higher type currently selected.
fn implied_access_types(selected: &[String]) -> std::collections::HashSet<String> {
    let mut implied = std::collections::HashSet::new();
    for (tid, _) in ACCESS_TYPES {
        let Some(rank) = access_type_rank(tid) else {
            continue;
        };
        let covered_by_higher = selected.iter().any(|s| {
            access_type_rank(s).is_some_and(|sr| sr > rank)
        });
        if covered_by_higher {
            implied.insert((*tid).to_string());
        }
    }
    implied
}

#[component]
pub fn PropertiesSidebar(
    page: PropertiesPage,
    on_select: EventHandler<PropertiesPage>,
) -> Element {
    let items = [
        (PropertiesPage::General, "General"),
        (PropertiesPage::InstanceRoles, "Instance Roles"),
        (PropertiesPage::Mapping, "Mapping"),
        (PropertiesPage::Status, "Status"),
    ];
    rsx! {
        div { class: "flex w-44 shrink-0 flex-col border-r bg-muted/30",
            div { class: "border-b px-3 py-2 text-[11px] font-medium uppercase tracking-wide text-muted-foreground",
                "Select a page"
            }
            for (p, label) in items {
                button {
                    class: if page == p {
                        "px-3 py-2 text-left text-sm bg-background font-medium border-l-2 border-primary"
                    } else {
                        "px-3 py-2 text-left text-sm text-muted-foreground hover:bg-muted/50 border-l-2 border-transparent"
                    },
                    onclick: move |_| on_select.call(p),
                    "{label}"
                }
            }
        }
    }
}

#[component]
pub fn MappingPage(
    projects: Vec<ProjectRow>,
    endpoints: Vec<EndpointRow>,
    flows: Vec<FlowRow>,
    mut mappings: Signal<Vec<ProjectMappingDraft>>,
) -> Element {
    let mut selected = use_signal(|| {
        projects
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_default()
    });

    let selected_id = selected();
    let current = mappings()
        .into_iter()
        .find(|m| m.project_id == selected_id);
    let is_mapped = current.as_ref().map(|m| m.mapped).unwrap_or(false);
    let access = current
        .as_ref()
        .map(|m| m.access_types.clone())
        .unwrap_or_else(|| vec!["public".into()]);
    let allowed_eps = current
        .as_ref()
        .map(|m| m.allowed_endpoint_ids.clone())
        .unwrap_or_default();
    let allowed_flows = current
        .as_ref()
        .map(|m| m.allowed_flow_ids.clone())
        .unwrap_or_default();
    let eps_for_sel: Vec<EndpointRow> = endpoints
        .iter()
        .filter(|e| e.project_id == selected_id)
        .cloned()
        .collect();
    let flows_for_sel: Vec<FlowRow> = flows
        .iter()
        .filter(|f| f.project_id == selected_id)
        .cloned()
        .collect();
    // Endpoint rows may still sit in allowedFlowIds from the old swapped UI.
    let ep_is_allowed = |id: &str| {
        allowed_eps.iter().any(|x| x == id) || allowed_flows.iter().any(|x| x == id)
    };
    let all_eps_checked = !eps_for_sel.is_empty() && eps_for_sel.iter().all(|ep| ep_is_allowed(&ep.id));
    let all_flows_checked = !flows_for_sel.is_empty()
        && flows_for_sel
            .iter()
            .all(|f| allowed_flows.iter().any(|id| id == &f.id));
    let selected_label = projects
        .iter()
        .find(|p| p.id == selected_id)
        .map(|p| p.label.clone())
        .unwrap_or_else(|| selected_id.clone());

    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col gap-3 overflow-hidden p-4",
            div {
                p { class: "text-sm text-muted-foreground",
                    "Map this principal to API projects, choose access types, then allow individual API calls or flows."
                }
            }
            div { class: "min-h-0 flex-1 overflow-auto rounded-md border",
                DataTable { class: Some("max-w-none".into()),
                    DataTableHeader { class: Some("bg-muted/40 text-xs".into()),
                        DataTableRow {
                            DataTableHead { class: Some("w-10 px-3 py-2".into()), "Map" }
                            DataTableHead { class: Some("px-3 py-2".into()), "Project" }
                        }
                    }
                    DataTableBody {
                        for p in projects.iter().cloned() {
                            {
                                let pid = p.id.clone();
                                let pid_sel = p.id.clone();
                                let pid_toggle = p.id.clone();
                                let mapped = mappings()
                                    .iter()
                                    .find(|m| m.project_id == pid)
                                    .map(|m| m.mapped)
                                    .unwrap_or(false);
                                let selected_row = selected() == pid;
                                let plabel = p.label.clone();
                                rsx! {
                                    DataTableRow {
                                        key: "{pid}",
                                        class: Some(if selected_row {
                                            "cursor-pointer border-l-2 border-l-primary bg-primary/15 hover:bg-primary/20 data-[state=selected]:bg-primary/15".into()
                                        } else {
                                            "cursor-pointer border-l-2 border-l-transparent".into()
                                        }),
                                        data_state: if selected_row { Some("selected".into()) } else { None },
                                        onclick: move |_| {
                                            mappings.with_mut(|list| {
                                                if !list.iter().any(|m| m.project_id == pid_sel) {
                                                    list.push(ProjectMappingDraft {
                                                        project_id: pid_sel.clone(),
                                                        mapped: false,
                                                        access_types: vec!["public".into()],
                                                        allowed_endpoint_ids: Vec::new(),
                                                        allowed_flow_ids: Vec::new(),
                                                    });
                                                }
                                            });
                                            selected.set(pid_sel.clone());
                                        },
                                        DataTableCell { class: Some("w-10 px-3 py-2".into()),
                                            Checkbox {
                                                checked: mapped,
                                                aria_label: format!("Map {plabel}"),
                                                on_checked_change: move |next| {
                                                    let id = pid_toggle.clone();
                                                    selected.set(id.clone());
                                                    mappings.with_mut(|list| {
                                                        if let Some(m) = list.iter_mut().find(|m| m.project_id == id) {
                                                            m.mapped = next;
                                                            if next && m.access_types.is_empty() {
                                                                m.access_types = vec!["public".into(), "reader".into()];
                                                            }
                                                        } else {
                                                            list.push(ProjectMappingDraft {
                                                                project_id: id,
                                                                mapped: next,
                                                                access_types: vec!["public".into(), "reader".into()],
                                                                allowed_endpoint_ids: Vec::new(),
                                                                allowed_flow_ids: Vec::new(),
                                                            });
                                                        }
                                                    });
                                                },
                                            }
                                        }
                                        DataTableCell {
                                            class: Some(if selected_row {
                                                "px-3 py-2 text-sm font-medium".into()
                                            } else {
                                                "px-3 py-2 text-sm".into()
                                            }),
                                            "{plabel}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "rounded-md border p-3",
                Label { class: Some("mb-2 block text-xs font-medium".into()),
                    "Access type membership for: {selected_label}"
                }
                p { class: "mb-2 text-[11px] text-muted-foreground",
                    "Higher types include lower ones (owner ⊃ writer ⊃ reader ⊃ public). mcp is a separate channel flag — it reuses the Allow API calls / Allow flows checks below."
                }
                {
                    let implied = implied_access_types(&access);
                    rsx! {
                        div { class: "grid max-h-44 grid-cols-2 gap-1 overflow-y-auto sm:grid-cols-3 lg:grid-cols-5",
                            for (tid, desc) in ACCESS_TYPES {
                                {
                                    let tid_s = (*tid).to_string();
                                    let desc_s = (*desc).to_string();
                                    let is_implied = implied.contains(&tid_s);
                                    let checked = access.iter().any(|t| t == &tid_s) || is_implied;
                                    let base_disabled = !is_mapped || selected_id.is_empty();
                                    let disabled = base_disabled || is_implied;
                                    let sid = selected_id.clone();
                                    let tid_handler = tid_s.clone();
                                    rsx! {
                                        label { class: if disabled {
                                            "flex cursor-not-allowed items-start gap-2 rounded px-1 py-1 opacity-50"
                                        } else {
                                            "flex cursor-pointer items-start gap-2 rounded px-1 py-1 hover:bg-muted/40"
                                        },
                                            Checkbox {
                                                checked,
                                                disabled: disabled,
                                                aria_label: tid_s.clone(),
                                                title: if is_implied {
                                                    Some("Included by a higher access type".into())
                                                } else {
                                                    None
                                                },
                                                on_checked_change: move |next| {
                                                    if disabled { return; }
                                                    let id = sid.clone();
                                                    let t = tid_handler.clone();
                                                    mappings.with_mut(|list| {
                                                        if let Some(m) = list.iter_mut().find(|m| m.project_id == id) {
                                                            if next {
                                                                if !m.access_types.iter().any(|x| x == &t) {
                                                                    m.access_types.push(t);
                                                                }
                                                            } else {
                                                                m.access_types.retain(|x| x != &t);
                                                                if !m.access_types.iter().any(|x| x == "public") {
                                                                    m.access_types.insert(0, "public".into());
                                                                }
                                                            }
                                                        }
                                                    });
                                                },
                                            }
                                            span { class: "text-sm",
                                                span { class: "block font-medium", "{tid_s}" }
                                                span { class: "block text-[11px] text-muted-foreground", "{desc_s}" }
                                                if is_implied {
                                                    span { class: "block text-[11px] text-muted-foreground italic",
                                                        "Included by a higher type"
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
            }

            div { class: "grid min-h-0 flex-1 gap-3 overflow-hidden md:grid-cols-2",
                div { class: "flex min-h-0 flex-col rounded-md border",
                    div { class: "border-b px-3 py-2",
                        Label { class: Some("text-xs font-medium".into()), "Allow API calls" }
                        p { class: "text-[11px] text-muted-foreground",
                            "API endpoint workflows. None checked = all in project (HTTP + mcp)."
                        }
                    }
                    div { class: "min-h-0 flex-1 space-y-0.5 overflow-y-auto px-2 pb-2 pt-0",
                        if eps_for_sel.is_empty() {
                            p { class: "px-1 py-2 text-xs text-muted-foreground", "No endpoints for this project." }
                        } else {
                            {
                                let disabled = !is_mapped;
                                let sid = selected_id.clone();
                                let all_ids: Vec<String> =
                                    eps_for_sel.iter().map(|e| e.id.clone()).collect();
                                rsx! {
                                    label { class: "sticky top-0 z-10 -mx-2 mb-0.5 flex items-center gap-2 border-b bg-background px-3 py-2 text-sm",
                                        Checkbox {
                                            checked: all_eps_checked,
                                            disabled: disabled,
                                            aria_label: "Check all API calls".to_string(),
                                            on_checked_change: move |next| {
                                                if disabled { return; }
                                                let id = sid.clone();
                                                let ids = all_ids.clone();
                                                mappings.with_mut(|list| {
                                                    if let Some(m) = list.iter_mut().find(|m| m.project_id == id) {
                                                        if next {
                                                            m.allowed_endpoint_ids = ids.clone();
                                                        } else {
                                                            m.allowed_endpoint_ids.clear();
                                                        }
                                                        // Drop legacy misplaced endpoint ids from Allow flows.
                                                        m.allowed_flow_ids
                                                            .retain(|fid| !ids.iter().any(|eid| eid == fid));
                                                    }
                                                });
                                            },
                                        }
                                        span { class: "truncate font-medium", "All" }
                                    }
                                }
                            }
                            for ep in eps_for_sel.iter().cloned() {
                                {
                                    let eid = ep.id.clone();
                                    let eid_h = ep.id.clone();
                                    let checked = ep_is_allowed(&eid);
                                    let disabled = !is_mapped;
                                    let sid = selected_id.clone();
                                    let elabel = ep.label.clone();
                                    rsx! {
                                        label { class: "flex items-center gap-2 rounded px-1 py-1 text-sm hover:bg-muted/40",
                                            Checkbox {
                                                checked,
                                                disabled: disabled,
                                                aria_label: elabel.clone(),
                                                on_checked_change: move |next| {
                                                    if disabled { return; }
                                                    let id = sid.clone();
                                                    let eid = eid_h.clone();
                                                    mappings.with_mut(|list| {
                                                        if let Some(m) = list.iter_mut().find(|m| m.project_id == id) {
                                                            if next {
                                                                if !m.allowed_endpoint_ids.iter().any(|x| x == &eid) {
                                                                    m.allowed_endpoint_ids.push(eid.clone());
                                                                }
                                                                m.allowed_flow_ids.retain(|x| x != &eid);
                                                            } else {
                                                                m.allowed_endpoint_ids.retain(|x| x != &eid);
                                                                m.allowed_flow_ids.retain(|x| x != &eid);
                                                            }
                                                        }
                                                    });
                                                },
                                            }
                                            span { class: "truncate", "{elabel}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "flex min-h-0 flex-col rounded-md border",
                    div { class: "border-b px-3 py-2",
                        Label { class: Some("text-xs font-medium".into()), "Allow flows" }
                        p { class: "text-[11px] text-muted-foreground",
                            "Non-endpoint workflows linked to this project. Shared with mcp."
                        }
                    }
                    div { class: "min-h-0 flex-1 space-y-0.5 overflow-y-auto px-2 pb-2 pt-0",
                        if flows_for_sel.is_empty() {
                            p { class: "px-1 py-2 text-xs text-muted-foreground", "No linked flows." }
                        } else {
                            {
                                let disabled = !is_mapped;
                                let sid = selected_id.clone();
                                let all_ids: Vec<String> =
                                    flows_for_sel.iter().map(|f| f.id.clone()).collect();
                                rsx! {
                                    label { class: "sticky top-0 z-10 -mx-2 mb-0.5 flex items-center gap-2 border-b bg-background px-3 py-2 text-sm",
                                        Checkbox {
                                            checked: all_flows_checked,
                                            disabled: disabled,
                                            aria_label: "Check all flows".to_string(),
                                            on_checked_change: move |next| {
                                                if disabled { return; }
                                                let id = sid.clone();
                                                let ids = all_ids.clone();
                                                mappings.with_mut(|list| {
                                                    if let Some(m) = list.iter_mut().find(|m| m.project_id == id) {
                                                        if next {
                                                            m.allowed_flow_ids = ids;
                                                        } else {
                                                            m.allowed_flow_ids.clear();
                                                        }
                                                    }
                                                });
                                            },
                                        }
                                        span { class: "truncate font-medium", "All" }
                                    }
                                }
                            }
                            for flow in flows_for_sel.iter().cloned() {
                                {
                                    let fid = flow.id.clone();
                                    let fid_h = flow.id.clone();
                                    let checked = allowed_flows.iter().any(|id| id == &fid);
                                    let disabled = !is_mapped;
                                    let sid = selected_id.clone();
                                    let flabel = flow.label.clone();
                                    rsx! {
                                        label { class: "flex items-center gap-2 rounded px-1 py-1 text-sm hover:bg-muted/40",
                                            Checkbox {
                                                checked,
                                                disabled: disabled,
                                                aria_label: flabel.clone(),
                                                on_checked_change: move |next| {
                                                    if disabled { return; }
                                                    let id = sid.clone();
                                                    let fid = fid_h.clone();
                                                    mappings.with_mut(|list| {
                                                        if let Some(m) = list.iter_mut().find(|m| m.project_id == id) {
                                                            if next {
                                                                if !m.allowed_flow_ids.iter().any(|x| x == &fid) {
                                                                    m.allowed_flow_ids.push(fid);
                                                                }
                                                            } else {
                                                                m.allowed_flow_ids.retain(|x| x != &fid);
                                                            }
                                                        }
                                                    });
                                                },
                                            }
                                            span { class: "truncate", "{flabel}" }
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
}

/// Permissions listed on a role document from the catalog.
fn role_permissions(role: &serde_json::Value) -> std::collections::HashSet<String> {
    role.get("permissions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// True when `higher` already includes every permission of `lower` (strict cover).
fn role_covers(
    higher: &std::collections::HashSet<String>,
    lower: &std::collections::HashSet<String>,
) -> bool {
    !lower.is_empty() && lower.is_subset(higher) && higher.len() > lower.len()
}

/// Role ids whose permissions are fully covered by at least one currently selected role.
fn implied_role_ids(
    catalog: &[serde_json::Value],
    selected: &[String],
) -> std::collections::HashSet<String> {
    let perms: Vec<(String, std::collections::HashSet<String>)> = catalog
        .iter()
        .filter_map(|r| {
            let id = r.get("id")?.as_str()?.to_string();
            Some((id, role_permissions(r)))
        })
        .collect();

    let mut implied = std::collections::HashSet::new();
    for (oid, op) in &perms {
        let covered_by_other = selected.iter().any(|sid| {
            sid != oid
                && perms
                    .iter()
                    .find(|(id, _)| id == sid)
                    .is_some_and(|(_, sp)| role_covers(sp, op))
        });
        if covered_by_other {
            implied.insert(oid.clone());
        }
    }
    implied
}

#[component]
pub fn InstanceRolesPage(
    catalog: Vec<serde_json::Value>,
    mut selected: Signal<Vec<String>>,
) -> Element {
    let implied = implied_role_ids(&catalog, &selected());

    rsx! {
        div { class: "space-y-2 p-4",
            p { class: "text-sm text-muted-foreground",
                "Instance role is used to grant studio-wide privileges (like SQL Server roles). Higher roles auto-include lower ones."
            }
            div { class: "max-h-80 space-y-1 overflow-y-auto rounded-md border p-2",
                for role in catalog {
                    {
                        let id = role.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let name = role.get("name").and_then(|v| v.as_str()).unwrap_or(&id).to_string();
                        let desc = role.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let is_implied = implied.contains(&id);
                        let checked = selected().iter().any(|x| x == &id) || is_implied;
                        let id_t = id.clone();
                        let label_class = if is_implied {
                            "flex cursor-default items-start gap-2 rounded px-2 py-2 opacity-60"
                        } else {
                            "flex cursor-pointer items-start gap-2 rounded px-2 py-2 hover:bg-muted/40"
                        };
                        rsx! {
                            label { class: "{label_class}",
                                Checkbox {
                                    checked,
                                    disabled: is_implied,
                                    aria_label: name.clone(),
                                    title: if is_implied {
                                        Some("Included by a higher role you already selected".into())
                                    } else {
                                        None
                                    },
                                    on_checked_change: move |next| {
                                        if is_implied {
                                            return;
                                        }
                                        selected.with_mut(|ids| {
                                            if next {
                                                if !ids.iter().any(|x| x == &id_t) {
                                                    ids.push(id_t.clone());
                                                }
                                            } else {
                                                ids.retain(|x| x != &id_t);
                                            }
                                        });
                                    },
                                }
                                span {
                                    span { class: "block text-sm font-medium", "{name}" }
                                    code { class: "text-[11px] text-muted-foreground", "{id}" }
                                    if !desc.is_empty() {
                                        span { class: "mt-0.5 block text-xs text-muted-foreground", "{desc}" }
                                    }
                                    if is_implied {
                                        span { class: "mt-0.5 block text-[11px] text-muted-foreground italic",
                                            "Included by a higher role"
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
}

#[component]
pub fn StatusPage(
    enabled: Signal<bool>,
    connect_grant: Signal<bool>,
) -> Element {
    rsx! {
        div { class: "space-y-6 p-4",
            div {
                Label { class: Some("mb-2 block text-sm font-medium".into()),
                    "Permission to connect"
                }
                div { class: "flex gap-4",
                    label { class: "flex items-center gap-2 text-sm",
                        input {
                            r#type: "radio",
                            checked: connect_grant(),
                            onchange: move |_| connect_grant.set(true),
                        }
                        "Grant"
                    }
                    label { class: "flex items-center gap-2 text-sm",
                        input {
                            r#type: "radio",
                            checked: !connect_grant(),
                            onchange: move |_| connect_grant.set(false),
                        }
                        "Deny"
                    }
                }
            }
            div {
                Label { class: Some("mb-2 block text-sm font-medium".into()),
                    "Login"
                }
                div { class: "flex gap-4",
                    label { class: "flex items-center gap-2 text-sm",
                        input {
                            r#type: "radio",
                            checked: enabled(),
                            onchange: move |_| enabled.set(true),
                        }
                        "Enabled"
                    }
                    label { class: "flex items-center gap-2 text-sm",
                        input {
                            r#type: "radio",
                            checked: !enabled(),
                            onchange: move |_| enabled.set(false),
                        }
                        "Disabled"
                    }
                }
            }
        }
    }
}

#[component]
pub fn UserGeneralPage(
    name: Signal<String>,
    username: Signal<String>,
    email: Signal<String>,
    password: Signal<String>,
    company_id: Signal<String>,
    companies: Vec<(String, String)>,
    creating: bool,
) -> Element {
    rsx! {
        div { class: "space-y-3 p-4",
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "Display name" }
                Input {
                    value: name(),
                    oninput: move |e: FormEvent| name.set(e.value()),
                }
            }
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "Username" }
                Input {
                    value: username(),
                    disabled: !creating,
                    oninput: move |e: FormEvent| username.set(e.value()),
                }
            }
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "Email" }
                Input {
                    r#type: Some("email".into()),
                    value: email(),
                    oninput: move |e: FormEvent| email.set(e.value()),
                }
                EmailValidationHint { email: email() }
            }
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()),
                    if creating { "Password" } else { "New password" }
                }
                Input {
                    r#type: Some("password".into()),
                    value: password(),
                    autocomplete: Some("new-password".into()),
                    placeholder: if creating {
                        None
                    } else {
                        Some("Leave blank to keep current password".into())
                    },
                    oninput: move |e: FormEvent| password.set(e.value()),
                }
                if creating || !password().is_empty() {
                    PasswordRequirementsChecklist { password: password() }
                } else {
                    p { class: "text-xs text-muted-foreground",
                        "Leave blank to keep the current password."
                    }
                }
            }
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "Company" }
                Select {
                    value: company_id(),
                    onchange: move |e: FormEvent| company_id.set(e.value()),
                    SelectOption { value: "".to_string(), selected: company_id().is_empty(), "— none —" }
                    for (id, label) in companies {
                        SelectOption {
                            value: id.clone(),
                            selected: company_id() == id,
                            "{label}"
                        }
                    }
                }
            }
            p { class: "text-xs text-muted-foreground",
                "Individuals sign in with username/password and receive a JWT plus refresh token. Studio access depends on Instance Roles."
            }
        }
    }
}

#[component]
pub fn ApiClientGeneralPage(
    name: Signal<String>,
    company_id: Signal<String>,
    companies: Vec<(String, String)>,
    expires_in: Signal<String>,
    creating: bool,
    client_id: String,
    revealed_secret: Option<String>,
    revealed_password: Option<String>,
) -> Element {
    rsx! {
        div { class: "space-y-3 p-4",
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "Name" }
                Input {
                    value: name(),
                    oninput: move |e: FormEvent| name.set(e.value()),
                }
            }
            if !client_id.is_empty() {
                CopyableValue {
                    label: "Client ID".to_string(),
                    value: client_id.clone(),
                }
            }
            if let Some(pw) = revealed_password.clone() {
                CopyableValue {
                    label: "Client password (show once)".to_string(),
                    value: pw,
                }
            }
            if let Some(sec) = revealed_secret.clone() {
                CopyableValue {
                    label: "API key / secret (show once)".to_string(),
                    value: sec,
                }
            }
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "Company" }
                Select {
                    value: company_id(),
                    onchange: move |e: FormEvent| company_id.set(e.value()),
                    SelectOption { value: "".to_string(), selected: company_id().is_empty(), "— none —" }
                    for (id, label) in companies {
                        SelectOption {
                            value: id.clone(),
                            selected: company_id() == id,
                            "{label}"
                        }
                    }
                }
            }
            if creating {
                div { class: "flex flex-col gap-1.5",
                    Label { class: Some("text-xs text-muted-foreground".into()), "Expires" }
                    Select {
                        value: expires_in(),
                        onchange: move |e: FormEvent| expires_in.set(e.value()),
                        SelectOption {
                            value: EXPIRES_WEEK_SECS.to_string(),
                            selected: expires_in() == EXPIRES_WEEK_SECS,
                            "1 week"
                        }
                        SelectOption {
                            value: EXPIRES_MONTH_SECS.to_string(),
                            selected: expires_in() == EXPIRES_MONTH_SECS,
                            "1 month"
                        }
                        SelectOption {
                            value: EXPIRES_3_MONTH_SECS.to_string(),
                            selected: expires_in() == EXPIRES_3_MONTH_SECS,
                            "3 months"
                        }
                        SelectOption {
                            value: EXPIRES_6_MONTH_SECS.to_string(),
                            selected: expires_in() == EXPIRES_6_MONTH_SECS,
                            "6 months"
                        }
                        SelectOption {
                            value: EXPIRES_YEAR_SECS.to_string(),
                            selected: expires_in() == EXPIRES_YEAR_SECS,
                            "1 year"
                        }
                        SelectOption {
                            value: "".to_string(),
                            selected: expires_in().is_empty(),
                            "Never"
                        }
                    }
                }
            }
            p { class: "text-xs text-muted-foreground",
                "Company API clients use clientId, password, and apiKey/secret. They cannot open Otto1890 Flow Studio."
            }
        }
    }
}

/// Shared footer actions for properties dialog.
///
/// Pass `error` so validation / save failures show as a toast above the
/// z-[200] overlay (the app-level toast would render behind it). Pass
/// `on_dismiss_error` so the parent can clear its error state.
#[component]
pub fn PropertiesActions(
    busy: bool,
    on_save: EventHandler<()>,
    on_cancel: EventHandler<()>,
    #[props(default)] error: Option<String>,
    #[props(default)] on_dismiss_error: Option<EventHandler<()>>,
) -> Element {
    rsx! {
        div { class: "shrink-0 border-t bg-background",
            if let Some(message) = error {
                Toast {
                    message,
                    variant: Some(AlertVariant::Destructive),
                    on_dismiss: move |_| {
                        if let Some(cb) = on_dismiss_error {
                            cb.call(());
                        }
                    },
                }
            }
            div { class: "flex justify-end gap-2 px-4 py-3",
                Button {
                    variant: ButtonVariant::Ghost,
                    onclick: move |_| on_cancel.call(()),
                    "Cancel"
                }
                Button {
                    disabled: busy,
                    onclick: move |_| on_save.call(()),
                    "OK"
                }
            }
        }
    }
}

// Silence unused import warnings for Switch if not used in this file yet.
#[allow(dead_code)]
fn _switch_keep() {
    let _ = Switch;
}
