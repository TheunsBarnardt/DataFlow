use dioxus::prelude::*;

use crate::components::panels::ChatPanel;

/// OpenBot-inspired Home: conversations as the entrypoint to create flows and APIs.
#[component]
pub fn ConversationsPanel(
    on_open_workflow: EventHandler<String>,
    on_open_api_project: EventHandler<String>,
    on_create_workflow: EventHandler<()>,
    on_create_api_project: EventHandler<()>,
    #[props(default)] refresh_key: u32,
) -> Element {
    let _ = refresh_key;

    rsx! {
        div { class: "flex h-full min-h-0 flex-col",
            ChatPanel {
                home_mode: true,
                compact: false,
                on_open_workflow: Some(on_open_workflow),
                on_open_api_project: Some(on_open_api_project),
                on_create_workflow_quick: Some(on_create_workflow),
                on_create_api_project_quick: Some(on_create_api_project),
            }
        }
    }
}
