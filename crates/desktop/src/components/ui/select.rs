//! Rust/UI-styled Select for form fields.
//! Uses a native `<select>` with rust-ui Input visual language so controlled
//! value / option lists work reliably in the desktop WebView.
//! Full portal Select: https://rust-ui.com/docs/components/select

use dioxus::prelude::*;
use tw_merge::tw_merge;

#[component]
pub fn Select(
    #[props(default)] class: Option<String>,
    #[props(default)] id: Option<String>,
    #[props(default)] value: String,
    #[props(default)] disabled: bool,
    #[props(default)] required: bool,
    #[props(default)] title: Option<String>,
    onchange: Option<EventHandler<FormEvent>>,
    children: Element,
) -> Element {
    let class = tw_merge!(
        "border-input dark:bg-input/30 focus-visible:border-ring focus-visible:ring-ring/50 flex h-9 w-full min-w-0 rounded-md border bg-transparent px-2 text-sm shadow-xs outline-none transition-[color,box-shadow] focus-visible:ring-[3px] disabled:cursor-not-allowed disabled:opacity-50",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        select {
            "data-slot": "select",
            class: "{class}",
            id: id,
            value,
            disabled,
            required,
            title: title,
            onchange: move |e| {
                if let Some(h) = &onchange {
                    h.call(e);
                }
            },
            {children}
        }
    }
}

#[component]
pub fn SelectOption(
    #[props(default)] value: String,
    #[props(default)] selected: bool,
    #[props(default)] disabled: bool,
    children: Element,
) -> Element {
    // Never emit selected=false: in the desktop WebView `selected` is volatile and
    // rewriting false on every option clears a value-controlled <select>, snaps to
    // the first option, and fires a blank onchange.
    // Do not bind `selected`/`disabled` as Option attributes: a `None` makes the
    // interpreter's removeAttribute run `option.selected = false` on every render,
    // which wipes the user's pick in the parent <select> (e.g. type -> int reverts).
    // Only emit those attributes in dedicated branches when they are actually true.
    match (selected, disabled) {
        (false, false) => rsx! {
            option { value: "{value}", {children} }
        },
        (true, false) => rsx! {
            option { value: "{value}", selected: true, {children} }
        },
        (false, true) => rsx! {
            option { value: "{value}", disabled: true, {children} }
        },
        (true, true) => rsx! {
            option { value: "{value}", selected: true, disabled: true, {children} }
        },
    }
}
