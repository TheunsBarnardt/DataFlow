use dioxus::prelude::*;
use tw_merge::tw_merge;

#[component]
pub fn Spinner(#[props(default)] class: Option<String>) -> Element {
    let merged = tw_merge!(
        "size-4 animate-spin rounded-full border-2 border-muted-foreground/30 border-t-muted-foreground",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        span {
            "data-name": "Spinner",
            role: "status",
            "aria-label": "Loading",
            class: "{merged}",
        }
    }
}
