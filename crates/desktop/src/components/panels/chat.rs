use dioxus::prelude::*;

use crate::components::icons::{
    ArrowUp, Bot, ChevronDown, ChevronLeft, FileText, Folder, Globe, History, PanelRight,
    Paperclip, Pencil, Search, Trash2, Wrench, X,
};
use crate::components::panels::mcp_app_frame::{table_from_tool_content, McpAppFrame};
use crate::components::panels::{json_id, json_string};
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Attachment, AttachmentAction, AttachmentActions,
    AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle, Avatar,
    AvatarFallback, Badge, BadgeVariant, Bubble, BubbleContent, BubbleVariant, Button, ButtonSize,
    ButtonVariant, Card, CardContent, CardDescription, CardFooter, CardHeader, CardSize,
    CardTitle, InputGroupButton, InputGroupButtonSize, InputPrompt, InputPromptFooter,
    InputPromptSubmit, InputPromptTextarea, InputPromptTools, Marker, MarkerContent, MarkerIcon,
    MarkerVariant, Message, MessageAlign, MessageAvatar, MessageContent, MessageHeader,
    ResizableHandle, ResizableOrientation, ResizablePanel, ResizablePanelGroup, Separator,
    SeparatorOrientation, Spinner,
};

#[derive(Clone, Debug)]
struct ChatMessage {
    id: String,
    role: String,
    content: String,
    tool_name: Option<String>,
}

#[derive(Clone, Debug)]
enum Turn {
    User { message: ChatMessage },
    Assistant {
        tools: Vec<ChatMessage>,
        message: Option<ChatMessage>,
    },
}

#[derive(Clone, Debug)]
struct HistoryGroup {
    label: String,
    items: Vec<serde_json::Value>,
}

fn parse_chat_message(v: &serde_json::Value) -> ChatMessage {
    ChatMessage {
        id: v
            .get("id")
            .map(json_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "msg".into()),
        role: v.get("role").map(json_string).unwrap_or_default(),
        content: v.get("content").map(json_string).unwrap_or_default(),
        tool_name: v
            .get("toolName")
            .map(json_string)
            .filter(|s| !s.is_empty()),
    }
}

fn group_turns(messages: &[serde_json::Value]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    let mut tools: Vec<ChatMessage> = Vec::new();

    for v in messages {
        let message = parse_chat_message(v);
        match message.role.as_str() {
            "user" => {
                tools.clear();
                turns.push(Turn::User { message });
            }
            "tool" => tools.push(message),
            "assistant" => {
                turns.push(Turn::Assistant {
                    tools: std::mem::take(&mut tools),
                    message: Some(message),
                });
            }
            _ => {}
        }
    }

    if !tools.is_empty() {
        turns.push(Turn::Assistant {
            tools,
            message: None,
        });
    }

    turns
}

fn format_tool_title(name: Option<&str>) -> String {
    match name {
        Some(n) if !n.is_empty() => format!("Ran {n}"),
        _ => "Ran a tool".into(),
    }
}

fn format_tool_result(content: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(content) {
        Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_else(|_| content.to_string()),
        Err(_) => content.to_string(),
    }
}

fn looks_like_workflow_json(content: &str) -> bool {
    let t = content.trim();
    (t.starts_with('{') && t.contains("\"nodes\""))
        || (t.contains("```") && t.contains("\"nodes\""))
}

fn parse_iso(iso: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc))
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%S%.3fZ")
                .ok()
                .map(|ndt| ndt.and_utc())
        })
}

fn relative_time(iso: &str) -> String {
    let Some(ts) = parse_iso(iso) else {
        return String::new();
    };
    let diff = chrono::Utc::now().signed_duration_since(ts);
    if diff.num_seconds() < 0 {
        return String::new();
    }
    let minutes = diff.num_minutes();
    if minutes < 1 {
        return "now".into();
    }
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if days < 7 {
        return format!("{days}d");
    }
    format!("{}w", days / 7)
}

fn history_group_label(iso: Option<&str>) -> &'static str {
    let Some(iso) = iso else {
        return "Earlier";
    };
    let Some(ts) = parse_iso(iso) else {
        return "Earlier";
    };
    let date = ts.with_timezone(&chrono::Local).date_naive();
    let today = chrono::Local::now().date_naive();
    let yesterday = today - chrono::Days::new(1);
    if date == today {
        "Today"
    } else if date == yesterday {
        "Yesterday"
    } else {
        "Earlier"
    }
}

fn build_history_groups(history: &[serde_json::Value]) -> Vec<HistoryGroup> {
    let mut groups: Vec<HistoryGroup> = Vec::new();
    for item in history {
        let iso = item
            .get("updatedAt")
            .or_else(|| item.get("createdAt"))
            .map(json_string);
        let label = history_group_label(iso.as_deref()).to_string();
        if let Some(last) = groups.last_mut() {
            if last.label == label {
                last.items.push(item.clone());
                continue;
            }
        }
        groups.push(HistoryGroup {
            label,
            items: vec![item.clone()],
        });
    }
    groups
}

/// Agent chats are per workflow/method — never list or reopen another method's threads.
fn threads_list_url(workflow_id: &str) -> String {
    if workflow_id.is_empty() {
        "/api/threads".into()
    } else {
        format!("/api/threads?workflowId={workflow_id}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenTargetKind {
    Workflow,
    ApiProject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum ChatMode {
    Plan,
    #[default]
    Agent,
}

impl ChatMode {
    fn as_api(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Agent => "agent",
        }
    }
}

#[derive(Clone, Debug)]
struct PlanProposal {
    title: String,
    summary: String,
    steps: Vec<String>,
    nodes: Vec<(String, String)>,
    create: String,
    name: String,
    credentials: Vec<String>,
    risks: Vec<String>,
    raw: String,
}

fn parse_plan_proposal(content: &str) -> Option<PlanProposal> {
    let v: serde_json::Value = serde_json::from_str(content).ok()?;
    let title = v
        .get("title")
        .map(json_string)
        .filter(|s| !s.is_empty())?;
    let steps: Vec<String> = v
        .get("steps")
        .and_then(|s| s.as_array())
        .map(|arr| {
            arr.iter()
                .map(json_string)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if steps.is_empty() {
        return None;
    }
    let nodes = v
        .get("nodes")
        .and_then(|n| n.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|n| {
                    let ty = n.get("type").map(json_string).filter(|s| !s.is_empty())?;
                    let purpose = n.get("purpose").map(json_string).unwrap_or_default();
                    Some((ty, purpose))
                })
                .collect()
        })
        .unwrap_or_default();
    let list = |key: &str| -> Vec<String> {
        v.get(key)
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .map(json_string)
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    Some(PlanProposal {
        title,
        summary: v.get("summary").map(json_string).unwrap_or_default(),
        steps,
        nodes,
        create: v
            .get("create")
            .map(json_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "workflow".into()),
        name: v.get("name").map(json_string).unwrap_or_default(),
        credentials: list("credentials"),
        risks: list("risks"),
        raw: content.to_string(),
    })
}

fn build_prompt_from_plan(plan: &PlanProposal) -> String {
    let mut out = String::from(
        "Build now. Implement this approved plan exactly. Do not ask for more confirmation.\n\n",
    );
    out.push_str(&format!("# {}\n", plan.title));
    if !plan.summary.is_empty() {
        out.push_str(&plan.summary);
        out.push_str("\n\n");
    }
    out.push_str("Steps:\n");
    for (i, step) in plan.steps.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", i + 1, step));
    }
    if !plan.nodes.is_empty() {
        out.push_str("\nNodes:\n");
        for (ty, purpose) in &plan.nodes {
            if purpose.is_empty() {
                out.push_str(&format!("- {ty}\n"));
            } else {
                out.push_str(&format!("- {ty}: {purpose}\n"));
            }
        }
    }
    if !plan.name.is_empty() {
        out.push_str(&format!("\nName: {}\n", plan.name));
    }
    out.push_str(&format!("Create: {}\n", plan.create));
    if !plan.credentials.is_empty() {
        out.push_str("\nCredentials needed later:\n");
        for c in &plan.credentials {
            out.push_str(&format!("- {c}\n"));
        }
    }
    out.push_str("\nApproved plan JSON:\n```json\n");
    out.push_str(&plan.raw);
    out.push_str("\n```\n");
    out
}

fn open_target_from_tool_content(content: &str) -> Option<(OpenTargetKind, String)> {
    let v: serde_json::Value = serde_json::from_str(content).ok()?;
    let open = v.get("open");
    let kind = open
        .and_then(|o| o.get("kind"))
        .map(json_string)
        .or_else(|| {
            if v
                .get("workflowId")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .is_some()
                && open.is_some()
            {
                Some("workflow".into())
            } else if v
                .get("apiProjectId")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .is_some()
            {
                Some("apiProject".into())
            } else {
                None
            }
        })?;
    let id = open
        .and_then(|o| o.get("id"))
        .map(json_string)
        .or_else(|| v.get("workflowId").map(json_string))
        .or_else(|| v.get("apiProjectId").map(json_string))
        .filter(|s| !s.is_empty())?;
    match kind.as_str() {
        "workflow" => Some((OpenTargetKind::Workflow, id)),
        "apiProject" => Some((OpenTargetKind::ApiProject, id)),
        _ => None,
    }
}

/// Only consider tool results after the latest user message (this turn).
fn open_targets_from_latest_turn(messages: &[serde_json::Value]) -> Vec<(OpenTargetKind, String)> {
    let mut start = 0usize;
    for (i, m) in messages.iter().enumerate() {
        if m.get("role").map(json_string).as_deref() == Some("user") {
            start = i;
        }
    }
    let mut out = Vec::new();
    for m in messages.iter().skip(start) {
        if m.get("role").map(json_string).as_deref() != Some("tool") {
            continue;
        }
        let content = m.get("content").map(json_string).unwrap_or_default();
        if let Some(t) = open_target_from_tool_content(&content) {
            out.push(t);
        }
    }
    out
}

#[component]
pub fn ChatPanel(
    #[props(default)] compact: bool,
    #[props(default)] workflow_id: Option<String>,
    /// Home workspace: unbound chats, starters, open-resource callbacks.
    #[props(default)]
    home_mode: bool,
    on_workflow_changed: Option<EventHandler<()>>,
    /// Collapse / close the Agent drawer (parent controls visibility).
    on_close: Option<EventHandler<()>>,
    on_open_workflow: Option<EventHandler<String>>,
    on_open_api_project: Option<EventHandler<String>>,
    on_create_workflow_quick: Option<EventHandler<()>>,
    on_create_api_project_quick: Option<EventHandler<()>>,
) -> Element {
    let mut thread = use_signal(|| None::<serde_json::Value>);
    let mut history = use_signal(Vec::<serde_json::Value>::new);
    let mut history_open = use_signal(|| home_mode);
    let mut text = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut err = use_signal(|| None::<String>);
    let mut pending_attachment = use_signal(|| None::<String>);
    let mut confirm_clear_history = use_signal(|| false);
    // Agent is the default everywhere (home and editor); users can switch to Plan.
    let mut chat_mode = use_signal(|| ChatMode::Agent);

    let wf_id = workflow_id.clone().unwrap_or_default();

    let wf_for_refresh = wf_id.clone();
    let refresh_history = move || {
        let list_url = threads_list_url(&wf_for_refresh);
        spawn(async move {
            match crate::api::get_json(&list_url).await {
                Ok(v) => {
                    history.set(
                        v.get("threads")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
                Err(e) => err.set(Some(e)),
            }
        });
    };

    let wf_for_mount = wf_id.clone();
    use_effect(move || {
        let wf = wf_for_mount.clone();
        let list_url = threads_list_url(&wf);
        // Reset so a remount for another method never flashes the previous chat.
        thread.set(None);
        history.set(Vec::new());
        text.set(String::new());
        pending_attachment.set(None);
        err.set(None);
        spawn(async move {
            match crate::api::get_json(&list_url).await {
                Ok(v) => {
                    let list = v
                        .get("threads")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    history.set(list.clone());
                    if let Some(first) = list.first() {
                        let id = json_id(first);
                        if !id.is_empty() {
                            match crate::api::get_json(&format!("/api/threads/{id}")).await {
                                Ok(res) => {
                                    if let Some(t) = res.get("thread") {
                                        thread.set(Some(t.clone()));
                                    }
                                    err.set(None);
                                }
                                Err(e) => err.set(Some(e)),
                            }
                            return;
                        }
                    }
                    let body = if wf.is_empty() {
                        serde_json::json!({})
                    } else {
                        serde_json::json!({ "workflowId": wf })
                    };
                    match crate::api::post_json("/api/threads", body).await {
                        Ok(created) => {
                            if let Some(t) = created.get("thread") {
                                thread.set(Some(t.clone()));
                            }
                            err.set(None);
                        }
                        Err(e) => err.set(Some(e)),
                    }
                }
                Err(e) => err.set(Some(e)),
            }
        });
    });

    let messages: Vec<serde_json::Value> = thread()
        .as_ref()
        .and_then(|t| t.get("messages"))
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();
    let turns = group_turns(&messages);
    let history_groups = build_history_groups(&history());
    let scroll_viewport_id = use_signal(|| format!("chat-msgs-{}", uuid::Uuid::new_v4()));
    let mut at_bottom = use_signal(|| true);
    let scroll_tick = messages.len() + if busy() { 10_000usize } else { 0 };
    use_effect(move || {
        let _ = scroll_tick;
        if at_bottom() {
            let id = scroll_viewport_id();
            let _ = document::eval(&format!(
                "requestAnimationFrame(function(){{var el=document.getElementById('{id}'); if(el) el.scrollTop=el.scrollHeight;}});"
            ));
        }
    });
    let active_thread_id = thread().as_ref().map(json_id).unwrap_or_default();
    let thread_title = thread()
        .as_ref()
        .and_then(|t| t.get("title"))
        .map(json_string)
        .unwrap_or_else(|| "…".into());

    let message_border = if compact {
        "rounded-md border"
    } else if history_open() {
        "rounded-r-md border border-l-0"
    } else {
        "rounded-md border"
    };

    let is_submit_disabled =
        busy() || thread().is_none() || (text().trim().is_empty() && pending_attachment().is_none());

    let wf_for_send = wf_id.clone();
    // `None` = composer text; `Some(content)` = explicit send (e.g. Build).
    let send_message = EventHandler::new(move |override_content: Option<String>| {
        let Some(t) = thread() else { return };
        let tid = json_id(&t);
        let from_override = override_content.is_some();
        let mut content = override_content.unwrap_or_else(|| text().trim().to_string());
        if !from_override {
            if let Some(att) = pending_attachment() {
                if content.is_empty() {
                    content = att;
                } else if !content.contains(&att) {
                    content = format!("{content}\n\n{att}");
                }
            }
        }
        if content.is_empty() || busy() {
            return;
        }
        at_bottom.set(true);
        busy.set(true);
        let cb = on_workflow_changed;
        let open_wf = on_open_workflow;
        let open_api = on_open_api_project;
        let home = home_mode;
        let mode = chat_mode().as_api();
        let wf = wf_for_send.clone();
        spawn(async move {
            let path = format!("/api/threads/{tid}/messages");
            let body = if wf.is_empty() {
                serde_json::json!({ "content": content, "mode": mode })
            } else {
                serde_json::json!({ "content": content, "workflowId": wf, "mode": mode })
            };
            match crate::api::post_json(&path, body).await {
                Ok(v) => {
                    if let Some(updated) = v.get("thread") {
                        if home {
                            let msgs = updated
                                .get("messages")
                                .and_then(|m| m.as_array())
                                .cloned()
                                .unwrap_or_default();
                            for (kind, id) in
                                open_targets_from_latest_turn(&msgs).into_iter().rev()
                            {
                                match kind {
                                    OpenTargetKind::Workflow => {
                                        if let Some(h) = open_wf.as_ref() {
                                            h.call(id);
                                            break;
                                        }
                                    }
                                    OpenTargetKind::ApiProject => {
                                        if let Some(h) = open_api.as_ref() {
                                            h.call(id);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        thread.set(Some(updated.clone()));
                    }
                    text.set(String::new());
                    pending_attachment.set(None);
                    err.set(None);
                    if let Some(h) = cb.as_ref() {
                        h.call(());
                    }
                    if let Ok(hist) = crate::api::get_json(&threads_list_url(&wf)).await {
                        history.set(
                            hist.get("threads")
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
    });
    let send_on_submit = send_message.clone();
    let send_on_click = send_message.clone();
    let send_starter = send_message.clone();
    let send_build = send_message.clone();
    let wf_for_new = wf_id.clone();
    let heading = if home_mode { "Home" } else { "Agent" };
    let show_starters = home_mode && turns.is_empty() && !busy();
    let is_plan = chat_mode() == ChatMode::Plan;

    rsx! {
        div {
            class: if compact {
                "flex h-full min-h-0 flex-col gap-2 p-0"
            } else {
                "flex h-full min-h-0 flex-col gap-3 p-3"
            },
            div {
                class: if compact {
                    "flex items-center justify-between gap-2 px-3 pt-1 pb-2"
                } else {
                    "flex items-center justify-between gap-2 pb-1"
                },
                div { class: "min-w-0",
                    h2 { class: "text-sm font-semibold", "{heading}" }
                    p { class: "truncate text-xs text-muted-foreground",
                        if home_mode {
                            "Conversations — create flows and APIs"
                        } else {
                            "{thread_title}"
                        }
                    }
                }
                div { class: "flex shrink-0 items-center gap-1.5",
                    Button {
                        size: ButtonSize::Sm,
                        variant: if history_open() {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Outline
                        },
                        onclick: move |_| {
                            let next = !history_open();
                            history_open.set(next);
                            if next {
                                refresh_history();
                            }
                        },
                        if history_open() {
                            ChevronLeft { class: Some("h-4 w-4".into()) }
                        } else {
                            History { class: Some("h-4 w-4".into()) }
                        }
                        "History"
                    }
                    Separator {
                        orientation: SeparatorOrientation::Vertical,
                        class: Some("mx-0.5 h-4".into()),
                    }
                    Button {
                        size: ButtonSize::Sm,
                        variant: ButtonVariant::Outline,
                        onclick: move |_| {
                            let wf = wf_for_new.clone();
                            spawn(async move {
                                let body = if wf.is_empty() {
                                    serde_json::json!({})
                                } else {
                                    serde_json::json!({ "workflowId": wf })
                                };
                                match crate::api::post_json("/api/threads", body).await {
                                    Ok(v) => {
                                        if let Some(t) = v.get("thread") {
                                            thread.set(Some(t.clone()));
                                        }
                                        text.set(String::new());
                                        pending_attachment.set(None);
                                        err.set(None);
                                        if let Ok(h) =
                                            crate::api::get_json(&threads_list_url(&wf)).await
                                        {
                                            history.set(
                                                h.get("threads")
                                                    .and_then(|x| x.as_array())
                                                    .cloned()
                                                    .unwrap_or_default(),
                                            );
                                        }
                                    }
                                    Err(e) => err.set(Some(e)),
                                }
                            });
                        },
                        Pencil { class: Some("h-4 w-4".into()) }
                        "New chat"
                    }
                    if let Some(close) = on_close {
                        Separator {
                            orientation: SeparatorOrientation::Vertical,
                            class: Some("mx-0.5 h-4".into()),
                        }
                        Button {
                            size: ButtonSize::IconSm,
                            variant: ButtonVariant::Ghost,
                            class: Some("h-8 w-8 text-muted-foreground hover:text-foreground".into()),
                            title: Some("Close Agent".into()),
                            onclick: move |_| close.call(()),
                            PanelRight { class: Some("h-4 w-4".into()) }
                        }
                    }
                }
            }
            Separator {
                class: Some(if compact {
                    "mx-3".into()
                } else {
                    String::new()
                }),
            }

            if let Some(message) = err() {
                Alert {
                    variant: AlertVariant::Destructive,
                    class: Some(if compact {
                        "mx-3 bg-destructive/10 py-1.5 text-xs".into()
                    } else {
                        "bg-destructive/10 py-1.5 text-xs".into()
                    }),
                    AlertDescription {
                        class: Some("text-destructive".into()),
                        "{message}"
                    }
                }
            }

            ResizablePanelGroup {
                orientation: ResizableOrientation::Horizontal,
                initial_sizes: if history_open() {
                    vec![32.0, 68.0]
                } else {
                    vec![100.0]
                },
                panel_count: if history_open() { 2 } else { 1 },
                class: Some("min-h-0 flex-1".into()),
                if history_open() {
                    ResizablePanel {
                        panel_index: 0,
                        min_pct: 18.0,
                        max_pct: 48.0,
                        class: Some("min-h-0".into()),
                        aside {
                            class: if compact {
                                "flex h-full min-h-0 flex-col border-r bg-background/80"
                            } else {
                                "flex h-full min-h-0 flex-col rounded-l-md border border-r-0 bg-background/80"
                            },
                            div { class: "flex h-full min-h-0 flex-col",
                            if !history_groups.is_empty() {
                                div { class: "flex shrink-0 items-center justify-between gap-2 border-b px-2 py-1.5",
                                    span { class: "text-[11px] font-medium text-muted-foreground", "Chats" }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] text-destructive hover:bg-destructive/10",
                                        title: "Clear all chat history",
                                        onclick: move |_| {
                                            confirm_clear_history.set(true);
                                        },
                                        Trash2 { class: Some("h-3 w-3".into()) }
                                        "Clear all"
                                    }
                                }
                            }
                            div { class: "min-h-0 flex-1 overflow-y-auto px-2 py-2",
                            if history_groups.is_empty() {
                                p { class: "px-2 py-3 text-xs text-muted-foreground", "No chats yet" }
                            } else {
                                for group in history_groups {
                                    div { key: "{group.label}", class: "mb-3",
                                        Marker {
                                            variant: MarkerVariant::Separator,
                                            MarkerContent { class: Some("text-[11px] font-medium".into()), "{group.label}" }
                                        }
                                        div { class: "mt-1.5 flex flex-col gap-0.5",
                                            for item in group.items {
                                                {
                                                    let item_id = json_id(&item);
                                                    let title = item.get("title").map(json_string).unwrap_or_else(|| "New chat".into());
                                                    let time_iso = item
                                                        .get("updatedAt")
                                                        .or_else(|| item.get("createdAt"))
                                                        .map(json_string)
                                                        .unwrap_or_default();
                                                    let rel = relative_time(&time_iso);
                                                    let active = active_thread_id == item_id;
                                                    let del_id = item_id.clone();
                                                    let was_active = active;
                                                    let wf_for_del = wf_id.clone();
                                                    rsx! {
                                                        div {
                                                            key: "{item_id}",
                                                            class: if active {
                                                                "flex w-full items-center gap-1 rounded-md bg-muted px-1.5 py-1 text-[13px] text-foreground transition-colors"
                                                            } else {
                                                                "flex w-full items-center gap-1 rounded-md px-1.5 py-1 text-[13px] text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground"
                                                            },
                                                            button {
                                                                r#type: "button",
                                                                class: "flex min-w-0 flex-1 items-center gap-2 rounded-md px-0.5 py-0.5 text-left",
                                                                onclick: move |_| {
                                                                    let id = item_id.clone();
                                                                    spawn(async move {
                                                                        match crate::api::get_json(&format!("/api/threads/{id}")).await {
                                                                            Ok(v) => {
                                                                                if let Some(t) = v.get("thread") {
                                                                                    thread.set(Some(t.clone()));
                                                                                }
                                                                                text.set(String::new());
                                                                                pending_attachment.set(None);
                                                                                err.set(None);
                                                                            }
                                                                            Err(e) => err.set(Some(e)),
                                                                        }
                                                                    });
                                                                },
                                                                span {
                                                                    class: if active {
                                                                        "h-1.5 w-1.5 shrink-0 rounded-full bg-sky-400"
                                                                    } else {
                                                                        "h-1.5 w-1.5 shrink-0 rounded-full bg-muted-foreground/50"
                                                                    },
                                                                }
                                                                span { class: "min-w-0 flex-1 truncate", "{title}" }
                                                            }
                                                            if !rel.is_empty() {
                                                                span {
                                                                    class: "shrink-0 text-[11px] text-muted-foreground",
                                                                    "{rel}"
                                                                }
                                                            }
                                                            button {
                                                                r#type: "button",
                                                                class: "inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-destructive/10 hover:text-destructive",
                                                                title: "Delete chat",
                                                                onclick: move |e| {
                                                                    e.stop_propagation();
                                                                    let id = del_id.clone();
                                                                    let wf = wf_for_del.clone();
                                                                    spawn(async move {
                                                                        match crate::api::delete_json(&format!("/api/threads/{id}")).await {
                                                                            Ok(_) => {
                                                                                err.set(None);
                                                                                let list_url = threads_list_url(&wf);
                                                                                match crate::api::get_json(&list_url).await {
                                                                                    Ok(hist) => {
                                                                                        let list = hist
                                                                                            .get("threads")
                                                                                            .and_then(|x| x.as_array())
                                                                                            .cloned()
                                                                                            .unwrap_or_default();
                                                                                        history.set(list.clone());
                                                                                        if was_active {
                                                                                            if let Some(next) = list.first() {
                                                                                                let next_id = json_id(next);
                                                                                                if !next_id.is_empty() {
                                                                                                    match crate::api::get_json(&format!("/api/threads/{next_id}")).await {
                                                                                                        Ok(v) => {
                                                                                                            if let Some(t) = v.get("thread") {
                                                                                                                thread.set(Some(t.clone()));
                                                                                                            }
                                                                                                            text.set(String::new());
                                                                                                            pending_attachment.set(None);
                                                                                                        }
                                                                                                        Err(e) => err.set(Some(e)),
                                                                                                    }
                                                                                                    return;
                                                                                                }
                                                                                            }
                                                                                            let body = if wf.is_empty() {
                                                                                                serde_json::json!({})
                                                                                            } else {
                                                                                                serde_json::json!({ "workflowId": wf })
                                                                                            };
                                                                                            match crate::api::post_json("/api/threads", body).await {
                                                                                                Ok(created) => {
                                                                                                    if let Some(t) = created.get("thread") {
                                                                                                        thread.set(Some(t.clone()));
                                                                                                    }
                                                                                                    text.set(String::new());
                                                                                                    pending_attachment.set(None);
                                                                                                    if let Ok(h) =
                                                                                                        crate::api::get_json(&list_url).await
                                                                                                    {
                                                                                                        history.set(
                                                                                                            h.get("threads")
                                                                                                                .and_then(|x| x.as_array())
                                                                                                                .cloned()
                                                                                                                .unwrap_or_default(),
                                                                                                        );
                                                                                                    }
                                                                                                }
                                                                                                Err(e) => err.set(Some(e)),
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                    Err(e) => err.set(Some(e)),
                                                                                }
                                                                            }
                                                                            Err(e) => err.set(Some(e)),
                                                                        }
                                                                    });
                                                                },
                                                                Trash2 { class: Some("h-3.5 w-3.5".into()) }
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
                        }
                    }
                    ResizableHandle { handle_index: 0, with_handle: true }
                }

                ResizablePanel {
                    panel_index: if history_open() { 1 } else { 0 },
                    min_pct: 40.0,
                    max_pct: 100.0,
                    class: Some("min-h-0 min-w-0".into()),
                    // WhatsApp-style: messages fill remaining height; composer stays pinned
                    // to the bottom (no vertical resize split that left the bar floating).
                    div {
                        class: if compact {
                            "flex h-full min-h-0 min-w-0 flex-col px-3 pb-3"
                        } else {
                            "flex h-full min-h-0 min-w-0 flex-col"
                        },
                        div { class: "relative min-h-0 flex-1",
                            div {
                                id: "{scroll_viewport_id()}",
                                class: "h-full min-h-0 overflow-y-auto bg-card {message_border}",
                                onscroll: move |e| {
                                    let d = e.data();
                                    let bottom = d.scroll_top() + d.client_height() as f64
                                        >= d.scroll_height() as f64 - 48.0;
                                    at_bottom.set(bottom);
                                },
                                div { class: "flex flex-col gap-4 p-3",
                                    if show_starters {
                                        div { class: "mx-auto flex w-full max-w-lg flex-col items-center gap-4 py-10 text-center",
                                            div { class: "flex h-12 w-12 items-center justify-center rounded-2xl bg-[var(--brand)]/15 text-[var(--brand)]",
                                                Bot { class: Some("h-6 w-6".into()) }
                                            }
                                            div { class: "space-y-1",
                                                h3 { class: "text-base font-semibold tracking-tight", "What do you want to build?" }
                                                p { class: "text-sm text-muted-foreground",
                                                    if is_plan {
                                                        "Plan mode — I'll propose a plan you can review, then press Build when you're happy."
                                                    } else {
                                                        "Agent mode — create flows and APIs, or jump in with a starter."
                                                    }
                                                }
                                            }
                                            div { class: "flex w-full flex-col gap-2 sm:flex-row sm:flex-wrap sm:justify-center",
                                                Button {
                                                    variant: ButtonVariant::Secondary,
                                                    size: ButtonSize::Sm,
                                                    class: Some("justify-start sm:justify-center".into()),
                                                    onclick: move |_| {
                                                        if is_plan {
                                                            send_starter.call(Some(
                                                                "Plan a new workflow for me and propose_plan when ready.".into(),
                                                            ));
                                                        } else if let Some(h) = on_create_workflow_quick.as_ref() {
                                                            h.call(());
                                                        } else {
                                                            send_starter.call(Some(
                                                                "Create a new workflow for me".into(),
                                                            ));
                                                        }
                                                    },
                                                    Folder { class: Some("mr-1.5 h-4 w-4".into()) }
                                                    "Create a workflow"
                                                }
                                                Button {
                                                    variant: ButtonVariant::Secondary,
                                                    size: ButtonSize::Sm,
                                                    class: Some("justify-start sm:justify-center".into()),
                                                    onclick: move |_| {
                                                        if is_plan {
                                                            send_starter.call(Some(
                                                                "Plan a new API project for me and propose_plan when ready.".into(),
                                                            ));
                                                        } else if let Some(h) = on_create_api_project_quick.as_ref() {
                                                            h.call(());
                                                        } else {
                                                            send_starter.call(Some(
                                                                "Create a new API project for me".into(),
                                                            ));
                                                        }
                                                    },
                                                    Globe { class: Some("mr-1.5 h-4 w-4".into()) }
                                                    "Create an API project"
                                                }
                                                Button {
                                                    variant: ButtonVariant::Secondary,
                                                    size: ButtonSize::Sm,
                                                    class: Some("justify-start sm:justify-center".into()),
                                                    onclick: move |_| {
                                                        send_starter.call(Some(
                                                            "Query data: list my Otto1890 clients".into(),
                                                        ));
                                                    },
                                                    Search { class: Some("mr-1.5 h-4 w-4".into()) }
                                                    "Query data"
                                                }
                                                Button {
                                                    variant: ButtonVariant::Outline,
                                                    size: ButtonSize::Sm,
                                                    class: Some("justify-start sm:justify-center".into()),
                                                    onclick: move |_| {
                                                        if is_plan {
                                                            send_starter.call(Some(
                                                                "Plan a webhook → HTTP request flow and propose_plan when ready.".into(),
                                                            ));
                                                        } else {
                                                            text.set("Build a webhook → HTTP request flow".into());
                                                        }
                                                    },
                                                    "Webhook → HTTP flow"
                                                }
                                            }
                                        }
                                    }
                                    for turn in turns {
                                        match turn {
                                            Turn::User { message } => {
                                                let is_json = looks_like_workflow_json(&message.content);
                                                rsx! {
                                                    Message {
                                                        key: "{message.id}",
                                                        align: MessageAlign::End,
                                                        MessageContent {
                                                            if is_json {
                                                                Attachment { class: Some("w-full max-w-[85%] self-end".into()),
                                                                    AttachmentMedia {
                                                                        FileText {}
                                                                    }
                                                                    AttachmentContent {
                                                                        AttachmentTitle { "workflow.json" }
                                                                        AttachmentDescription { "Workflow JSON" }
                                                                    }
                                                                }
                                                            }
                                                            Bubble {
                                                                BubbleContent { "{message.content}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            },
                                            Turn::Assistant { tools, message } => {
                                                let key = message
                                                    .as_ref()
                                                    .map(|m| m.id.clone())
                                                    .unwrap_or_else(|| {
                                                        tools.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join("-")
                                                    });
                                                rsx! {
                                                    div { key: "{key}", class: "flex flex-col gap-2",
                                                        for tool in tools {
                                                            {
                                                                let plan = if tool.tool_name.as_deref()
                                                                    == Some("propose_plan")
                                                                {
                                                                    parse_plan_proposal(&tool.content)
                                                                } else {
                                                                    None
                                                                };
                                                                if let Some(plan) = plan {
                                                                    let build_prompt =
                                                                        build_prompt_from_plan(&plan);
                                                                    let send_build_btn = send_build.clone();
                                                                    rsx! {
                                                                        Card {
                                                                            key: "{tool.id}",
                                                                            size: CardSize::Sm,
                                                                            class: Some("border-[var(--brand)]/30 bg-card".into()),
                                                                            CardHeader { class: Some("border-b pb-3".into()),
                                                                                div { class: "flex items-start justify-between gap-2",
                                                                                    div { class: "min-w-0 space-y-1",
                                                                                        Badge { variant: BadgeVariant::Secondary, "Plan" }
                                                                                        CardTitle { class: Some("text-sm".into()), "{plan.title}" }
                                                                                        if !plan.summary.is_empty() {
                                                                                            CardDescription { "{plan.summary}" }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                            CardContent { class: Some("space-y-3 pt-3".into()),
                                                                                ol { class: "list-decimal space-y-1.5 pl-4 text-sm text-foreground",
                                                                                    for step in plan.steps.iter() {
                                                                                        li { "{step}" }
                                                                                    }
                                                                                }
                                                                                if !plan.nodes.is_empty() {
                                                                                    div { class: "space-y-1",
                                                                                        p { class: "text-[11px] font-medium uppercase tracking-wide text-muted-foreground", "Nodes" }
                                                                                        ul { class: "space-y-1 text-sm",
                                                                                            for (ty, purpose) in plan.nodes.iter() {
                                                                                                li { class: "flex flex-wrap gap-x-2",
                                                                                                    span { class: "font-medium", "{ty}" }
                                                                                                    if !purpose.is_empty() {
                                                                                                        span { class: "text-muted-foreground", "— {purpose}" }
                                                                                                    }
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                if !plan.credentials.is_empty() || !plan.risks.is_empty() {
                                                                                    div { class: "grid gap-2 text-xs text-muted-foreground sm:grid-cols-2",
                                                                                        if !plan.credentials.is_empty() {
                                                                                            div {
                                                                                                p { class: "font-medium text-foreground", "Credentials" }
                                                                                                ul { class: "mt-1 list-disc pl-4",
                                                                                                    for c in plan.credentials.iter() {
                                                                                                        li { "{c}" }
                                                                                                    }
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                        if !plan.risks.is_empty() {
                                                                                            div {
                                                                                                p { class: "font-medium text-foreground", "Risks" }
                                                                                                ul { class: "mt-1 list-disc pl-4",
                                                                                                    for r in plan.risks.iter() {
                                                                                                        li { "{r}" }
                                                                                                    }
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                            CardFooter { class: Some("justify-between gap-2 border-t pt-3".into()),
                                                                                p { class: "text-[11px] text-muted-foreground",
                                                                                    "Happy with this? Build switches to Agent and implements it."
                                                                                }
                                                                                Button {
                                                                                    variant: ButtonVariant::Default,
                                                                                    size: ButtonSize::Sm,
                                                                                    disabled: busy(),
                                                                                    onclick: move |_| {
                                                                                        chat_mode.set(ChatMode::Agent);
                                                                                        send_build_btn.call(Some(build_prompt.clone()));
                                                                                    },
                                                                                    "Build"
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                } else {
                                                                    let tool_open =
                                                                        open_target_from_tool_content(
                                                                            &tool.content,
                                                                        );
                                                                    let open_wf_btn = on_open_workflow;
                                                                    let open_api_btn = on_open_api_project;
                                                                    // MCP-UI: styled table for run results (raw JSON stays in the details below).
                                                                    let ui_table = table_from_tool_content(&tool.content);
                                                                    rsx! {
                                                                        if let Some(table) = ui_table {
                                                                            McpAppFrame { key: "{tool.id}-ui", table }
                                                                        }
                                                                        details { key: "{tool.id}", class: "w-full min-w-0",
                                                                            summary { class: "list-none marker:content-none",
                                                                                Marker {
                                                                                    MarkerIcon { Wrench {} }
                                                                                    MarkerContent {
                                                                                        "{format_tool_title(tool.tool_name.as_deref())}"
                                                                                    }
                                                                                }
                                                                            }
                                                                            pre {
                                                                                class: "mb-1 ml-6 overflow-x-auto border-l py-2 pr-2 pl-3 whitespace-pre-wrap text-xs text-foreground",
                                                                                "{format_tool_result(&tool.content)}"
                                                                            }
                                                                            if home_mode {
                                                                                if let Some((kind, id)) = tool_open {
                                                                                    {
                                                                                        let id_btn = id.clone();
                                                                                        rsx! {
                                                                                            div { class: "mb-2 ml-6",
                                                                                                Button {
                                                                                                    variant: ButtonVariant::Secondary,
                                                                                                    size: ButtonSize::Sm,
                                                                                                    onclick: move |_| {
                                                                                                        match kind {
                                                                                                            OpenTargetKind::Workflow => {
                                                                                                                if let Some(h) = open_wf_btn.as_ref() {
                                                                                                                    h.call(id_btn.clone());
                                                                                                                }
                                                                                                            }
                                                                                                            OpenTargetKind::ApiProject => {
                                                                                                                if let Some(h) = open_api_btn.as_ref() {
                                                                                                                    h.call(id_btn.clone());
                                                                                                                }
                                                                                                            }
                                                                                                        }
                                                                                                    },
                                                                                                    match kind {
                                                                                                        OpenTargetKind::Workflow => "Open workflow",
                                                                                                        OpenTargetKind::ApiProject => "Open API project",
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
                                                        }
                                                        if let Some(msg) = message {
                                                            Message {
                                                                MessageAvatar {
                                                                    Avatar {
                                                                        AvatarFallback { Bot { class: Some("h-4 w-4".into()) } }
                                                                    }
                                                                }
                                                                MessageContent {
                                                                    MessageHeader { "Agent" }
                                                                    Bubble { variant: BubbleVariant::Muted,
                                                                        BubbleContent { "{msg.content}" }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    if busy() {
                                        Marker {
                                            role: Some("status".into()),
                                            MarkerIcon { Spinner {} }
                                            MarkerContent { class: Some("shimmer".into()), "Thinking..." }
                                        }
                                    }
                                }
                            }
                            if !at_bottom() {
                                Button {
                                    size: ButtonSize::Sm,
                                    variant: ButtonVariant::Secondary,
                                    class: Some("absolute bottom-3 right-3 z-[5] h-8 w-8 rounded-full p-0 shadow-md".into()),
                                    onclick: move |_| {
                                        at_bottom.set(true);
                                        let id = scroll_viewport_id();
                                        let _ = document::eval(&format!(
                                            "requestAnimationFrame(function(){{var el=document.getElementById('{id}'); if(el) el.scrollTop=el.scrollHeight;}});"
                                        ));
                                    },
                                    ChevronDown { class: Some("h-4 w-4".into()) }
                                }
                            }
                        }
                        div { class: "flex shrink-0 flex-col gap-2 pt-2",
                            if let Some(att) = pending_attachment() {
                                Attachment { class: Some("w-full".into()),
                                    AttachmentMedia { FileText {} }
                                    AttachmentContent {
                                        AttachmentTitle { "workflow.json" }
                                        AttachmentDescription {
                                            "{att.chars().take(48).collect::<String>()}…"
                                        }
                                    }
                                    AttachmentActions {
                                        AttachmentAction {
                                            title: Some("Remove".into()),
                                            onclick: move |_| pending_attachment.set(None),
                                            X {}
                                        }
                                    }
                                }
                            }
                            if is_plan {
                                p { class: "text-[11px] text-muted-foreground",
                                    "Plan mode: I'll publish a plan card — press Build when you're happy."
                                }
                            }
                            InputPrompt {
                                InputPromptTextarea {
                                    value: text,
                                    placeholder: Some(if thread().is_none() {
                                        "Starting chat…".into()
                                    } else if is_plan {
                                        "Describe the flow to plan (no changes until Agent)…".into()
                                    } else if home_mode {
                                        "Ask to create a workflow or API project…".into()
                                    } else {
                                        "Try: \"create webhook http flow\" or paste workflow JSON".into()
                                    }),
                                    // Never hard-disable the box for "no thread" — that made the
                                    // composer look dead while the thread request was in flight.
                                    disabled: false,
                                    on_submit: move |_| send_on_submit.call(None),
                                }
                                InputPromptFooter {
                                    InputPromptTools {
                                        div {
                                            class: "inline-flex items-center rounded-md border bg-muted/40 p-0.5",
                                            title: "Plan designs without changes; Agent creates and edits",
                                            button {
                                                r#type: "button",
                                                class: if is_plan {
                                                    "rounded px-2 py-0.5 text-[11px] font-medium bg-primary text-primary-foreground shadow-sm"
                                                } else {
                                                    "rounded px-2 py-0.5 text-[11px] font-medium text-muted-foreground hover:text-foreground"
                                                },
                                                onclick: move |_| chat_mode.set(ChatMode::Plan),
                                                "Plan"
                                            }
                                            button {
                                                r#type: "button",
                                                class: if !is_plan {
                                                    "rounded px-2 py-0.5 text-[11px] font-medium bg-primary text-primary-foreground shadow-sm"
                                                } else {
                                                    "rounded px-2 py-0.5 text-[11px] font-medium text-muted-foreground hover:text-foreground"
                                                },
                                                onclick: move |_| chat_mode.set(ChatMode::Agent),
                                                "Agent"
                                            }
                                        }
                                        InputGroupButton {
                                            size: InputGroupButtonSize::IconXs,
                                            title: Some("Attach workflow JSON from clipboard/text".into()),
                                            disabled: thread().is_none(),
                                            onclick: move |_| {
                                                let t = text().trim().to_string();
                                                if looks_like_workflow_json(&t) {
                                                    pending_attachment.set(Some(t.clone()));
                                                    text.set(String::new());
                                                } else if !t.is_empty() {
                                                    pending_attachment.set(Some(t));
                                                    text.set(String::new());
                                                } else {
                                                    err.set(Some(
                                                        "Paste workflow JSON in the box, then click the paperclip.".into(),
                                                    ));
                                                }
                                            },
                                            Paperclip {}
                                        }
                                    }
                                    InputPromptSubmit {
                                        disabled: is_submit_disabled,
                                        onclick: move |_| send_on_click.call(None),
                                        ArrowUp {}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if confirm_clear_history() {
            {
                let wf_clear = wf_id.clone();
                rsx! {
                    div {
                        class: "fixed inset-0 z-[200] flex items-center justify-center bg-black/50 p-4 backdrop-blur-[1px]",
                        onclick: move |_| confirm_clear_history.set(false),
                        div {
                            class: "w-full max-w-sm rounded-xl border bg-card p-5 shadow-2xl",
                            onclick: move |e| e.stop_propagation(),
                            h3 { class: "text-sm font-semibold text-foreground",
                                if wf_id.is_empty() {
                                    "Clear all chat history?"
                                } else {
                                    "Clear chats for this method?"
                                }
                            }
                            p { class: "mt-2 text-sm text-muted-foreground",
                                if wf_id.is_empty() {
                                    "This permanently deletes every Agent chat. This cannot be undone."
                                } else {
                                    "This permanently deletes Agent chats for this workflow/method only. Other methods are left alone."
                                }
                            }
                            div { class: "mt-4 flex justify-end gap-2",
                                Button {
                                    variant: ButtonVariant::Outline,
                                    size: ButtonSize::Sm,
                                    onclick: move |_| confirm_clear_history.set(false),
                                    "Cancel"
                                }
                                Button {
                                    variant: ButtonVariant::Destructive,
                                    size: ButtonSize::Sm,
                                    onclick: move |_| {
                                        confirm_clear_history.set(false);
                                        let wf = wf_clear.clone();
                                        let ids: Vec<String> = history()
                                            .iter()
                                            .map(json_id)
                                            .filter(|id| !id.is_empty())
                                            .collect();
                                        spawn(async move {
                                            for id in ids {
                                                let _ = crate::api::delete_json(&format!("/api/threads/{id}")).await;
                                            }
                                            err.set(None);
                                            history.set(Vec::new());
                                            let body = if wf.is_empty() {
                                                serde_json::json!({})
                                            } else {
                                                serde_json::json!({ "workflowId": wf })
                                            };
                                            match crate::api::post_json("/api/threads", body).await {
                                                Ok(created) => {
                                                    if let Some(t) = created.get("thread") {
                                                        thread.set(Some(t.clone()));
                                                    }
                                                    text.set(String::new());
                                                    pending_attachment.set(None);
                                                    if let Ok(h) =
                                                        crate::api::get_json(&threads_list_url(&wf))
                                                            .await
                                                    {
                                                        history.set(
                                                            h.get("threads")
                                                                .and_then(|x| x.as_array())
                                                                .cloned()
                                                                .unwrap_or_default(),
                                                        );
                                                    }
                                                }
                                                Err(e) => {
                                                    thread.set(None);
                                                    err.set(Some(e));
                                                }
                                            }
                                        });
                                    },
                                    "Clear all"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
