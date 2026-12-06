use dioxus::prelude::*;
use std::collections::{HashMap, HashSet};

use crate::components::icons::{Folder, MoreHorizontal, Pencil, Plus, Search, Trash2};
use crate::components::panels::{format_local_datetime, json_bool, json_id, json_string};
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, Card, ConfirmDeleteDialog, Empty,
    EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle, Input, PageLoader,
    Switch,
};

#[derive(Clone, PartialEq)]
struct FolderRow {
    id: String,
    name: String,
    parent_id: Option<String>,
    sort_order: i32,
}

fn folder_from_json(v: &serde_json::Value) -> Option<FolderRow> {
    let id = json_id(v);
    if id.is_empty() {
        return None;
    }
    Some(FolderRow {
        id,
        name: v
            .get("name")
            .map(json_string)
            .unwrap_or_else(|| "Folder".into()),
        parent_id: v
            .get("parentId")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        sort_order: v.get("sortOrder").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
    })
}

#[component]
pub fn WorkflowList(
    on_open: EventHandler<String>,
    on_create: EventHandler<()>,
    on_toggle_enabled: EventHandler<(String, bool)>,
    #[props(default)] refresh_key: u32,
    #[props(default)] creating: bool,
    #[props(default)] exclude_api: bool,
    #[props(default)] api_only: bool,
) -> Element {
    let mut workflows = use_signal(Vec::<serde_json::Value>::new);
    let mut folders = use_signal(Vec::<FolderRow>::new);
    let mut query = use_signal(String::new);
    let mut err = use_signal(|| None::<String>);
    let mut creating_local = use_signal(|| false);
    let mut loading = use_signal(|| true);
    let mut menu_for = use_signal(|| None::<String>);
    let mut confirm_delete = use_signal(|| None::<(String, String)>);
    let mut editing = use_signal(|| None::<(String, String, Option<String>)>);
    let mut busy = use_signal(|| false);
    let mut expanded = use_signal(HashSet::<String>::new);
    let mut folder_menu = use_signal(|| None::<String>);
    let mut folder_rename = use_signal(|| None::<(String, String)>);
    let mut confirm_delete_folder = use_signal(|| None::<(String, String)>);
    let mut drag_payload = use_signal(|| None::<String>);

    let create_busy = creating || creating_local();

    let reload = move || {
        spawn(async move {
            let wf = crate::platform_sleep::with_timeout_result(
                std::time::Duration::from_secs(20),
                "Timed out loading workflows — is the engine running on :8788?".into(),
                crate::api::get_json("/api/workflows"),
            )
            .await;
            if let Ok(v) = wf {
                workflows.set(
                    v.get("workflows")
                        .and_then(|w| w.as_array())
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            let fd = crate::platform_sleep::with_timeout_result(
                std::time::Duration::from_secs(20),
                "Timed out loading folders — is the engine running on :8788?".into(),
                crate::api::get_json("/api/folders"),
            )
            .await;
            if let Ok(v) = fd {
                let list = v
                    .get("folders")
                    .and_then(|w| w.as_array())
                    .cloned()
                    .unwrap_or_default();
                let rows: Vec<FolderRow> = list.iter().filter_map(folder_from_json).collect();
                let mut exp = expanded();
                for f in &rows {
                    exp.insert(f.id.clone());
                }
                expanded.set(exp);
                folders.set(rows);
            }
        });
    };

    use_effect(move || {
        let _ = refresh_key;
        loading.set(true);
        spawn(async move {
            let wf = crate::platform_sleep::with_timeout_result(
                std::time::Duration::from_secs(20),
                "Timed out loading workflows — is the engine running on :8788?".into(),
                crate::api::get_json("/api/workflows"),
            )
            .await;
            let fd = crate::platform_sleep::with_timeout_result(
                std::time::Duration::from_secs(20),
                "Timed out loading folders — is the engine running on :8788?".into(),
                crate::api::get_json("/api/folders"),
            )
            .await;
            match wf {
                Ok(v) => {
                    workflows.set(
                        v.get("workflows")
                            .and_then(|w| w.as_array())
                            .cloned()
                            .unwrap_or_default(),
                    );
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            match fd {
                Ok(v) => {
                    let list = v
                        .get("folders")
                        .and_then(|w| w.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let rows: Vec<FolderRow> = list.iter().filter_map(folder_from_json).collect();
                    let mut exp = HashSet::new();
                    for f in &rows {
                        exp.insert(f.id.clone());
                    }
                    expanded.set(exp);
                    folders.set(rows);
                }
                Err(e) => {
                    // Keep workflows visible; surface folder load failure.
                    if err().is_none() {
                        err.set(Some(format!("Folders failed to load: {e}")));
                    }
                    folders.set(vec![]);
                }
            }
            loading.set(false);
        });
    });

    let q = query().trim().to_lowercase();
    let filtered: Vec<serde_json::Value> = workflows()
        .into_iter()
        .filter(|w| {
            let kind = w
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            // Null/empty apiProjectId must not count — JSON null is still `.is_some()`.
            let api_project = w
                .get("apiProjectId")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_some();
            let is_api = kind == "apiEndpoint" || api_project;
            if exclude_api && is_api {
                return false;
            }
            if api_only && !is_api {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let name = w.get("name").map(json_string).unwrap_or_default();
            name.to_lowercase().contains(&q)
        })
        .collect();

    let folder_rows = folders();
    let children_of = |parent: Option<&str>| -> Vec<FolderRow> {
        let mut kids: Vec<FolderRow> = folder_rows
            .iter()
            .filter(|f| f.parent_id.as_deref() == parent)
            .cloned()
            .collect();
        kids.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        kids
    };

    let mut by_folder: HashMap<Option<String>, Vec<serde_json::Value>> = HashMap::new();
    for w in filtered.iter().cloned() {
        let fid = w
            .get("folderId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        by_folder.entry(fid).or_default().push(w);
    }

    let render_workflow_row = move |w: serde_json::Value, depth: usize| {
        let id = json_id(&w);
        let name = w
            .get("name")
            .map(json_string)
            .unwrap_or_else(|| "Untitled".into());
        let enabled = json_bool(&w, "enabled", false);
        let version = w.get("version").map(json_string).unwrap_or_else(|| "1".into());
        let updated = format_local_datetime(&w.get("updatedAt").map(json_string).unwrap_or_default());
        let folder_id = w
            .get("folderId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let id_open = id.clone();
        let id_toggle = id.clone();
        let id_menu = id.clone();
        let id_ctx = id.clone();
        let id_drag = id.clone();
        let menu_open = menu_for().as_deref() == Some(id.as_str());
        let pad = 12 + depth * 16;
        let edit_id = id.clone();
        let edit_name = name.clone();
        let edit_folder = folder_id.clone();
        let del_id = id.clone();
        let del_name = name.clone();
        rsx! {
            div {
                key: "wf-{id}",
                class: "relative flex w-full items-center gap-3 border-b px-4 py-3 text-sm last:border-b-0 hover:bg-muted/50",
                style: "padding-left:{pad}px",
                draggable: "true",
                ondragstart: move |_| {
                    drag_payload.set(Some(format!("workflow:{id_drag}")));
                },
                oncontextmenu: move |e| {
                    e.prevent_default();
                    e.stop_propagation();
                    menu_for.set(Some(id_ctx.clone()));
                },
                button {
                    class: "min-w-0 flex-1 truncate text-left font-medium",
                    onclick: move |_| on_open.call(id_open.clone()),
                    "{name}"
                }
                div { class: "shrink-0", style: "width:100px",
                    Switch {
                        checked: enabled,
                        size: Some("sm".into()),
                        on_checked_change: move |checked| {
                            let id_for_api = id_toggle.clone();
                            workflows.with_mut(|list| {
                                for w in list.iter_mut() {
                                    if json_id(w) == id_for_api {
                                        if let Some(obj) = w.as_object_mut() {
                                            obj.insert("enabled".into(), serde_json::json!(checked));
                                        }
                                    }
                                }
                            });
                            on_toggle_enabled.call((id_for_api, checked));
                        },
                    }
                }
                div { class: "shrink-0 text-muted-foreground", style: "width:120px", "v{version}" }
                div { class: "shrink-0 truncate text-xs text-muted-foreground", style: "width:140px", "{updated}" }
                div { class: "relative flex w-10 shrink-0 justify-end",
                    button {
                        r#type: "button",
                        class: "rounded-md p-1.5 text-muted-foreground hover:bg-muted hover:text-foreground",
                        onclick: move |e| {
                            e.stop_propagation();
                            if menu_for().as_deref() == Some(id_menu.as_str()) {
                                menu_for.set(None);
                            } else {
                                menu_for.set(Some(id_menu.clone()));
                            }
                        },
                        MoreHorizontal { class: Some("h-4 w-4".into()) }
                    }
                    if menu_open {
                        div {
                            class: "absolute right-0 top-full z-50 mt-1 min-w-[10rem] rounded-md border bg-popover p-1 text-popover-foreground text-sm shadow-md",
                            onclick: move |e| e.stop_propagation(),
                            button {
                                r#type: "button",
                                class: "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 hover:bg-accent",
                                onclick: move |_| {
                                    menu_for.set(None);
                                    editing.set(Some((edit_id.clone(), edit_name.clone(), edit_folder.clone())));
                                },
                                Pencil { class: Some("h-4 w-4".into()) }
                                "Edit"
                            }
                            button {
                                r#type: "button",
                                class: "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-destructive hover:bg-destructive/10",
                                onclick: move |_| {
                                    menu_for.set(None);
                                    confirm_delete.set(Some((del_id.clone(), del_name.clone())));
                                },
                                Trash2 { class: Some("h-4 w-4".into()) }
                                "Delete"
                            }
                        }
                    }
                }
            }
        }
    };

    // Recursive folder renderer via iterative stack to avoid dioxus recursion limits in rsx.
    let mut tree_blocks: Vec<Element> = Vec::new();
    {
        let mut visited_folders: HashSet<String> = HashSet::new();
        let mut stack: Vec<(Option<String>, usize)> = vec![(None, 0)];
        while let Some((parent, depth)) = stack.pop() {
            let kids = children_of(parent.as_deref());
            // push in reverse so left-to-right order is preserved when popping
            for folder in kids.into_iter().rev() {
                let fid = folder.id.clone();
                if !visited_folders.insert(fid.clone()) {
                    continue;
                }
                let fname = folder.name.clone();
                let is_open = expanded().contains(&fid);
                let pad = 12 + depth * 16;
                let fid_toggle = fid.clone();
                let fid_drop = fid.clone();
                let fid_drag = fid.clone();
                let fid_menu = fid.clone();
                let fid_rename = fid.clone();
                let fname_rename = fname.clone();
                let fid_del = fid.clone();
                let fid_del2 = fid.clone();
                let fname_del = fname.clone();
                let menu_open = folder_menu().as_deref() == Some(fid.as_str());
                tree_blocks.push(rsx! {
                    div {
                        key: "{fid}",
                        class: "flex w-full items-center gap-2 border-b bg-muted/30 px-4 py-2 text-sm",
                        style: "padding-left:{pad}px",
                        draggable: "true",
                        ondragstart: move |_| {
                            drag_payload.set(Some(format!("folder:{fid_drag}")));
                        },
                        ondragover: move |e| e.prevent_default(),
                        ondrop: move |e| {
                            e.prevent_default();
                            let Some(payload) = drag_payload() else { return };
                            drag_payload.set(None);
                            let target = fid_drop.clone();
                            spawn(async move {
                                if let Some(wid) = payload.strip_prefix("workflow:") {
                                    let _ = crate::api::patch_json(
                                        &format!("/api/workflows/{wid}"),
                                        serde_json::json!({ "folderId": target }),
                                    )
                                    .await;
                                } else if let Some(sid) = payload.strip_prefix("folder:") {
                                    if sid != target {
                                        let _ = crate::api::put_json(
                                            &format!("/api/folders/{sid}"),
                                            serde_json::json!({ "parentId": target }),
                                        )
                                        .await;
                                    }
                                }
                            });
                            reload();
                        },
                        button {
                            class: "w-5 shrink-0 text-xs text-muted-foreground",
                            onclick: move |_| {
                                expanded.with_mut(|set| {
                                    if !set.remove(&fid_toggle) {
                                        set.insert(fid_toggle.clone());
                                    }
                                });
                            },
                            if is_open { "▾" } else { "▸" }
                        }
                        Folder { class: Some("h-3.5 w-3.5 shrink-0 text-muted-foreground".into()) }
                        span { class: "min-w-0 flex-1 truncate font-medium", "{fname}" }
                        button {
                            r#type: "button",
                            class: "rounded-md p-1 text-muted-foreground hover:bg-muted",
                            onclick: move |e| {
                                e.stop_propagation();
                                if folder_menu().as_deref() == Some(fid_menu.as_str()) {
                                    folder_menu.set(None);
                                } else {
                                    folder_menu.set(Some(fid_menu.clone()));
                                }
                            },
                            MoreHorizontal { class: Some("h-4 w-4".into()) }
                        }
                        if menu_open {
                            div {
                                class: "absolute right-4 z-50 mt-8 min-w-[10rem] rounded-md border bg-popover p-1 text-sm shadow-md",
                                button {
                                    class: "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 hover:bg-accent",
                                    onclick: move |_| {
                                        folder_menu.set(None);
                                        folder_rename.set(Some((fid_rename.clone(), fname_rename.clone())));
                                    },
                                    "Rename"
                                }
                                button {
                                    class: "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 hover:bg-accent",
                                    onclick: move |_| {
                                        folder_menu.set(None);
                                        let parent = Some(fid_del.clone());
                                        spawn(async move {
                                            let _ = crate::api::post_json(
                                                "/api/folders",
                                                serde_json::json!({ "name": "New folder", "parentId": parent }),
                                            )
                                            .await;
                                        });
                                        reload();
                                    },
                                    "New subfolder"
                                }
                                button {
                                    class: "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-destructive hover:bg-destructive/10",
                                    onclick: move |_| {
                                        folder_menu.set(None);
                                        confirm_delete_folder.set(Some((fid_del2.clone(), fname_del.clone())));
                                    },
                                    "Delete"
                                }
                            }
                        }
                    }
                });
                if is_open {
                    // queue children folders later by pushing to stack, then workflows under this folder
                    let wfs = by_folder.get(&Some(fid.clone())).cloned().unwrap_or_default();
                    for w in wfs.into_iter().rev() {
                        tree_blocks.push(render_workflow_row(w, depth + 1));
                    }
                    stack.push((Some(fid), depth + 1));
                }
            }
        }
        // Folders with a missing/cyclic parentId are never reached from root —
        // promote them (and their workflows) so Projects isn't empty.
        let mut orphan_folders: Vec<FolderRow> = folder_rows
            .iter()
            .filter(|f| !visited_folders.contains(&f.id))
            .cloned()
            .collect();
        orphan_folders.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        for folder in orphan_folders {
            let fid = folder.id.clone();
            visited_folders.insert(fid.clone());
            let fname = folder.name.clone();
            let is_open = expanded().contains(&fid);
            let fid_toggle = fid.clone();
            tree_blocks.push(rsx! {
                div {
                    key: "orphan-folder-{fid}",
                    class: "flex w-full items-center gap-2 border-b bg-muted/30 px-4 py-2 text-sm",
                    button {
                        class: "w-5 shrink-0 text-xs text-muted-foreground",
                        onclick: move |_| {
                            expanded.with_mut(|set| {
                                if !set.remove(&fid_toggle) {
                                    set.insert(fid_toggle.clone());
                                }
                            });
                        },
                        if is_open { "▾" } else { "▸" }
                    }
                    Folder { class: Some("h-3.5 w-3.5 shrink-0 text-muted-foreground".into()) }
                    span { class: "min-w-0 flex-1 truncate font-medium", "{fname}" }
                }
            });
            if is_open {
                let wfs = by_folder.get(&Some(fid.clone())).cloned().unwrap_or_default();
                for w in wfs {
                    tree_blocks.push(render_workflow_row(w, 1));
                }
            }
        }

        // Root workflows (no folder) + orphans (folderId set but folder missing from API)
        let root_wfs = by_folder.get(&None).cloned().unwrap_or_default();
        for w in root_wfs {
            tree_blocks.push(render_workflow_row(w, 0));
        }
        for (fid, wfs) in by_folder.iter() {
            let Some(fid) = fid else { continue };
            if visited_folders.contains(fid) {
                continue;
            }
            for w in wfs {
                tree_blocks.push(render_workflow_row(w.clone(), 0));
            }
        }
        // Root drop zone for unfiling
        let root_key = "root-drop-zone".to_string();
        tree_blocks.insert(
            0,
            rsx! {
                div {
                    key: "{root_key}",
                    class: "border-b border-dashed px-4 py-1.5 text-[11px] text-muted-foreground",
                    ondragover: move |e| e.prevent_default(),
                    ondrop: move |e| {
                        e.prevent_default();
                        let Some(payload) = drag_payload() else { return };
                        drag_payload.set(None);
                        spawn(async move {
                            if let Some(wid) = payload.strip_prefix("workflow:") {
                                let _ = crate::api::patch_json(
                                    &format!("/api/workflows/{wid}"),
                                    serde_json::json!({ "folderId": serde_json::Value::Null }),
                                )
                                .await;
                            } else if let Some(sid) = payload.strip_prefix("folder:") {
                                let _ = crate::api::put_json(
                                    &format!("/api/folders/{sid}"),
                                    serde_json::json!({ "parentId": serde_json::Value::Null }),
                                )
                                .await;
                            }
                        });
                        reload();
                    },
                    "Drop here for root · drag flows onto folders"
                }
            },
        );
    }

    let folder_options = folders();

    rsx! {
        div { class: "flex h-full flex-col",
            div { class: "flex flex-wrap items-end justify-between gap-3 border-b px-6 py-5",
                div {
                    h1 { class: "text-2xl font-semibold tracking-tight", "Projects" }
                    p { class: "mt-1 text-sm text-muted-foreground",
                        "Your workflows and projects"
                    }
                }
                div { class: "flex items-center gap-2",
                    div { class: "relative",
                        Search { class: Some("pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-muted-foreground".into()) }
                        Input {
                            class: Some("w-56 pl-8".into()),
                            placeholder: Some("Search workflows…".into()),
                            value: query(),
                            oninput: move |e: FormEvent| query.set(e.value()),
                        }
                    }
                    Button {
                        variant: crate::components::ui::ButtonVariant::Outline,
                        disabled: busy(),
                        onclick: move |_| {
                            busy.set(true);
                            spawn(async move {
                                let _ = crate::api::post_json(
                                    "/api/folders",
                                    serde_json::json!({ "name": "New folder" }),
                                )
                                .await;
                                busy.set(false);
                            });
                            reload();
                        },
                        Folder { class: Some("h-4 w-4".into()) }
                        "New folder"
                    }
                    Button {
                        disabled: create_busy,
                        onclick: move |_| {
                            creating_local.set(true);
                            spawn(async move {
                                let body = serde_json::json!({ "name": "New workflow" });
                                let res = crate::api::post_json("/api/workflows", body).await;
                                creating_local.set(false);
                                match res {
                                    Ok(v) => {
                                        if let Some(id) = v.get("workflow").map(json_id).filter(|s| !s.is_empty()) {
                                            on_create.call(());
                                            on_open.call(id);
                                        } else {
                                            on_create.call(());
                                        }
                                    }
                                    Err(e) => err.set(Some(e)),
                                }
                            });
                        },
                        Plus { class: Some("h-4 w-4".into()) }
                        "Create workflow"
                    }
                }
            }

            if let Some(message) = err() {
                Alert {
                    variant: AlertVariant::Destructive,
                    class: Some("shrink-0 rounded-none border-x-0 border-t-0 border-b".into()),
                    AlertDescription {
                        class: Some("text-destructive".into()),
                        "{message}"
                    }
                }
            }

            if loading() {
                PageLoader { label: "Loading projects…" }
            } else {
                div { class: "min-h-0 flex-1 overflow-y-auto",
                    div { class: "p-6",
                        Card {
                            class: Some(if menu_for().is_some() || folder_menu().is_some() {
                                "relative z-50 overflow-visible p-0 gap-0".into()
                            } else {
                                "overflow-hidden p-0 gap-0".into()
                            }),
                            div {
                                class: "flex w-full items-center gap-3 border-b bg-muted/40 px-4 py-2 text-xs font-medium uppercase tracking-wide text-muted-foreground",
                                div { class: "min-w-0 flex-1", "Name" }
                                div { class: "shrink-0", style: "width:100px", "Status" }
                                div { class: "shrink-0", style: "width:120px", "Version" }
                                div { class: "shrink-0", style: "width:140px", "Updated" }
                                div { class: "w-10 shrink-0" }
                            }
                            for block in tree_blocks.into_iter() {
                                {block}
                            }
                            if filtered.is_empty() {
                                Empty { class: Some("border-0 py-12".into()),
                                    EmptyHeader {
                                        EmptyMedia { variant: EmptyMediaVariant::Icon,
                                            Folder { class: Some("size-5".into()) }
                                        }
                                        EmptyTitle { class: Some("text-sm".into()), "No workflows yet" }
                                        EmptyDescription {
                                            if folder_rows.is_empty() {
                                                "Create one to open the editor."
                                            } else {
                                                "No non-API workflows in these folders."
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if menu_for().is_some() || folder_menu().is_some() {
                div {
                    class: "fixed inset-0 z-40",
                    onclick: move |_| {
                        menu_for.set(None);
                        folder_menu.set(None);
                    },
                }
            }

            if let Some((edit_id, edit_name, edit_folder)) = editing() {
                {
                    let edit_id_save = edit_id.clone();
                    let edit_id_name = edit_id.clone();
                    let edit_id_folder = edit_id.clone();
                    let folder_opts = folder_options.clone();
                    rsx! {
                        div {
                            class: "fixed inset-0 z-[200] flex items-center justify-center bg-black/50 p-4 backdrop-blur-[1px]",
                            onclick: move |_| editing.set(None),
                            div {
                                class: "w-full max-w-sm rounded-xl border bg-card p-5 shadow-2xl",
                                onclick: move |e| e.stop_propagation(),
                                role: "dialog",
                                "aria-modal": "true",
                                h2 { class: "text-lg font-semibold", "Edit project" }
                                p { class: "mt-2 text-sm text-muted-foreground", "Change the workflow name or folder." }
                                Input {
                                    class: Some("mt-4".into()),
                                    value: edit_name.clone(),
                                    oninput: move |e: FormEvent| {
                                        let folder = editing().and_then(|(_, _, f)| f);
                                        editing.set(Some((edit_id_name.clone(), e.value(), folder)));
                                    },
                                }
                                label { class: "mt-3 block text-xs font-medium text-muted-foreground", "Folder" }
                                select {
                                    class: "mt-1 w-full rounded-md border bg-background px-3 py-2 text-sm",
                                    value: edit_folder.clone().unwrap_or_default(),
                                    onchange: move |e: FormEvent| {
                                        let name = editing().map(|(_, n, _)| n).unwrap_or_default();
                                        let v = e.value();
                                        let folder = if v.is_empty() { None } else { Some(v) };
                                        editing.set(Some((edit_id_folder.clone(), name, folder)));
                                    },
                                    option { value: "", "(root)" }
                                    for f in folder_opts.iter() {
                                        option { value: "{f.id}", "{f.name}" }
                                    }
                                }
                                div { class: "mt-5 flex justify-end gap-2",
                                    Button {
                                        variant: crate::components::ui::ButtonVariant::Ghost,
                                        disabled: busy(),
                                        onclick: move |_| editing.set(None),
                                        "Cancel"
                                    }
                                    Button {
                                        disabled: busy(),
                                        onclick: move |_| {
                                            let id = edit_id_save.clone();
                                            let (name, folder) = editing()
                                                .map(|(_, n, f)| (n.trim().to_string(), f))
                                                .unwrap_or_default();
                                            if name.is_empty() {
                                                return;
                                            }
                                            busy.set(true);
                                            spawn(async move {
                                                // Load full doc then put with name + folderId
                                                match crate::api::get_json(&format!("/api/workflows/{id}")).await {
                                                    Ok(v) => {
                                                        let mut body = v.get("workflow").cloned().unwrap_or(v);
                                                        if let Some(obj) = body.as_object_mut() {
                                                            obj.insert("name".into(), serde_json::json!(name));
                                                            match folder {
                                                                Some(fid) => {
                                                                    obj.insert("folderId".into(), serde_json::json!(fid));
                                                                }
                                                                None => {
                                                                    obj.insert("folderId".into(), serde_json::Value::Null);
                                                                }
                                                            }
                                                            obj.remove("_id");
                                                        }
                                                        match crate::api::put_json(
                                                            &format!("/api/workflows/{id}"),
                                                            body,
                                                        )
                                                        .await
                                                        {
                                                            Ok(_) => {
                                                                editing.set(None);
                                                                err.set(None);
                                                            }
                                                            Err(e) => err.set(Some(e)),
                                                        }
                                                    }
                                                    Err(e) => err.set(Some(e)),
                                                }
                                                busy.set(false);
                                            });
                                            reload();
                                        },
                                        "Save"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some((fid, fname)) = folder_rename() {
                {
                    let fid_save = fid.clone();
                    rsx! {
                        div {
                            class: "fixed inset-0 z-[200] flex items-center justify-center bg-black/50 p-4",
                            onclick: move |_| folder_rename.set(None),
                            div {
                                class: "w-full max-w-sm rounded-xl border bg-card p-5 shadow-2xl",
                                onclick: move |e| e.stop_propagation(),
                                h2 { class: "text-lg font-semibold", "Rename folder" }
                                Input {
                                    class: Some("mt-4".into()),
                                    value: fname.clone(),
                                    oninput: move |e: FormEvent| {
                                        folder_rename.set(Some((fid.clone(), e.value())));
                                    },
                                }
                                div { class: "mt-5 flex justify-end gap-2",
                                    Button {
                                        variant: crate::components::ui::ButtonVariant::Ghost,
                                        onclick: move |_| folder_rename.set(None),
                                        "Cancel"
                                    }
                                    Button {
                                        onclick: move |_| {
                                            let id = fid_save.clone();
                                            let name = folder_rename()
                                                .map(|(_, n)| n.trim().to_string())
                                                .unwrap_or_default();
                                            if name.is_empty() { return; }
                                            spawn(async move {
                                                let _ = crate::api::put_json(
                                                    &format!("/api/folders/{id}"),
                                                    serde_json::json!({ "name": name }),
                                                )
                                                .await;
                                            });
                                            folder_rename.set(None);
                                            reload();
                                        },
                                        "Save"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some((del_id, del_name)) = confirm_delete() {
                {
                    let del_id_confirm = del_id.clone();
                    let description = format!(
                        "This will permanently delete \"{del_name}\" and its run history. This action cannot be undone."
                    );
                    rsx! {
                        ConfirmDeleteDialog {
                            title: "Delete project?".to_string(),
                            description,
                            busy: busy(),
                            on_cancel: move |_| confirm_delete.set(None),
                            on_confirm: move |_| {
                                let id = del_id_confirm.clone();
                                busy.set(true);
                                spawn(async move {
                                    match crate::api::delete_json(&format!("/api/workflows/{id}")).await {
                                        Ok(_) => {
                                            confirm_delete.set(None);
                                            err.set(None);
                                        }
                                        Err(e) => err.set(Some(e)),
                                    }
                                    busy.set(false);
                                });
                                reload();
                            },
                        }
                    }
                }
            }

            if let Some((fid, fname)) = confirm_delete_folder() {
                {
                    let fid_confirm = fid.clone();
                    let description = format!(
                        "Delete folder \"{fname}\"? Workflows and subfolders move to the parent."
                    );
                    rsx! {
                        ConfirmDeleteDialog {
                            title: "Delete folder?".to_string(),
                            description,
                            busy: busy(),
                            on_cancel: move |_| confirm_delete_folder.set(None),
                            on_confirm: move |_| {
                                let id = fid_confirm.clone();
                                busy.set(true);
                                spawn(async move {
                                    let _ = crate::api::delete_json(&format!("/api/folders/{id}")).await;
                                    busy.set(false);
                                });
                                confirm_delete_folder.set(None);
                                reload();
                            },
                        }
                    }
                }
            }
        }
    }
}
