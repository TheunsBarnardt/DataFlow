use dioxus::prelude::*;
use tw_merge::tw_merge;

use crate::components::ui::button::{Button, ButtonSize};
use crate::components::ui::input_group::{InputGroup, InputGroupAddon, InputGroupAddonAlign};

#[component]
pub fn InputPromptTools(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!("flex items-center gap-1", class.as_deref().unwrap_or(""));
    rsx! { div { "data-name": "InputPromptTools", class: "{merged}", {children} } }
}

#[component]
pub fn InputPrompt(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!("overflow-hidden", class.as_deref().unwrap_or(""));
    rsx! { InputGroup { class: merged, {children} } }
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
    let merged = tw_merge!(
        "flex-1 resize-none rounded-none border-0 bg-transparent py-3 px-3 \
         field-sizing-content min-h-[52px] max-h-48 text-sm shadow-none \
         focus-visible:ring-0 dark:bg-transparent placeholder:text-muted-foreground \
         disabled:cursor-not-allowed disabled:opacity-50",
        class.as_deref().unwrap_or("")
    );

    rsx! {
        textarea {
            "data-slot": "input-group-control",
            class: "{merged}",
            placeholder: "{placeholder}",
            value: "{value()}",
            disabled: disabled,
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
        "border-t px-2 py-2 justify-between gap-1",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        InputGroupAddon {
            align: InputGroupAddonAlign::BlockEnd,
            class: merged,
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
