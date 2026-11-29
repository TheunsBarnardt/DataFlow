use dioxus::prelude::*;
use tw_merge::tw_merge;

use crate::components::ui::{Button, ButtonSize, ButtonVariant};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AttachmentSize {
    #[default]
    Default,
    Sm,
    Xs,
}

impl AttachmentSize {
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Sm => "Sm",
            Self::Xs => "Xs",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AttachmentOrientation {
    #[default]
    Horizontal,
    Vertical,
}

impl AttachmentOrientation {
    fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AttachmentState {
    #[default]
    Done,
    Idle,
    Uploading,
    Error,
}

impl AttachmentState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Done => "Done",
            Self::Idle => "Idle",
            Self::Uploading => "Uploading",
            Self::Error => "Error",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AttachmentMediaVariant {
    #[default]
    Icon,
    Image,
}

impl AttachmentMediaVariant {
    fn as_str(self) -> &'static str {
        match self {
            Self::Icon => "Icon",
            Self::Image => "Image",
        }
    }
}

#[component]
pub fn AttachmentContent(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "max-w-full min-w-0 flex-1 leading-tight group-data-[orientation=Vertical]/attachment:px-1",
        class.as_deref().unwrap_or("")
    );
    rsx! { div { "data-name": "AttachmentContent", class: "{merged}", {children} } }
}

#[component]
pub fn AttachmentTitle(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "block max-w-full min-w-0 truncate font-medium",
        class.as_deref().unwrap_or("")
    );
    rsx! { span { "data-name": "AttachmentTitle", class: "{merged}", {children} } }
}

#[component]
pub fn AttachmentDescription(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "mt-0.5 block min-w-0 truncate text-xs text-muted-foreground group-data-[state=Error]/attachment:text-destructive/80 max-w-full",
        class.as_deref().unwrap_or("")
    );
    rsx! { span { "data-name": "AttachmentDescription", class: "{merged}", {children} } }
}

#[component]
pub fn AttachmentActions(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "relative z-20 flex shrink-0 items-center",
        class.as_deref().unwrap_or("")
    );
    rsx! { div { "data-name": "AttachmentActions", class: "{merged}", {children} } }
}

#[component]
pub fn Attachment(
    #[props(default)] size: AttachmentSize,
    #[props(default)] orientation: AttachmentOrientation,
    #[props(default)] state: AttachmentState,
    #[props(default)] class: Option<String>,
    children: Element,
) -> Element {
    let size_class = match size {
        AttachmentSize::Default => {
            "gap-2 text-sm has-data-[name=AttachmentContent]:px-2.5 has-data-[name=AttachmentContent]:py-2 has-data-[name=AttachmentMedia]:p-2"
        }
        AttachmentSize::Sm => {
            "gap-2.5 text-xs has-data-[name=AttachmentContent]:px-2 has-data-[name=AttachmentContent]:py-1.5 has-data-[name=AttachmentMedia]:p-1.5"
        }
        AttachmentSize::Xs => {
            "gap-1.5 rounded-lg text-xs has-data-[name=AttachmentContent]:px-1.5 has-data-[name=AttachmentContent]:py-1 has-data-[name=AttachmentMedia]:p-1"
        }
    };
    let orientation_class = match orientation {
        AttachmentOrientation::Horizontal => "min-w-40 items-center",
        AttachmentOrientation::Vertical => "w-24 flex-col has-data-[name=AttachmentContent]:w-30",
    };

    let merged = tw_merge!(
        "group/attachment relative flex w-fit max-w-full min-w-0 shrink-0 flex-wrap rounded-xl border bg-card text-card-foreground transition-colors data-[state=Error]:border-destructive/30 data-[state=Idle]:border-dashed",
        size_class,
        orientation_class,
        class.as_deref().unwrap_or("")
    );

    rsx! {
        div {
            "data-name": "Attachment",
            "data-size": size.as_str(),
            "data-orientation": orientation.as_str(),
            "data-state": state.as_str(),
            class: "{merged}",
            {children}
        }
    }
}

#[component]
pub fn AttachmentMedia(
    #[props(default)] variant: AttachmentMediaVariant,
    #[props(default)] class: Option<String>,
    children: Element,
) -> Element {
    let variant_class = match variant {
        AttachmentMediaVariant::Icon => "",
        AttachmentMediaVariant::Image => {
            "*:aspect-square *:[img]:w-full *:[img]:object-cover"
        }
    };
    let merged = tw_merge!(
        "relative flex aspect-square w-10 shrink-0 items-center justify-center overflow-hidden rounded-lg bg-muted text-foreground group-data-[orientation=Vertical]/attachment:w-full group-data-[size=Sm]/attachment:w-8 group-data-[size=Xs]/attachment:w-7 [&_svg]:pointer-events-none [&_svg:not([class*='size-'])]:size-4",
        variant_class,
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div {
            "data-name": "AttachmentMedia",
            "data-variant": variant.as_str(),
            class: "{merged}",
            {children}
        }
    }
}

#[component]
pub fn AttachmentAction(
    #[props(default)] class: Option<String>,
    #[props(default)] variant: Option<ButtonVariant>,
    #[props(default)] size: Option<ButtonSize>,
    #[props(default)] title: Option<String>,
    #[props(default)] onclick: Option<EventHandler<MouseEvent>>,
    children: Element,
) -> Element {
    rsx! {
        Button {
            variant: variant.unwrap_or(ButtonVariant::Ghost),
            size: size.unwrap_or(ButtonSize::IconSm),
            class: class,
            title: title,
            onclick: onclick,
            {children}
        }
    }
}
