use dioxus::prelude::*;
use tw_merge::tw_merge;

use crate::components::ui::{Button, ButtonSize, ButtonVariant};

#[component]
pub fn InputGroup(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "group/input-group border-input dark:bg-input/30 relative flex w-full items-center rounded-md border shadow-xs transition-[color,box-shadow] outline-none h-9 min-w-0 has-[>textarea]:h-auto has-[>[data-align=block-end]]:h-auto has-[>[data-align=block-end]]:flex-col has-[[data-slot=input-group-control]:focus-visible]:border-ring has-[[data-slot=input-group-control]:focus-visible]:ring-ring/50 has-[[data-slot=input-group-control]:focus-visible]:ring-[3px]",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div {
            "data-name": "InputGroup",
            "data-slot": "input-group",
            role: "group",
            class: "{merged}",
            {children}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum InputGroupAddonAlign {
    #[default]
    InlineStart,
    InlineEnd,
    BlockStart,
    BlockEnd,
}

impl InputGroupAddonAlign {
    fn as_str(self) -> &'static str {
        match self {
            Self::InlineStart => "inline-start",
            Self::InlineEnd => "inline-end",
            Self::BlockStart => "block-start",
            Self::BlockEnd => "block-end",
        }
    }

    const fn class(self) -> &'static str {
        match self {
            Self::InlineStart => "order-first pl-3 has-[>button]:ml-[-0.45rem]",
            Self::InlineEnd => "order-last pr-3 has-[>button]:mr-[-0.45rem]",
            Self::BlockStart => "order-first w-full justify-start px-3 pt-3",
            Self::BlockEnd => "order-last w-full justify-start px-3 pb-3",
        }
    }
}

#[component]
pub fn InputGroupAddon(
    #[props(default)] align: InputGroupAddonAlign,
    #[props(default)] class: Option<String>,
    children: Element,
) -> Element {
    let merged = tw_merge!(
        "text-muted-foreground flex h-auto cursor-text items-center justify-center gap-2 py-1.5 text-sm font-medium select-none [&>svg:not([class*='size-'])]:size-4 group-data-[disabled=true]/input-group:opacity-50",
        align.class(),
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div {
            "data-name": "InputGroupAddon",
            "data-slot": "input-group-addon",
            "data-align": align.as_str(),
            role: "group",
            class: "{merged}",
            {children}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum InputGroupButtonSize {
    Xs,
    #[default]
    Sm,
    IconXs,
    IconSm,
}

impl InputGroupButtonSize {
    const fn class(self) -> &'static str {
        match self {
            Self::Xs => "h-6 gap-1 px-2 rounded-md [&>svg:not([class*='size-'])]:size-3.5",
            Self::Sm => "h-8 px-2.5 gap-1.5 rounded-md",
            Self::IconXs => "size-6 rounded-md p-0",
            Self::IconSm => "size-8 p-0",
        }
    }
}

#[component]
pub fn InputGroupButton(
    #[props(default)] size: InputGroupButtonSize,
    #[props(default)] class: Option<String>,
    #[props(default)] title: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default)] onclick: Option<EventHandler<MouseEvent>>,
    children: Element,
) -> Element {
    let merged = tw_merge!(
        "text-muted-foreground hover:text-foreground inline-flex items-center justify-center shadow-none",
        size.class(),
        class.as_deref().unwrap_or("")
    );
    rsx! {
        Button {
            variant: ButtonVariant::Ghost,
            size: ButtonSize::IconSm,
            class: Some(merged),
            title: title,
            disabled: disabled,
            onclick: onclick,
            {children}
        }
    }
}
