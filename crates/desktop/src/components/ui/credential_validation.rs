use botflow_security::credentials::{is_valid_email, PasswordChecks};
use dioxus::prelude::*;

use crate::components::icons::{CircleCheck, CircleX};

/// Live password-requirements checklist (matched / unmet).
#[component]
pub fn PasswordRequirementsChecklist(password: String) -> Element {
    let checks = PasswordChecks::evaluate(&password);
    rsx! {
        ul { class: "mt-1.5 space-y-1",
            for (label, test) in PasswordChecks::checklist() {
                {
                    let ok = test(&checks);
                    let row_class = if ok {
                        "flex items-start gap-2 text-xs text-emerald-600 dark:text-emerald-500"
                    } else {
                        "flex items-start gap-2 text-xs text-muted-foreground"
                    };
                    let icon_class = if ok {
                        "mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-600 dark:text-emerald-500".to_string()
                    } else {
                        "mt-0.5 h-3.5 w-3.5 shrink-0 text-muted-foreground/70".to_string()
                    };
                    rsx! {
                        li { class: "{row_class}",
                            if ok {
                                CircleCheck { class: Some(icon_class) }
                            } else {
                                CircleX { class: Some(icon_class) }
                            }
                            span { "{label}" }
                        }
                    }
                }
            }
        }
    }
}

/// Inline email validity hint under an email field.
#[component]
pub fn EmailValidationHint(email: String) -> Element {
    let trimmed = email.trim();
    if trimmed.is_empty() {
        return rsx! {
            p { class: "mt-1 text-xs text-muted-foreground", "Enter a valid email address." }
        };
    }
    if is_valid_email(trimmed) {
        rsx! {
            p { class: "mt-1 flex items-center gap-1.5 text-xs text-emerald-600 dark:text-emerald-500",
                CircleCheck { class: Some("h-3.5 w-3.5 shrink-0".into()) }
                "Email looks valid."
            }
        }
    } else {
        rsx! {
            p { class: "mt-1 flex items-center gap-1.5 text-xs text-destructive",
                CircleX { class: Some("h-3.5 w-3.5 shrink-0".into()) }
                "Enter a valid email address."
            }
        }
    }
}

/// Live confirm-password match / mismatch hint.
#[component]
pub fn ConfirmPasswordHint(password: String, confirm: String) -> Element {
    if confirm.is_empty() {
        return rsx! {
            p { class: "mt-1 text-xs text-muted-foreground", "Re-enter the new password." }
        };
    }
    if password == confirm {
        rsx! {
            p { class: "mt-1 flex items-center gap-1.5 text-xs text-emerald-600 dark:text-emerald-500",
                CircleCheck { class: Some("h-3.5 w-3.5 shrink-0".into()) }
                "Passwords match."
            }
        }
    } else {
        rsx! {
            p { class: "mt-1 flex items-center gap-1.5 text-xs text-destructive",
                CircleX { class: Some("h-3.5 w-3.5 shrink-0".into()) }
                "Passwords do not match."
            }
        }
    }
}
