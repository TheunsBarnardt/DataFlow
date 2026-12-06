use dioxus::prelude::*;
use dioxus_flow::prelude::{Edge, Node};

use crate::components::flow::{
    merge_flow_into_workflow_json, new_catalog_node, workflow_json_to_flow, FlowCanvas,
    PendingAddRequest, StudioNodeData,
};
use crate::components::layout::{MainSidebar, NavSection, WorkflowEditor};
use crate::components::node_schemas::{get_schema, sanitize_parameters};
use crate::components::panels::{
    input_for_node, merge_log_io_from_prev, ApiProjectsPanel, AuditPanel, ConversationsPanel,
    CredentialsPanel, InsightsPanel, LoginPage, NodeCatalogItem, NodeDetailsPanel, NodeUpdate,
    NodesPanel, RunsPanel, VariablesPanel, WorkflowList,
};
use crate::components::settings::{SettingsPageId, SettingsPanel, SettingsSidebar};
use crate::components::icons::{CircleAlert, CircleCheck};
use crate::components::ui::{
    Alert, AlertDescription, AlertTitle, AlertVariant, Button, PageLoader,
};
use crate::theme::Theme;

fn toast_variant(msg: &str) -> AlertVariant {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("fail")
        || lower.contains("error")
        || lower.contains("denied")
        || lower.contains("invalid")
        || lower.contains("unable")
        || lower.contains("not found")
    {
        AlertVariant::Destructive
    } else if lower.contains("complet")
        || lower.contains("saved")
        || lower.contains("created")
        || lower.contains("added")
        || lower.contains("started")
        || lower.contains("executed")
    {
        AlertVariant::Success
    } else {
        AlertVariant::Default
    }
}

fn toast_title(variant: AlertVariant) -> &'static str {
    match variant {
        AlertVariant::Destructive => "Something went wrong",
        AlertVariant::Success => "Success",
        AlertVariant::Default => "Notice",
    }
}

/// Sanitize params, resolve NDV-equivalent input, POST `/execute-node`, pin output sample.
fn spawn_execute_node(
    node_id: String,
    workflow_id: String,
    mut doc_nodes: Signal<Vec<serde_json::Value>>,
    doc_edges: Signal<Vec<serde_json::Value>>,
    mut run_logs: Signal<Vec<serde_json::Value>>,
    mut node_output_samples: Signal<std::collections::HashMap<String, serde_json::Value>>,
    mut toast: Signal<Option<String>>,
    mut details_open: Signal<bool>,
) {
    let nodes_snapshot = doc_nodes();
    let doc = nodes_snapshot.iter().find(|n| {
        n.get("id").and_then(|v| v.as_str()) == Some(node_id.as_str())
    });
    let node_name = doc
        .and_then(|n| n.get("name").and_then(|v| v.as_str()))
        .unwrap_or(node_id.as_str())
        .to_string();
    let params = doc
        .and_then(|n| n.get("parameters").cloned());
    let node_type = doc
        .and_then(|n| n.get("type").and_then(|v| v.as_str()).map(String::from));
    let sanitized = match (&node_type, &params) {
        (Some(ty), Some(p)) => {
            if let Some(schema) = get_schema(ty) {
                match sanitize_parameters(schema, p) {
                    Ok(clean) => Some(clean),
                    Err(e) => {
                        toast.set(Some(e));
                        return;
                    }
                }
            } else {
                params.clone()
            }
        }
        _ => params,
    };
    if let Some(clean) = sanitized.clone() {
        doc_nodes.with_mut(|nodes| {
            if let Some(n) = nodes.iter_mut().find(|n| {
                n.get("id").and_then(|v| v.as_str()) == Some(node_id.as_str())
            }) {
                if let Some(obj) = n.as_object_mut() {
                    obj.insert("parameters".into(), clean);
                }
            }
        });
    }
    let ty = node_type.as_deref().unwrap_or("");
    let empty_params = serde_json::Value::Object(Default::default());
    let params_for_input = sanitized.as_ref().unwrap_or(&empty_params);
    let step_input = input_for_node(
        &node_id,
        ty,
        params_for_input,
        &run_logs(),
        &node_output_samples(),
        &doc_nodes(),
        &doc_edges(),
    );
    spawn(async move {
        let mut body = serde_json::json!({
            "nodeId": node_id,
            "parameters": sanitized,
        });
        if let Some(ref input) = step_input {
            if let Some(obj) = body.as_object_mut() {
                obj.insert("input".into(), input.clone());
            }
        }
        match crate::api::post_json(
            &format!("/api/workflows/{workflow_id}/execute-node"),
            body,
        )
        .await
        {
            Ok(v) => {
                if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
                    toast.set(Some(err.to_string()));
                } else {
                    if let Some(out) = v.get("output") {
                        node_output_samples.with_mut(|m| {
                            m.insert(node_id.clone(), out.clone());
                        });
                        // NDV reads Input/Output from run_logs — write a step
                        // entry so Execute step fills both panes (samples alone
                        // only cover Output).
                        let entry = serde_json::json!({
                            "nodeId": node_id,
                            "nodeName": node_name,
                            "status": "completed",
                            "input": step_input.clone().unwrap_or(serde_json::Value::Null),
                            "output": out,
                        });
                        run_logs.with_mut(|logs| {
                            if let Some(existing) = logs.iter_mut().rev().find(|l| {
                                l.get("nodeId").and_then(|v| v.as_str()) == Some(node_id.as_str())
                            }) {
                                *existing = entry;
                            } else {
                                logs.push(entry);
                            }
                        });
                    }
                    toast.set(Some("Step executed".into()));
                    details_open.set(true);
                }
            }
            Err(e) => toast.set(Some(e)),
        }
    });
}

#[derive(Clone)]
struct SessionUser {
    name: String,
    role: String,
}

#[component]
pub fn App() -> Element {
    crate::codemirror_assets::use_asset_routes();
    crate::codemirror_assets::preload();

    let mut theme = use_signal(|| Theme::Dark);
    let mut auth_loading = use_signal(|| true);
    let mut session = use_signal(|| None::<SessionUser>);
    let mut section = use_signal(|| NavSection::Dashboard);
    let mut settings_page = use_signal(|| SettingsPageId::Profile);
    let mut collapsed = use_signal(|| false);
    let mut refresh_key = use_signal(|| 0u32);
    let mut editor_open = use_signal(|| false);
    let mut selected_id = use_signal(|| None::<String>);
    let mut api_project_id = use_signal(|| None::<String>);
    let mut workflow_name = use_signal(|| "Workflow".to_string());
    let mut workflow_doc = use_signal(|| None::<serde_json::Value>);
    let mut workflow_load_error = use_signal(|| None::<String>);
    // Ignore stale GET /api/workflows/{id} responses when the user opens another flow.
    let mut workflow_load_gen = use_signal(|| 0u64);
    let mut doc_nodes = use_signal(Vec::<serde_json::Value>::new);
    let mut doc_edges = use_signal(Vec::<serde_json::Value>::new);
    let mut flow_nodes = use_signal(Vec::<Node<StudioNodeData>>::new);
    let mut flow_edges = use_signal(Vec::<Edge>::new);
    let mut creating = use_signal(|| false);
    // Survives soft/hard workflow reloads so Agent stays open after send / canvas updates.
    let mut agent_open = use_signal(|| false);
    let mut toast = use_signal(|| None::<String>);
    let mut details_open = use_signal(|| false);
    let mut run_logs = use_signal(Vec::<serde_json::Value>::new);
    // Latest run id for NDV step I/O hydration (lean `/api/runs/:id` omits payloads).
    let mut active_run_id = use_signal(|| None::<String>);
    let mut pending_add = use_signal(|| None::<PendingAddRequest>);
    let mut open_nodes_tick = use_signal(|| 0u32);
    let mut node_output_samples = use_signal(std::collections::HashMap::<String, serde_json::Value>::new);

    // Web builds talk to a remote engine; always show login (env is unavailable in WASM).
    #[cfg(feature = "web")]
    let auth_disabled = false;
    #[cfg(feature = "desktop")]
    let auth_disabled = std::env::var("BOTFLOW_AUTH_DISABLED")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    use_effect(move || {
        spawn(async move {
            if auth_disabled {
                session.set(Some(SessionUser {
                    name: "local".into(),
                    role: "admin".into(),
                }));
            } else {
                // WASM fetch has no client timeout — a hung /api/me left the
                // whole studio on PageLoader "Loading…" forever.
                let me = crate::platform_sleep::with_timeout_result(
                    std::time::Duration::from_secs(20),
                    "Timed out checking session — is the engine running on :8788?".into(),
                    crate::api::get_json("/api/me"),
                )
                .await;
                if let Ok(me) = me {
                    // /api/me returns { user: { username, role, ... } }
                    let u = me.get("user").unwrap_or(&me);
                    let name = u
                        .get("username")
                        .or_else(|| u.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("user")
                        .to_string();
                    let role = u
                        .get("role")
                        .and_then(|v| v.as_str())
                        .or_else(|| {
                            u.get("instanceRoleIds")
                                .and_then(|v| v.as_array())
                                .and_then(|a| a.first())
                                .and_then(|v| v.as_str())
                        })
                        .unwrap_or("user")
                        .to_string();
                    session.set(Some(SessionUser { name, role }));
                }
            }
            auth_loading.set(false);
        });
    });

    let mut reload_workflow = move |id: String| {
        let loaded_id = workflow_doc().as_ref().and_then(|w| {
            w.get("_id")
                .or_else(|| w.get("id"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        });
        // Soft reload only when the editor is *already* open on this workflow
        // (agent send / update_workflow). Callers that open from a list must
        // leave editor_open false until after reload_workflow, otherwise a
        // closed→reopen of the same id looks soft and keeps stale run overlays.
        let soft = editor_open() && loaded_id.as_deref() == Some(id.as_str());
        let gen = {
            let next = workflow_load_gen() + 1;
            workflow_load_gen.set(next);
            next
        };
        workflow_load_error.set(None);
        if !soft {
            // Show the canvas when opening a workflow (e.g. API method row) —
            // do not auto-open the first node's editor or the add-node picker.
            details_open.set(false);
            pending_add.set(None);
            workflow_doc.set(None);
            flow_nodes.set(vec![]);
            flow_edges.set(vec![]);
            doc_nodes.set(vec![]);
            doc_edges.set(vec![]);
            run_logs.set(vec![]);
            active_run_id.set(None);
            node_output_samples.set(Default::default());
            workflow_name.set("Loading…".into());
        }
        spawn(async move {
            let result = crate::platform_sleep::with_timeout_result(
                std::time::Duration::from_secs(20),
                "Timed out loading workflow — is the engine running on :8788?".into(),
                crate::api::get_json(&format!("/api/workflows/{id}")),
            )
            .await;
            if workflow_load_gen() != gen {
                return;
            }
            match result {
                Ok(v) => {
                    let wf = v.get("workflow").cloned().unwrap_or(v);
                    let name = wf
                        .get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or("Workflow")
                        .to_string();
                    workflow_name.set(name);
                    let nodes = wf
                        .get("nodes")
                        .and_then(|n| n.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let edges = wf
                        .get("edges")
                        .and_then(|n| n.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let (fnodes, fedges) = workflow_json_to_flow(&nodes, &edges);
                    doc_nodes.set(nodes);
                    doc_edges.set(edges);
                    flow_nodes.set(fnodes);
                    flow_edges.set(fedges);
                    workflow_load_error.set(None);
                    workflow_doc.set(Some(wf));
                }
                Err(e) => {
                    // Hard open cleared workflow_doc — surface the error instead of
                    // spinning forever on "Loading workflow…". Also surface when a
                    // soft reload fails after the canvas was cleared by a newer open.
                    if !soft || workflow_doc().is_none() {
                        workflow_load_error.set(Some(e.clone()));
                        workflow_name.set("Workflow".into());
                    }
                    toast.set(Some(e));
                }
            }
        });
    };

    let theme_class = theme().as_class();
    let root_class = format!("flex h-screen w-screen overflow-hidden bg-background text-foreground {theme_class}");

    use_effect(move || {
        let class = theme().as_class();
        document::eval(&format!(
            r#"document.documentElement.classList.toggle('dark', {0});
               document.body.classList.toggle('dark', {0});
               document.documentElement.style.height='100%';
               document.body.style.height='100%';
               document.body.style.margin='0';"#,
            class == "dark"
        ));
    });

    use_effect(move || {
        let Some(msg) = toast() else { return };
        spawn(async move {
            crate::platform_sleep::sleep(std::time::Duration::from_secs(4)).await;
            if toast.peek().as_ref() == Some(&msg) {
                toast.set(None);
            }
        });
    });

    if auth_loading() {
        return rsx! {
            style { dangerous_inner_html: crate::styles::STUDIO_CSS }
            div { class: "{root_class}",
                PageLoader { label: "Loading…" }
            }
        };
    }

    if session().is_none() {
        return rsx! {
            style { dangerous_inner_html: crate::styles::STUDIO_CSS }
            div { class: "{root_class} items-center justify-center",
                LoginPage {
                    theme: theme(),
                    on_logged_in: move |(name, role)| {
                        // Fresh session: never keep the previous principal's
                        // canvas, run overlays, or selected workflow.
                        editor_open.set(false);
                        agent_open.set(false);
                        selected_id.set(None);
                        api_project_id.set(None);
                        workflow_doc.set(None);
                        workflow_name.set("Workflow".into());
                        flow_nodes.set(vec![]);
                        flow_edges.set(vec![]);
                        doc_nodes.set(vec![]);
                        doc_edges.set(vec![]);
                        run_logs.set(vec![]);
                        active_run_id.set(None);
                        node_output_samples.set(Default::default());
                        details_open.set(false);
                        pending_add.set(None);
                        section.set(NavSection::Dashboard);
                        session.set(Some(SessionUser { name, role }));
                    }
                }
            }
        };
    }

    let user = session().unwrap();
    let actor_name = user.name.clone();
    let role = user.role.clone();
    let in_settings = section() == NavSection::Settings;
    let show_editor = (section() == NavSection::Workflows || section() == NavSection::Apis)
        && editor_open()
        && selected_id().is_some();

    rsx! {
        style { dangerous_inner_html: crate::styles::STUDIO_CSS }
        div {
            class: "{root_class}",
            if in_settings {
                SettingsSidebar {
                    page: settings_page(),
                    is_admin: role == "admin",
                    on_select: move |p| settings_page.set(p),
                    on_back: move |_| {
                        section.set(NavSection::Dashboard);
                        editor_open.set(false);
                        agent_open.set(false);
                    },
                }
            } else {
                MainSidebar {
                    section: section(),
                    collapsed: collapsed(),
                    theme: theme(),
                    actor_name: actor_name.clone(),
                    role: role.clone(),
                    on_navigate: move |s| {
                        section.set(s);
                        if s == NavSection::Apis {
                            // Sidebar → list; keep selection only when Back from editor.
                            api_project_id.set(None);
                            editor_open.set(false);
                            agent_open.set(false);
                        } else if s == NavSection::Workflows {
                            // Leaving an API endpoint canvas must not keep Projects
                            // stuck on "Loading workflow…".
                            editor_open.set(false);
                            agent_open.set(false);
                        } else {
                            editor_open.set(false);
                            agent_open.set(false);
                        }
                    },
                    on_new_workflow: move |_| {
                        creating.set(true);
                        agent_open.set(false);
                        // Empty canvas only — never auto-open the node picker.
                        pending_add.set(None);
                        spawn(async move {
                            let body = serde_json::json!({ "name": "My workflow" });
                            match crate::api::post_json("/api/workflows", body).await {
                                Ok(v) => {
                                    let id = v
                                        .get("workflow")
                                        .and_then(|w| w.get("_id").or_else(|| w.get("id")))
                                        .and_then(|x| x.as_str())
                                        .map(String::from);
                                    refresh_key.with_mut(|k| *k += 1);
                                    if let Some(id) = id {
                                        selected_id.set(Some(id.clone()));
                                        section.set(NavSection::Workflows);
                                        // Hard open: reload while editor_open is still false.
                                        reload_workflow(id);
                                        editor_open.set(true);
                                    }
                                    toast.set(Some("Workflow created".into()));
                                }
                                Err(e) => toast.set(Some(e)),
                            }
                            creating.set(false);
                        });
                    },
                    on_toggle_collapse: move |_| collapsed.with_mut(|v| *v = !*v),
                    on_toggle_theme: move |_| theme.with_mut(|t| *t = t.toggle()),
                    on_profile: move |_| {
                        settings_page.set(SettingsPageId::Profile);
                        section.set(NavSection::Settings);
                        editor_open.set(false);
                    },
                    on_open_settings: move |page: SettingsPageId| {
                        settings_page.set(page);
                        section.set(NavSection::Settings);
                        editor_open.set(false);
                    },
                    on_logout: move |_| {
                        crate::api::set_auth_token(None);
                        crate::api::set_refresh_token(None);
                        session.set(None);
                        section.set(NavSection::Dashboard);
                        // Drop canvas + run overlays so the next login never
                        // inherits another user's last execution state.
                        editor_open.set(false);
                        agent_open.set(false);
                        selected_id.set(None);
                        api_project_id.set(None);
                        workflow_doc.set(None);
                        workflow_load_error.set(None);
                        workflow_name.set("Workflow".into());
                        flow_nodes.set(vec![]);
                        flow_edges.set(vec![]);
                        doc_nodes.set(vec![]);
                        doc_edges.set(vec![]);
                        run_logs.set(vec![]);
                        active_run_id.set(None);
                        node_output_samples.set(Default::default());
                        details_open.set(false);
                        pending_add.set(None);
                    },
                }
            }

            div { class: "flex min-h-0 min-w-0 flex-1 flex-col",
                if show_editor {
                    // Only unmount when there is no doc yet. Soft reload (agent send /
                    // canvas update) keeps workflow_doc so Agent stays mounted.
                    if let Some(message) = workflow_load_error() {
                        div { class: "flex h-full flex-col items-center justify-center gap-4 p-8 text-center",
                            p { class: "max-w-md text-sm text-destructive", "{message}" }
                            Button {
                                class: Some("min-w-28".into()),
                                onclick: move |_| {
                                    workflow_load_error.set(None);
                                    editor_open.set(false);
                                    selected_id.set(None);
                                    workflow_doc.set(None);
                                },
                                "Back"
                            }
                        }
                    } else if workflow_doc().is_none() {
                        PageLoader { label: "Loading workflow…" }
                    } else if let Some(id) = selected_id() {
                        WorkflowEditor {
                            workflow_id: id.clone(),
                            workflow_name,
                            flow_nodes,
                            flow_edges,
                            agent_open,
                            list_label: if section() == NavSection::Apis {
                                "API Projects".to_string()
                            } else {
                                "Projects".to_string()
                            },
                            refresh_key: refresh_key(),
                            on_back: move |_| {
                                editor_open.set(false);
                                agent_open.set(false);
                                if section() == NavSection::Apis {
                                    // Keep api_project_id so detail view restores.
                                }
                            },
                            on_reload: Some(EventHandler::new(move |_| {
                                if let Some(id) = selected_id() {
                                    reload_workflow(id);
                                }
                            })),
                            on_save: move |_| {
                                let id = selected_id().unwrap_or_default();
                                let name = workflow_name();
                                let (nodes, edges) = merge_flow_into_workflow_json(
                                    doc_nodes(),
                                    doc_edges(),
                                    &flow_nodes(),
                                    &flow_edges(),
                                );
                                doc_nodes.set(nodes.clone());
                                doc_edges.set(edges.clone());
                                let mut body = workflow_doc().unwrap_or_else(|| serde_json::json!({}));
                                if let Some(obj) = body.as_object_mut() {
                                    obj.insert("name".into(), serde_json::Value::String(name));
                                    obj.insert(
                                        "nodes".into(),
                                        serde_json::Value::Array(nodes),
                                    );
                                    obj.insert(
                                        "edges".into(),
                                        serde_json::Value::Array(edges),
                                    );
                                    // Server expects WorkflowDoc; keep id out of replace payload noise.
                                    obj.remove("_id");
                                }
                                spawn(async move {
                                    match crate::api::put_json(
                                        &format!("/api/workflows/{id}"),
                                        body,
                                    )
                                    .await
                                    {
                                        Ok(v) => {
                                            if let Some(wf) =
                                                v.get("workflow").cloned().or(Some(v))
                                            {
                                                workflow_doc.set(Some(wf));
                                            }
                                            toast.set(Some("Saved".into()));
                                        }
                                        Err(e) => toast.set(Some(e)),
                                    }
                                });
                            },
                            on_run: move |input: serde_json::Value| {
                                let id = selected_id().unwrap_or_default();
                                // Persist graph before run so executions match the canvas.
                                let name = workflow_name();
                                let (nodes, edges) = merge_flow_into_workflow_json(
                                    doc_nodes(),
                                    doc_edges(),
                                    &flow_nodes(),
                                    &flow_edges(),
                                );
                                doc_nodes.set(nodes.clone());
                                doc_edges.set(edges.clone());
                                let mut body = workflow_doc().unwrap_or_else(|| serde_json::json!({}));
                                if let Some(obj) = body.as_object_mut() {
                                    obj.insert("name".into(), serde_json::Value::String(name));
                                    obj.insert(
                                        "nodes".into(),
                                        serde_json::Value::Array(nodes),
                                    );
                                    obj.insert(
                                        "edges".into(),
                                        serde_json::Value::Array(edges),
                                    );
                                    obj.remove("_id");
                                }
                                spawn(async move {
                                    toast.set(Some("Starting run…".into()));
                                    let _ = crate::api::put_json(
                                        &format!("/api/workflows/{id}"),
                                        body,
                                    )
                                    .await;
                                    match crate::api::post_json(
                                        &format!("/api/workflows/{id}/run"),
                                        serde_json::json!({ "input": input }),
                                    )
                                    .await
                                    {
                                        Ok(started) => {
                                            refresh_key.with_mut(|k| *k += 1);
                                            toast.set(Some("Run started".into()));
                                            // /run returns immediately (queued). Poll until the
                                            // scheduler finishes so canvas overlays don't stick on "…".
                                            let run_id = started
                                                .get("run")
                                                .and_then(|r| r.get("_id").or_else(|| r.get("id")))
                                                .and_then(|v| v.as_str())
                                                .map(str::to_string);
                                            if let Some(ref rid) = run_id {
                                                active_run_id.set(Some(rid.clone()));
                                            }
                                            if let Some(logs) = started
                                                .get("run")
                                                .and_then(|r| r.get("logs"))
                                                .and_then(|l| l.as_array())
                                                .cloned()
                                            {
                                                run_logs.set(logs);
                                            }
                                            if let Some(run_id) = run_id {
                                                let mut last_fingerprint = String::new();
                                                // Parallel sub-workflows often exceed 20s; keep
                                                // polling so Execute nodes get ✓ / ✗ overlays.
                                                for _ in 0..900 {
                                                    crate::platform_sleep::sleep(
                                                        std::time::Duration::from_millis(500),
                                                    )
                                                    .await;
                                                    let Ok(detail) = crate::api::get_json(
                                                        &format!("/api/runs/{run_id}"),
                                                    )
                                                    .await
                                                    else {
                                                        continue;
                                                    };
                                                    let run = detail.get("run").unwrap_or(&detail);
                                                    let status = run
                                                        .get("status")
                                                        .and_then(|s| s.as_str())
                                                        .unwrap_or("")
                                                        .to_string();
                                                    if let Some(logs) = run
                                                        .get("logs")
                                                        .and_then(|l| l.as_array())
                                                        .cloned()
                                                    {
                                                        // Fingerprint statuses so we only push
                                                        // signal updates when overlays change
                                                        // (avoids UI jank during parallel waits).
                                                        let fingerprint: String = logs
                                                            .iter()
                                                            .map(|l| {
                                                                format!(
                                                                    "{}:{}",
                                                                    l.get("nodeId")
                                                                        .and_then(|v| v.as_str())
                                                                        .unwrap_or(""),
                                                                    l.get("status")
                                                                        .and_then(|v| v.as_str())
                                                                        .unwrap_or("")
                                                                )
                                                            })
                                                            .collect::<Vec<_>>()
                                                            .join("|");
                                                        if fingerprint != last_fingerprint {
                                                            last_fingerprint = fingerprint;
                                                            let prev = run_logs();
                                                            let merged: Vec<serde_json::Value> = logs
                                                                .into_iter()
                                                                .map(|log| {
                                                                    merge_log_io_from_prev(log, &prev)
                                                                })
                                                                .collect();
                                                            run_logs.set(merged);
                                                        }
                                                    }
                                                    if matches!(
                                                        status.as_str(),
                                                        "completed"
                                                            | "failed"
                                                            | "cancelled"
                                                            | "canceled"
                                                    ) {
                                                        refresh_key.with_mut(|k| *k += 1);
                                                        if status == "failed" {
                                                            let err = run
                                                                .get("error")
                                                                .and_then(|e| e.as_str())
                                                                .unwrap_or("Run failed");
                                                            toast.set(Some(err.to_string()));
                                                        } else if status == "completed" {
                                                            toast.set(Some("Run completed".into()));
                                                        }
                                                        break;
                                                    }
                                                }
                                            }
                                        }
                                        Err(e) => toast.set(Some(e)),
                                    }
                                });
                            },
                            on_add_node: move |item: NodeCatalogItem| {
                                let idx = doc_nodes().len();
                                let pending = pending_add();
                                let connect_from = pending
                                    .as_ref()
                                    .and_then(|p| p.connect_from.clone());
                                let source_handle = pending
                                    .as_ref()
                                    .and_then(|p| p.source_handle.clone());
                                let source_pos = connect_from.as_ref().and_then(|sid| {
                                    flow_nodes().iter().find(|n| n.id == *sid).map(|n| {
                                        (n.position.x, n.position.y)
                                    })
                                });
                                let (raw, flow, edge) = new_catalog_node(
                                    &item.node_type,
                                    &item.label,
                                    idx,
                                    connect_from.as_deref(),
                                    source_handle.as_deref(),
                                    source_pos,
                                );
                                doc_nodes.with_mut(|n| n.push(raw));
                                flow_nodes.with_mut(|n| {
                                    for node in n.iter_mut() {
                                        node.selected = false;
                                    }
                                    let mut flow = flow;
                                    flow.selected = true;
                                    n.push(flow);
                                });
                                if let Some(e) = edge {
                                    flow_edges.with_mut(|es| es.push(e));
                                }
                                pending_add.set(None);
                                details_open.set(true);
                                toast.set(Some(format!("Added {}", item.label)));
                                // Persist immediately so a later server sync cannot wipe the new node.
                                let id = selected_id().unwrap_or_default();
                                let name = workflow_name();
                                let (nodes, edges) = merge_flow_into_workflow_json(
                                    doc_nodes(),
                                    doc_edges(),
                                    &flow_nodes(),
                                    &flow_edges(),
                                );
                                doc_nodes.set(nodes.clone());
                                doc_edges.set(edges.clone());
                                let mut body = workflow_doc().unwrap_or_else(|| serde_json::json!({}));
                                if let Some(obj) = body.as_object_mut() {
                                    obj.insert("name".into(), serde_json::Value::String(name));
                                    obj.insert("nodes".into(), serde_json::Value::Array(nodes));
                                    obj.insert("edges".into(), serde_json::Value::Array(edges));
                                    obj.remove("_id");
                                }
                                spawn(async move {
                                    let _ = crate::api::put_json(
                                        &format!("/api/workflows/{id}"),
                                        body,
                                    )
                                    .await;
                                });
                            },
                            workflow_doc,
                            doc_nodes,
                            doc_edges,
                            on_toast: move |msg: String| toast.set(Some(msg)),
                            on_open_workflow: move |new_id: String| {
                            // Keep Agent open when the chat opens/creates another canvas.
                            // Hard-open order: reload before editor_open so soft-reload
                            // detection doesn't keep a stale canvas.
                            selected_id.set(Some(new_id.clone()));
                            reload_workflow(new_id);
                            editor_open.set(true);
                            refresh_key.with_mut(|k| *k += 1);
                        },
                            on_open_child_run: move |(wf_id, run_id): (String, String)| {
                                selected_id.set(Some(wf_id.clone()));
                                active_run_id.set(Some(run_id.clone()));
                                reload_workflow(wf_id);
                                editor_open.set(true);
                                refresh_key.with_mut(|k| *k += 1);
                                spawn(async move {
                                    if let Ok(detail) =
                                        crate::api::get_json(&format!("/api/runs/{run_id}")).await
                                    {
                                        let run = detail.get("run").unwrap_or(&detail);
                                        if let Some(logs) = run
                                            .get("logs")
                                            .and_then(|l| l.as_array())
                                            .cloned()
                                        {
                                            run_logs.set(logs);
                                        }
                                    }
                                });
                            },
                            run_logs,
                            active_run_id,
                            open_nodes_tick,
                            pending_add,
                            canvas: rsx! {
                                FlowCanvas {
                                    nodes: flow_nodes,
                                    edges: flow_edges,
                                    doc_nodes,
                                    run_logs,
                                    fit_view: true,
                                    on_node_select: move |id: Option<String>| {
                                        if let Some(id) = id {
                                            flow_nodes.with_mut(|nodes| {
                                                for n in nodes.iter_mut() {
                                                    n.selected = n.id == id;
                                                }
                                            });
                                            details_open.set(true);
                                        } else {
                                            flow_nodes.with_mut(|nodes| {
                                                for n in nodes.iter_mut() {
                                                    n.selected = false;
                                                }
                                            });
                                        }
                                    },
                                    on_request_add: move |req: PendingAddRequest| {
                                        pending_add.set(Some(req));
                                        open_nodes_tick.with_mut(|t| *t += 1);
                                    },
                                    on_execute_node: move |node_id: String| {
                                        spawn_execute_node(
                                            node_id,
                                            selected_id().unwrap_or_default(),
                                            doc_nodes,
                                            doc_edges,
                                            run_logs,
                                            node_output_samples,
                                            toast,
                                            details_open,
                                        );
                                    },
                                    on_toast: move |msg: String| toast.set(Some(msg)),
                                }
                            },
                            details: Some(rsx! {
                                NodeDetailsPanel {
                                    flow_nodes,
                                    doc_nodes,
                                    doc_edges,
                                    run_logs,
                                    active_run_id,
                                    node_samples: node_output_samples,
                                    workflow_id: selected_id(),
                                    workflow_enabled: workflow_doc()
                                        .as_ref()
                                        .map(|wf| crate::components::panels::json_bool(wf, "enabled", false))
                                        .unwrap_or(false),
                                    on_toast: move |msg: String| toast.set(Some(msg)),
                                    on_pin_sample: move |(node_id, sample): (String, serde_json::Value)| {
                                        node_output_samples.with_mut(|m| {
                                            m.insert(node_id, sample);
                                        });
                                    },
                                    on_execute_node: move |node_id: String| {
                                        spawn_execute_node(
                                            node_id,
                                            selected_id().unwrap_or_default(),
                                            doc_nodes,
                                            doc_edges,
                                            run_logs,
                                            node_output_samples,
                                            toast,
                                            details_open,
                                        );
                                    },
                                    on_close: move |_| details_open.set(false),
                                    on_param_error: move |msg: String| toast.set(Some(msg)),
                                    on_update: move |upd: NodeUpdate| {
                                        if upd.delete {
                                            let id = upd.id.clone();
                                            doc_nodes.with_mut(|nodes| {
                                                nodes.retain(|n| {
                                                    n.get("id").and_then(|v| v.as_str()) != Some(id.as_str())
                                                });
                                            });
                                            flow_nodes.with_mut(|nodes| {
                                                nodes.retain(|n| n.id != id);
                                            });
                                            flow_edges.with_mut(|edges| {
                                                edges.retain(|e| e.source != id && e.target != id);
                                            });
                                            return;
                                        }
                                        if let Some(name) = &upd.name {
                                            let id = upd.id.clone();
                                            let name = name.clone();
                                            flow_nodes.with_mut(|nodes| {
                                                if let Some(n) = nodes.iter_mut().find(|n| n.id == id) {
                                                    n.label = name.clone();
                                                }
                                            });
                                            doc_nodes.with_mut(|nodes| {
                                                if let Some(n) = nodes.iter_mut().find(|n| {
                                                    n.get("id").and_then(|v| v.as_str()) == Some(id.as_str())
                                                }) {
                                                    if let Some(obj) = n.as_object_mut() {
                                                        obj.insert(
                                                            "name".into(),
                                                            serde_json::Value::String(name),
                                                        );
                                                    }
                                                }
                                            });
                                        }
                                        let patches: Vec<(String, serde_json::Value)> = {
                                            let mut list = Vec::new();
                                            if let Some((key, value)) = &upd.parameter_patch {
                                                list.push((key.clone(), value.clone()));
                                            }
                                            if let Some(multi) = &upd.parameter_patches {
                                                list.extend(multi.iter().cloned());
                                            }
                                            list
                                        };
                                        if !patches.is_empty() {
                                            let id = upd.id.clone();
                                            doc_nodes.with_mut(|nodes| {
                                                if let Some(n) = nodes.iter_mut().find(|n| {
                                                    n.get("id").and_then(|v| v.as_str())
                                                        == Some(id.as_str())
                                                }) {
                                                    if let Some(obj) = n.as_object_mut() {
                                                        let params = obj
                                                            .entry("parameters".to_string())
                                                            .or_insert_with(|| {
                                                                serde_json::json!({})
                                                            });
                                                        if let Some(p) = params.as_object_mut() {
                                                            for (key, value) in &patches {
                                                                if value.is_null() {
                                                                    p.remove(key);
                                                                } else {
                                                                    p.insert(
                                                                        key.clone(),
                                                                        value.clone(),
                                                                    );
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            });
                                        }
                                        if let Some(parameters) = &upd.parameters {
                                            let id = upd.id.clone();
                                            let parameters = parameters.clone();
                                            doc_nodes.with_mut(|nodes| {
                                                if let Some(n) = nodes.iter_mut().find(|n| {
                                                    n.get("id").and_then(|v| v.as_str()) == Some(id.as_str())
                                                }) {
                                                    if let Some(obj) = n.as_object_mut() {
                                                        obj.insert("parameters".into(), parameters);
                                                    }
                                                }
                                            });
                                        }
                                        if let Some(settings) = &upd.settings {
                                            let id = upd.id.clone();
                                            let settings = settings.clone();
                                            let disabled = settings
                                                .get("disabled")
                                                .and_then(|v| v.as_bool())
                                                .unwrap_or(false);
                                            flow_nodes.with_mut(|nodes| {
                                                if let Some(n) = nodes.iter_mut().find(|n| n.id == id) {
                                                    n.data.disabled = disabled;
                                                }
                                            });
                                            doc_nodes.with_mut(|nodes| {
                                                if let Some(n) = nodes.iter_mut().find(|n| {
                                                    n.get("id").and_then(|v| v.as_str()) == Some(id.as_str())
                                                }) {
                                                    if let Some(obj) = n.as_object_mut() {
                                                        obj.insert("settings".into(), settings);
                                                    }
                                                }
                                            });
                                        }
                                    },
                                }
                            }),
                            details_open: details_open(),
                        }
                    }
                }

                if !show_editor && section() == NavSection::Dashboard {
                    ConversationsPanel {
                        refresh_key: refresh_key(),
                        on_open_workflow: move |id: String| {
                            agent_open.set(false);
                            selected_id.set(Some(id.clone()));
                            section.set(NavSection::Workflows);
                            reload_workflow(id);
                            editor_open.set(true);
                        },
                        on_open_api_project: move |id: String| {
                            agent_open.set(false);
                            editor_open.set(false);
                            api_project_id.set(Some(id));
                            section.set(NavSection::Apis);
                        },
                        on_create_workflow: move |_| {
                            creating.set(true);
                            agent_open.set(false);
                            pending_add.set(None);
                            spawn(async move {
                                let body = serde_json::json!({ "name": "My workflow" });
                                match crate::api::post_json("/api/workflows", body).await {
                                    Ok(v) => {
                                        let id = v
                                            .get("workflow")
                                            .and_then(|w| w.get("_id").or_else(|| w.get("id")))
                                            .and_then(|x| x.as_str())
                                            .map(String::from);
                                        refresh_key.with_mut(|k| *k += 1);
                                        if let Some(id) = id {
                                            selected_id.set(Some(id.clone()));
                                            section.set(NavSection::Workflows);
                                            reload_workflow(id);
                                            editor_open.set(true);
                                        }
                                        toast.set(Some("Workflow created".into()));
                                    }
                                    Err(e) => toast.set(Some(e)),
                                }
                                creating.set(false);
                            });
                        },
                        on_create_api_project: move |_| {
                            agent_open.set(false);
                            spawn(async move {
                                let body = serde_json::json!({
                                    "name": "New API",
                                    "version": "v1",
                                });
                                match crate::api::post_json("/api/api-projects", body).await {
                                    Ok(v) => {
                                        let id = v
                                            .get("project")
                                            .and_then(|p| p.get("_id").or_else(|| p.get("id")))
                                            .and_then(|x| x.as_str())
                                            .map(String::from);
                                        refresh_key.with_mut(|k| *k += 1);
                                        if let Some(id) = id {
                                            api_project_id.set(Some(id));
                                            section.set(NavSection::Apis);
                                            editor_open.set(false);
                                        }
                                        toast.set(Some("API project created".into()));
                                    }
                                    Err(e) => toast.set(Some(e)),
                                }
                            });
                        },
                    }
                }

                if !show_editor && section() == NavSection::Workflows {
                    WorkflowList {
                        refresh_key: refresh_key(),
                        creating: creating(),
                        exclude_api: true,
                        on_open: move |id: String| {
                            agent_open.set(false);
                            selected_id.set(Some(id.clone()));
                            reload_workflow(id);
                            editor_open.set(true);
                        },
                        on_create: move |_| {
                            creating.set(true);
                            agent_open.set(false);
                            pending_add.set(None);
                            spawn(async move {
                                let body = serde_json::json!({ "name": "My workflow" });
                                match crate::api::post_json("/api/workflows", body).await {
                                    Ok(v) => {
                                        refresh_key.with_mut(|k| *k += 1);
                                        if let Some(id) = v
                                            .get("workflow")
                                            .and_then(|w| w.get("_id").or_else(|| w.get("id")))
                                            .and_then(|x| x.as_str())
                                        {
                                            selected_id.set(Some(id.to_string()));
                                            reload_workflow(id.to_string());
                                            editor_open.set(true);
                                        }
                                    }
                                    Err(e) => toast.set(Some(e)),
                                }
                                creating.set(false);
                            });
                        },
                        on_toggle_enabled: move |(id, enabled): (String, bool)| {
                            spawn(async move {
                                match crate::api::set_workflow_enabled(&id, enabled).await {
                                    Ok(_) => refresh_key.with_mut(|k| *k += 1),
                                    Err(e) => {
                                        toast.set(Some(e));
                                        refresh_key.with_mut(|k| *k += 1);
                                    }
                                }
                            });
                        },
                    }
                }

                if !show_editor && section() == NavSection::Apis {
                    ApiProjectsPanel {
                        selected_project_id: api_project_id(),
                        on_selected_project_id_change: Some(EventHandler::new(move |id| {
                            api_project_id.set(id);
                        })),
                        on_open_workflow: move |id: String| {
                            agent_open.set(false);
                            selected_id.set(Some(id.clone()));
                            section.set(NavSection::Apis);
                            reload_workflow(id);
                            editor_open.set(true);
                        },
                    }
                }

                if section() == NavSection::Variables {
                    VariablesPanel {}
                }
                if section() == NavSection::Credentials {
                    CredentialsPanel {}
                }
                if section() == NavSection::Nodes {
                    NodesPanel {
                        can_add: false,
                        on_add_node: None,
                    }
                }
                if section() == NavSection::Runs {
                    div { class: "h-full p-3",
                        div { class: "h-full overflow-hidden rounded-lg border",
                            RunsPanel { refresh_key: refresh_key() }
                        }
                    }
                }
                if section() == NavSection::Insights {
                    div { class: "h-full p-3",
                        div { class: "h-full overflow-hidden rounded-lg border",
                            InsightsPanel { refresh_key: refresh_key() }
                        }
                    }
                }
                if section() == NavSection::Audit {
                    div { class: "h-full p-3",
                        div { class: "h-full overflow-hidden rounded-lg border",
                            AuditPanel {
                                refresh_key: refresh_key(),
                                actor_name: actor_name.clone(),
                            }
                        }
                    }
                }
                if in_settings {
                    SettingsPanel {
                        page: settings_page(),
                        is_admin: role == "admin",
                        on_navigate: move |p| settings_page.set(p),
                    }
                }
            }

            if let Some(msg) = toast() {
                {
                    let variant = toast_variant(&msg);
                    let title = toast_title(variant);
                    rsx! {
                        div {
                            class: "fixed bottom-4 right-4 z-[80] w-[min(100vw-2rem,22rem)] shadow-2xl",
                            onclick: move |_| toast.set(None),
                            Alert {
                                variant,
                                class: Some("bg-card cursor-pointer".into()),
                                if variant == AlertVariant::Destructive {
                                    CircleAlert { class: Some("size-4".into()) }
                                } else if variant == AlertVariant::Success {
                                    CircleCheck { class: Some("size-4".into()) }
                                }
                                AlertTitle { "{title}" }
                                AlertDescription { "{msg}" }
                            }
                        }
                    }
                }
            }
        }
    }
}
