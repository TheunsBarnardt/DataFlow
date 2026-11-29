use dioxus::prelude::*;
use tw_merge::tw_merge;

use crate::components::ui::button::{Button, ButtonSize};

#[component]
pub fn InputPromptTools(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!("flex items-center gap-1", class.as_deref().unwrap_or(""));
    rsx! { div { "data-name": "InputPromptTools", class: "{merged}", {children} } }
}

/// Chat composer shell. Layout is explicit `flex-col` + `h-auto` — do not rely on
/// InputGroup `has-[…]` variants (those classes are often missing from the built CSS,
/// which crushed the textarea to zero width inside an `h-9` row).
#[component]
pub fn InputPrompt(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "border-input dark:bg-input/30 relative flex h-auto w-full min-w-0 flex-col \
         overflow-hidden rounded-md border shadow-xs outline-none \
         focus-within:border-ring focus-within:ring-ring/50 focus-within:ring-[3px]",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div {
            "data-name": "InputPrompt",
            "data-slot": "input-prompt",
            role: "group",
            class: "{merged}",
            {children}
        }
    }
}

#[component]
pub fn InputPromptTextarea(
    value: Signal<String>,
    #[props(default)] placeholder: Option<String>,
    #[props(default)] class: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default)] on_submit: Option<EventHandler<()>>,
) -> Element {
    let placeholder = placeholder.unwrap_or_else(|| "Write a message...".to_string());
    // min-h-[64px] is present in assets/tailwind.css; min-h-[52px] / field-sizing-* are not.
    let merged = tw_merge!(
        "w-full min-h-[64px] max-h-48 resize-none rounded-none border-0 bg-transparent \
         px-3 py-3 text-sm leading-5 shadow-none outline-none \
         placeholder:text-muted-foreground disabled:cursor-not-allowed disabled:opacity-50",
        class.as_deref().unwrap_or("")
    );

    rsx! {
        textarea {
            "data-slot": "input-prompt-control",
            class: "{merged}",
            placeholder: "{placeholder}",
            value: "{value()}",
            disabled: disabled,
            // Browser/WebView spellcheck + right-click suggestions (see main.rs context menu).
            spellcheck: true,
            lang: "en",
            rows: 2,
            oninput: move |ev| value.set(ev.value()),
            onkeydown: move |ev| {
                if disabled {
                    return;
                }
                if ev.key() == Key::Enter && !ev.modifiers().shift() {
                    ev.prevent_default();
                    if let Some(cb) = on_submit {
                        cb.call(());
                    }
                }
            }
        }
    }
}

#[component]
pub fn InputPromptFooter(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "flex w-full items-center justify-between gap-1 border-t px-2 py-2",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div {
            "data-name": "InputPromptFooter",
            "data-slot": "input-prompt-footer",
            class: "{merged}",
            {children}
        }
    }
}

#[component]
pub fn InputPromptSubmit(
    #[props(default)] disabled: bool,
    #[props(default)] class: Option<String>,
    #[props(default)] onclick: Option<EventHandler<MouseEvent>>,
    children: Element,
) -> Element {
    let merged = tw_merge!("size-8 rounded-full", class.as_deref().unwrap_or(""));
    rsx! {
        Button {
            size: ButtonSize::Icon,
            class: Some(merged),
            r#type: Some("button".into()),
            disabled: disabled,
            onclick: onclick,
            {children}
        }
    }
}
