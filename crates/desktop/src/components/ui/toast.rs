use dioxus::prelude::*;

use super::{Alert, AlertDescription, AlertTitle, AlertVariant};
use crate::components::icons::{CircleAlert, CircleCheck};

pub fn toast_variant(msg: &str) -> AlertVariant {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("fail")
        || lower.contains("error")
        || lower.contains("denied")
        || lower.contains("invalid")
        || lower.contains("unable")
        || lower.contains("not found")
        || lower.contains("already in use")
    {
        AlertVariant::Destructive
    } else if lower.contains("complet")
        || lower.contains("saved")
        || lower.contains("created")
        || lower.contains("added")
        || lower.contains("started")
        || lower.contains("executed")
    {
        AlertVariant::Success
    } else {
        AlertVariant::Default
    }
}

pub fn toast_title(variant: AlertVariant) -> &'static str {
    match variant {
        AlertVariant::Destructive => "Something went wrong",
        AlertVariant::Success => "Success",
        AlertVariant::Default => "Notice",
    }
}

/// Bottom-right toast. Click to dismiss; auto-dismisses after 4 seconds.
///
/// `z_class` defaults to `z-[300]` so it stays visible above modal overlays (z-[200]).
#[component]
pub fn Toast(
    message: String,
    on_dismiss: EventHandler<()>,
    /// Force a variant instead of inferring it from the message text.
    #[props(default)]
    variant: Option<AlertVariant>,
    #[props(default)] z_class: Option<String>,
) -> Element {
    let variant = variant.unwrap_or_else(|| toast_variant(&message));
    let title = toast_title(variant);
    let z = z_class.unwrap_or_else(|| "z-[300]".into());

    let mut generation = use_signal(|| 0u64);
    use_effect(use_reactive!(|message| {
        let _ = &message;
        let my_gen = generation.peek().wrapping_add(1);
        generation.set(my_gen);
        spawn(async move {
            crate::platform_sleep::sleep(std::time::Duration::from_secs(4)).await;
            // A newer message bumps the generation, cancelling this timer.
            if *generation.peek() == my_gen {
                on_dismiss.call(());
            }
        });
    }));

    rsx! {
        div {
            class: "fixed bottom-4 right-4 {z} w-[min(100vw-2rem,22rem)] shadow-2xl",
            onclick: move |_| on_dismiss.call(()),
            Alert {
                variant,
                class: Some("bg-card cursor-pointer".into()),
                if variant == AlertVariant::Destructive {
                    CircleAlert { class: Some("size-4".into()) }
                } else if variant == AlertVariant::Success {
                    CircleCheck { class: Some("size-4".into()) }
                }
                AlertTitle { "{title}" }
                AlertDescription { "{message}" }
            }
        }
    }
}
