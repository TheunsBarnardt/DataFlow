use std::sync::Mutex;

use dioxus::prelude::*;

use crate::components::flow::node_glyphs::NodeGlyph;
use crate::components::icons::{Search, Zap};
use crate::components::panels::json_string;
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant,
    Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle, Input,
    Item, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemMediaVariant, ItemSize,
    ItemTitle, ItemVariant, PageLoader,
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum NodesPanelVariant {
    #[default]
    List,
    Grid,
}

#[derive(Clone, PartialEq)]
pub struct NodeCatalogItem {
    pub node_type: String,
    pub label: String,
    pub category: String,
    pub description: String,
}

const RECENT_LIMIT: usize = 8;
static RECENT_TYPES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static NODES_CACHE: Mutex<Option<Vec<serde_json::Value>>> = Mutex::new(None);

fn read_recent_types() -> Vec<String> {
    RECENT_TYPES
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn read_nodes_cache() -> Option<Vec<serde_json::Value>> {
    NODES_CACHE.lock().ok().and_then(|g| g.clone())
}

fn write_nodes_cache(list: Vec<serde_json::Value>) {
    if let Ok(mut g) = NODES_CACHE.lock() {
        *g = Some(list);
    }
}

fn push_recent_type(node_type: &str) -> Vec<String> {
    let mut next = vec![node_type.to_string()];
    next.extend(
        read_recent_types()
            .into_iter()
            .filter(|t| t != node_type),
    );
    next.truncate(RECENT_LIMIT);
    if let Ok(mut g) = RECENT_TYPES.lock() {
        *g = next.clone();
    }
    next
}

fn node_from_json(n: &serde_json::Value) -> Option<NodeCatalogItem> {
    let category = n
        .get("category")
        .map(json_string)
        .unwrap_or_else(|| "general".into());
    let label = n
        .get("label")
        .or_else(|| n.get("name"))
        .map(json_string)
        .unwrap_or_default();
    let node_type = n.get("type").map(json_string).unwrap_or_default();
    if node_type.is_empty() {
        return None;
    }
    let description = n.get("description").map(json_string).unwrap_or_default();
    Some(NodeCatalogItem {
        node_type,
        label,
        category,
        description,
    })
}

fn node_color(category: &str) -> &'static str {
    match category {
        "trigger" => "#f59e0b",
        "control" => "#8b5cf6",
        "api" => "#3b82f6",
        "data" => "#06b6d4",
        "files" => "#64748b",
        "email" => "#ec4899",
        "microsoft" => "#0078d4",
        _ => "#64748b",
    }
}

fn kind_matches(kind: &str, category: &str) -> bool {
    match kind {
        "triggers" => category == "trigger",
        "actions" => category != "trigger",
        _ => true,
    }
}

#[component]
fn NodePickerList(
    items: Vec<NodeCatalogItem>,
    can_add: bool,
    on_add: EventHandler<NodeCatalogItem>,
) -> Element {
    rsx! {
        ItemGroup { class: Some("gap-0.5".into()),
            for item in items {
                {
                    let catalog = item.clone();
                    let desc = item.description.clone();
                    let show_desc = !desc.is_empty() && !desc.eq_ignore_ascii_case(&item.label);
                    rsx! {
                        button {
                            key: "{item.node_type}",
                            r#type: "button",
                            disabled: !can_add,
                            title: "{item.label} ({item.node_type})",
                            class: "group/row relative w-full rounded-md text-left disabled:pointer-events-none disabled:opacity-50 focus-visible:outline-none",
                            onclick: move |_| on_add.call(catalog.clone()),
                            span {
                                class: "pointer-events-none absolute left-0 top-1/2 h-7 w-0.5 -translate-y-1/2 rounded-full bg-foreground opacity-0 transition-opacity group-hover/row:opacity-100 group-focus-visible/row:opacity-100",
                                "aria-hidden": "true",
                            }
                            Item {
                                variant: ItemVariant::Default,
                                size: ItemSize::Sm,
                                class: Some("w-full flex-nowrap border-transparent bg-transparent py-2.5 pl-3 pr-2 hover:bg-muted/50 group-focus-visible/row:bg-muted/50".into()),
                                ItemMedia {
                                    variant: ItemMediaVariant::Default,
                                    class: Some("self-center text-muted-foreground".into()),
                                    NodeGlyph {
                                        ty: item.node_type.clone(),
                                        class: Some("h-5 w-5".into()),
                                    }
                                }
                                ItemContent { class: Some("min-w-0 gap-0.5".into()),
                                    ItemTitle { class: Some("w-full truncate font-medium".into()),
                                        "{item.label}"
                                    }
                                    if show_desc {
                                        ItemDescription { class: Some("text-xs leading-snug".into()),
                                            "{desc}"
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
pub fn NodesPanel(
    #[props(default)] compact: bool,
    #[props(default)] hide_header: bool,
    #[props(default)] triggers_only: bool,
    #[props(default)] kind_filter: Option<String>,
    #[props(default)] variant: NodesPanelVariant,
    on_add_node: Option<EventHandler<NodeCatalogItem>>,
    #[props(default = true)] can_add: bool,
) -> Element {
    let initial_kind = if triggers_only {
        "triggers".to_string()
    } else {
        kind_filter.clone().unwrap_or_else(|| "all".to_string())
    };
    let kind_filter_prop = kind_filter.clone();

    let mut query = use_signal(String::new);
    let mut category = use_signal(|| "all".to_string());
    let mut kind = use_signal(move || initial_kind);
    let mut recent_types = use_signal(read_recent_types);

    use_effect(move || {
        if triggers_only {
            kind.set("triggers".to_string());
        } else if let Some(k) = kind_filter_prop.clone() {
            kind.set(k);
        }
    });

    // use_resource (not use_effect+spawn) so the catalog load always settles —
    // the old pattern could leave "Loading nodes…" stuck when the panel remounted.
    let nodes_res = use_resource(|| async move {
        if let Some(cached) = read_nodes_cache() {
            return Ok(cached);
        }
        let v = crate::api::get_json("/api/nodes").await?;
        let list = v
            .get("nodes")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        write_nodes_cache(list.clone());
        Ok::<Vec<serde_json::Value>, String>(list)
    });

    let (raw_nodes, loading, err) = match &*nodes_res.read() {
        Some(Ok(list)) => (list.clone(), false, None::<String>),
        Some(Err(e)) => (read_nodes_cache().unwrap_or_default(), false, Some(e.clone())),
        None => {
            let cached = read_nodes_cache();
            let loading = cached.is_none();
            (cached.unwrap_or_default(), loading, None)
        }
    };

    let all_items: Vec<NodeCatalogItem> = raw_nodes
        .iter()
        .filter_map(node_from_json)
        .collect();

    let categories: Vec<String> = {
        let mut set: Vec<String> = all_items.iter().map(|n| n.category.clone()).collect();
        set.sort();
        set.dedup();
        let mut cats = vec!["all".to_string()];
        cats.extend(set);
        cats
    };

    let q = query().trim().to_lowercase();
    let kind_filter = kind();
    let category_filter = category();

    let filtered: Vec<NodeCatalogItem> = all_items
        .iter()
        .filter(|n| {
            if !kind_matches(&kind_filter, &n.category) {
                return false;
            }
            if category_filter != "all" && n.category != category_filter {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {} {}",
                n.label, n.node_type, n.category, n.description
            )
            .to_lowercase();
            hay.contains(&q)
        })
        .cloned()
        .collect();

    let mut grouped: Vec<(String, Vec<NodeCatalogItem>)> = Vec::new();
    for item in filtered.clone() {
        if let Some((_, list)) = grouped.iter_mut().find(|(c, _)| c == &item.category) {
            list.push(item);
        } else {
            grouped.push((item.category.clone(), vec![item]));
        }
    }
    grouped.sort_by(|a, b| a.0.cmp(&b.0));

    let recent_items: Vec<NodeCatalogItem> = recent_types()
        .into_iter()
        .filter_map(|t| all_items.iter().find(|n| n.node_type == t).cloned())
        .filter(|n| kind_matches(&kind_filter, &n.category))
        .collect();

    let empty = grouped.is_empty();
    let add_handler = on_add_node.clone();
    let show_category_chips = variant == NodesPanelVariant::List;
    let filter_pad = if compact || variant == NodesPanelVariant::Grid {
        "flex flex-col gap-2 border-b p-2"
    } else {
        "flex flex-col gap-2 border-b px-6 py-3"
    };
    let scroll_pad = if compact {
        "flex flex-col gap-4 p-2"
    } else {
        "flex flex-col gap-4 p-6"
    };

    rsx! {
        div { class: "flex h-full flex-col",
            if !hide_header {
                if !compact {
                    div { class: "border-b px-6 py-4",
                        h1 { class: "text-xl font-semibold tracking-tight", "Nodes" }
                        p { class: "text-sm text-muted-foreground",
                            "Browse node types. Open a workflow, then add a node to the canvas."
                        }
                    }
                } else {
                    div { class: "border-b px-3 py-2 text-xs font-medium uppercase text-muted-foreground",
                        "Nodes"
                    }
                }
            }

            div { class: "{filter_pad}",
                Input {
                    placeholder: Some("Search nodes…".into()),
                    value: query(),
                    oninput: move |e: FormEvent| query.set(e.value()),
                }
                div { class: "flex items-center gap-1 rounded-md bg-muted/50 p-0.5",
                    for (k, label) in [("all", "All"), ("triggers", "Triggers"), ("actions", "Actions")] {
                        button {
                            key: "{k}",
                            r#type: "button",
                            disabled: triggers_only && k != "triggers",
                            class: if kind() == k {
                                "flex flex-1 items-center justify-center gap-1 rounded-md bg-card px-2 py-1.5 text-xs font-medium shadow-sm"
                            } else if triggers_only && k != "triggers" {
                                "flex flex-1 items-center justify-center gap-1 rounded-md px-2 py-1.5 text-xs font-medium text-muted-foreground opacity-40"
                            } else {
                                "flex flex-1 items-center justify-center gap-1 rounded-md px-2 py-1.5 text-xs font-medium text-muted-foreground hover:text-foreground"
                            },
                            onclick: move |_| kind.set(k.to_string()),
                            if k == "triggers" {
                                Zap { class: Some("h-3 w-3 text-amber-500".into()) }
                            }
                            "{label}"
                        }
                    }
                }
                if show_category_chips {
                    div { class: "flex flex-wrap gap-1",
                        for c in categories.iter().cloned() {
                            button {
                                key: "{c}",
                                r#type: "button",
                                class: if category() == c {
                                    "rounded-md bg-accent px-2 py-1 text-xs"
                                } else {
                                    "rounded-md px-2 py-1 text-xs text-muted-foreground hover:bg-muted"
                                },
                                onclick: move |_| category.set(c.clone()),
                                "{c}"
                            }
                        }
                    }
                }
            }

            if let Some(message) = err {
                Alert {
                    variant: AlertVariant::Destructive,
                    class: Some("mx-2 shrink-0 sm:mx-4".into()),
                    AlertDescription {
                        class: Some("text-destructive".into()),
                        "{message}"
                    }
                }
            }

            if loading {
                PageLoader { label: "Loading nodes…", class: Some("min-h-[8rem]") }
            } else {
            div { class: "min-h-0 flex-1 overflow-y-auto",
                if variant == NodesPanelVariant::Grid {
                    div { class: "{scroll_pad}",
                        if !recent_items.is_empty() && query().trim().is_empty() {
                            section {
                                div { class: "mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground",
                                    "Recently used"
                                }
                                NodePickerList {
                                    items: recent_items.clone(),
                                    can_add,
                                    on_add: {
                                        let handler = add_handler.clone();
                                        move |item: NodeCatalogItem| {
                                            if can_add {
                                                if let Some(h) = handler.as_ref() {
                                                    recent_types.set(push_recent_type(&item.node_type));
                                                    h.call(item);
                                                }
                                            }
                                        }
                                    },
                                }
                            }
                        }
                        for (cat, items) in grouped.clone() {
                            section {
                                key: "{cat}",
                                div { class: "mb-2 flex items-center gap-2",
                                    h2 { class: "text-xs font-semibold uppercase tracking-wide text-muted-foreground", "{cat}" }
                                    Badge { variant: BadgeVariant::Secondary, "{items.len()}" }
                                }
                                NodePickerList {
                                    items,
                                    can_add,
                                    on_add: {
                                        let handler = add_handler.clone();
                                        move |item: NodeCatalogItem| {
                                            if can_add {
                                                if let Some(h) = handler.as_ref() {
                                                    recent_types.set(push_recent_type(&item.node_type));
                                                    h.call(item);
                                                }
                                            }
                                        }
                                    },
                                }
                            }
                        }
                        if empty {
                            Empty { class: Some("border-0 py-6".into()),
                                EmptyHeader {
                                    EmptyMedia { variant: EmptyMediaVariant::Icon,
                                        Search { class: Some("size-5".into()) }
                                    }
                                    EmptyTitle { class: Some("text-sm".into()), "No nodes match" }
                                    EmptyDescription { "Try a different search or filter." }
                                }
                            }
                        }
                    }
                } else {
                    div { class: "{scroll_pad}",
                        for (cat, items) in grouped.into_iter() {
                            section {
                                key: "{cat}",
                                div { class: "mb-2 flex items-center gap-2",
                                    h2 { class: "text-xs font-semibold uppercase tracking-wide text-muted-foreground", "{cat}" }
                                    Badge { variant: BadgeVariant::Secondary, "{items.len()}" }
                                }
                                div { class: "flex flex-col gap-1",
                                    for item in items.into_iter() {
                                        {
                                            let catalog = item.clone();
                                            let desc = item.description.clone();
                                            let show_desc = !desc.is_empty()
                                                && !desc.eq_ignore_ascii_case(&item.label);
                                            let color = node_color(&item.category);
                                            let handler = add_handler.clone();
                                            rsx! {
                                                div {
                                                    key: "{item.node_type}",
                                                    class: "flex items-start gap-2 rounded-md border bg-card px-2 py-2",
                                                    span {
                                                        class: "mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg text-white shadow-sm",
                                                        style: "background: {color}",
                                                        NodeGlyph {
                                                            ty: item.node_type.clone(),
                                                            class: Some("h-4 w-4".into()),
                                                        }
                                                    }
                                                    div { class: "min-w-0 flex-1",
                                                        div { class: "truncate text-sm font-medium",
                                                            "{item.label}"
                                                        }
                                                        if show_desc {
                                                            p { class: "mt-0.5 line-clamp-2 text-[11px] leading-snug text-muted-foreground",
                                                                "{desc}"
                                                            }
                                                        }
                                                    }
                                                    if let Some(handler) = handler {
                                                        Button {
                                                            size: ButtonSize::Sm,
                                                            variant: ButtonVariant::Outline,
                                                            class: Some("shrink-0".into()),
                                                            disabled: !can_add,
                                                            onclick: move |_| {
                                                                if can_add {
                                                                    recent_types.set(push_recent_type(&catalog.node_type));
                                                                    handler.call(catalog.clone());
                                                                }
                                                            },
                                                            "Add"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if empty {
                            Empty { class: Some("border-0 py-6".into()),
                                EmptyHeader {
                                    EmptyMedia { variant: EmptyMediaVariant::Icon,
                                        Search { class: Some("size-5".into()) }
                                    }
                                    EmptyTitle { class: Some("text-sm".into()), "No nodes match" }
                                    EmptyDescription { "Try a different search or filter." }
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