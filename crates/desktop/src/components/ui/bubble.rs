use dioxus::prelude::*;
use tw_merge::tw_merge;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum BubbleVariant {
    #[default]
    Default,
    Secondary,
    Muted,
    Outline,
    Ghost,
    Destructive,
}

impl BubbleVariant {
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Secondary => "Secondary",
            Self::Muted => "Muted",
            Self::Outline => "Outline",
            Self::Ghost => "Ghost",
            Self::Destructive => "Destructive",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum BubbleAlign {
    #[default]
    Start,
    End,
}

impl BubbleAlign {
    fn as_str(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::End => "End",
        }
    }
}

#[component]
pub fn BubbleGroup(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!("flex min-w-0 flex-col gap-2", class.as_deref().unwrap_or(""));
    rsx! { div { "data-name": "BubbleGroup", class: "{merged}", {children} } }
}

#[component]
pub fn Bubble(
    #[props(default)] variant: BubbleVariant,
    #[props(default)] align: BubbleAlign,
    #[props(default)] class: Option<String>,
    children: Element,
) -> Element {
    let variant_class = match variant {
        BubbleVariant::Default => {
            "*:data-[name=BubbleContent]:bg-primary *:data-[name=BubbleContent]:text-primary-foreground"
        }
        BubbleVariant::Secondary => {
            "*:data-[name=BubbleContent]:bg-secondary *:data-[name=BubbleContent]:text-secondary-foreground"
        }
        BubbleVariant::Muted => "*:data-[name=BubbleContent]:bg-muted",
        BubbleVariant::Outline => {
            "*:data-[name=BubbleContent]:border-border *:data-[name=BubbleContent]:bg-background"
        }
        BubbleVariant::Ghost => {
            "border-none *:data-[name=BubbleContent]:rounded-none *:data-[name=BubbleContent]:bg-transparent *:data-[name=BubbleContent]:p-0"
        }
        BubbleVariant::Destructive => {
            "*:data-[name=BubbleContent]:bg-destructive/10 *:data-[name=BubbleContent]:text-destructive"
        }
    };

    let merged = tw_merge!(
        "group/bubble relative flex w-fit max-w-[80%] min-w-0 flex-col gap-1 group-data-[align=End]/message:self-end data-[align=End]:self-end data-[variant=Ghost]:max-w-full",
        variant_class,
        class.as_deref().unwrap_or("")
    );

    rsx! {
        div {
            "data-name": "Bubble",
            "data-variant": variant.as_str(),
            "data-align": align.as_str(),
            class: "{merged}",
            {children}
        }
    }
}

#[component]
pub fn BubbleContent(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!(
        "w-fit max-w-full min-w-0 overflow-hidden rounded-xl border border-transparent px-3 py-2 text-sm leading-relaxed wrap-break-word group-data-[align=End]/bubble:self-end whitespace-pre-wrap",
        class.as_deref().unwrap_or("")
    );
    rsx! { div { "data-name": "BubbleContent", class: "{merged}", {children} } }
}
