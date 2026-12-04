use dioxus::prelude::*;

use crate::components::icons::Copy;
use crate::components::ui::{
    Alert, AlertDescription, AlertVariant, Button, ButtonSize, ButtonVariant, Card, CardContent,
    ConfirmPasswordHint, EmailValidationHint, Input, Label, PasswordRequirementsChecklist,
    Skeleton,
};

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

#[component]
pub fn ProfilePanel() -> Element {
    let mut user = use_signal(|| None::<serde_json::Value>);
    let mut name = use_signal(String::new);
    let mut email = use_signal(String::new);
    let mut company_name = use_signal(String::new);
    let mut current_password = use_signal(String::new);
    let mut new_password = use_signal(String::new);
    let mut confirm_password = use_signal(String::new);
    let mut err = use_signal(|| None::<String>);
    let mut ok = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut loading = use_signal(|| true);
    let mut jwt_copied = use_signal(|| false);
    let mut show_jwt = use_signal(|| false);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            match crate::api::get_json("/api/me").await {
                Ok(v) => {
                    if let Some(u) = v.get("user").cloned() {
                        name.set(json_str(&u, "name"));
                        email.set(json_str(&u, "email"));
                        company_name.set(json_str(&u, "companyName"));
                        user.set(Some(u));
                    }
                    err.set(None);
                }
                Err(e) => err.set(Some(e)),
            }
            loading.set(false);
        });
    };

    use_effect(move || {
        reload();
    });

    let save = move |_| {
        let next_name = name();
        let next_email = email().trim().to_string();
        let next_company = company_name();
        let cur_pw = current_password();
        let new_pw = new_password();
        let confirm_pw = confirm_password();

        if let Err(msg) = crate::credentials_rules::validate_email(&next_email) {
            err.set(Some(msg.into()));
            ok.set(None);
            return;
        }
        if !new_pw.is_empty() || !confirm_pw.is_empty() || !cur_pw.is_empty() {
            if cur_pw.is_empty() {
                err.set(Some("Enter your current password to change it".into()));
                ok.set(None);
                return;
            }
            if let Err(msg) = crate::credentials_rules::validate_password(&new_pw) {
                err.set(Some(msg.into()));
                ok.set(None);
                return;
            }
            if new_pw != confirm_pw {
                err.set(Some("New password and confirmation do not match".into()));
                ok.set(None);
                return;
            }
        }

        busy.set(true);
        ok.set(None);
        spawn(async move {
            let mut body = serde_json::json!({
                "name": next_name,
                "email": next_email,
                "companyName": next_company,
            });
            if !new_pw.is_empty() {
                body["currentPassword"] = serde_json::json!(cur_pw);
                body["newPassword"] = serde_json::json!(new_pw);
            }
            match crate::api::patch_json("/api/me", body).await {
                Ok(v) => {
                    if let Some(u) = v.get("user").cloned() {
                        name.set(json_str(&u, "name"));
                        email.set(json_str(&u, "email"));
                        company_name.set(json_str(&u, "companyName"));
                        user.set(Some(u));
                    }
                    current_password.set(String::new());
                    new_password.set(String::new());
                    confirm_password.set(String::new());
                    err.set(None);
                    ok.set(Some(
                        if new_pw.is_empty() {
                            "Profile saved"
                        } else {
                            "Profile and password saved"
                        }
                        .into(),
                    ));
                }
                Err(e) => {
                    err.set(Some(e));
                    ok.set(None);
                }
            }
            busy.set(false);
        });
    };

    if loading() && user().is_none() {
        return rsx! {
            div { class: "flex flex-col gap-3 p-6",
                Skeleton { class: Some("h-8 w-32".into()) }
                Skeleton { class: Some("h-4 w-48".into()) }
                Skeleton { class: Some("h-40 w-full rounded-lg".into()) }
            }
        };
    }

    let u = user();
    let username = u
        .as_ref()
        .map(|x| json_str(x, "username"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "—".into());
    let role = u
        .as_ref()
        .map(|x| json_str(x, "role"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "—".into());
    let jwt_token = crate::api::auth_token()
        .filter(|t| !t.is_empty())
        .unwrap_or_default();
    let jwt_display = if jwt_token.is_empty() {
        "Not signed in — no session token".to_string()
    } else if show_jwt() {
        jwt_token.clone()
    } else {
        let keep = jwt_token.len().min(12);
        format!("{}…", &jwt_token[..keep])
    };

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "border-b px-8 py-5",
                h1 { class: "text-[1.75rem] font-normal leading-[1.25]", "Profile" }
                p { class: "mt-1 text-sm text-muted-foreground",
                    "Account details and preferences"
                }
            }

            if let Some(message) = err() {
                Alert {
                    variant: AlertVariant::Destructive,
                    class: Some("mx-6 mt-2".into()),
                    AlertDescription {
                        class: Some("text-destructive".into()),
                        "{message}"
                    }
                }
            }
            if let Some(message) = ok() {
                Alert {
                    variant: AlertVariant::Success,
                    class: Some("mx-6 mt-2".into()),
                    AlertDescription { "{message}" }
                }
            }

            div { class: "flex min-h-0 flex-1 p-6",
                Card { class: Some("w-full max-w-xl self-start".into()),
                    CardContent { class: Some("space-y-3 p-4".into()),
                        div { class: "grid gap-1 text-sm",
                            Label { class: Some("text-muted-foreground".into()), "Username" }
                            span { class: "font-medium", "{username}" }
                        }
                        div { class: "grid gap-1 text-sm",
                            Label { class: Some("text-muted-foreground".into()), "Role" }
                            span { class: "font-medium", "{role}" }
                        }
                        div { class: "flex flex-col gap-1.5",
                            Label { class: Some("text-xs text-muted-foreground".into()), "Email" }
                            Input {
                                r#type: Some("email".into()),
                                autocomplete: Some("email".into()),
                                value: email(),
                                oninput: move |e: FormEvent| email.set(e.value()),
                            }
                            EmailValidationHint { email: email() }
                        }
                        div { class: "flex flex-col gap-1.5",
                            Label { class: Some("text-xs text-muted-foreground".into()), "Display name" }
                            Input {
                                value: name(),
                                oninput: move |e: FormEvent| name.set(e.value()),
                            }
                        }
                        div { class: "flex flex-col gap-1.5",
                            Label { class: Some("text-xs text-muted-foreground".into()), "Company" }
                            Input {
                                value: company_name(),
                                placeholder: Some("Optional".into()),
                                oninput: move |e: FormEvent| company_name.set(e.value()),
                            }
                        }

                        div { class: "border-t pt-3 space-y-2",
                            p { class: "text-sm font-medium", "Session JWT" }
                            p { class: "text-xs text-muted-foreground",
                                "Copy this token into Swagger Authorize (Bearer) or append ?token=… to the Swagger URL."
                            }
                            div { class: "flex items-stretch gap-1",
                                code { class: "min-w-0 flex-1 break-all rounded border bg-muted/40 px-2 py-1.5 font-mono text-xs",
                                    "{jwt_display}"
                                }
                                if !jwt_token.is_empty() {
                                    Button {
                                        variant: ButtonVariant::Outline,
                                        size: ButtonSize::IconSm,
                                        class: Some("h-8 w-8 shrink-0".into()),
                                        title: Some(if show_jwt() { "Hide token".into() } else { "Show token".into() }),
                                        onclick: move |_| show_jwt.set(!show_jwt()),
                                        span { class: "text-[10px] font-semibold",
                                            if show_jwt() { "Hide" } else { "Show" }
                                        }
                                    }
                                    Button {
                                        variant: ButtonVariant::Outline,
                                        size: ButtonSize::IconSm,
                                        class: Some("h-8 w-8 shrink-0".into()),
                                        title: Some("Copy JWT".into()),
                                        onclick: {
                                            let jwt_token = jwt_token.clone();
                                            move |_| {
                                                if !crate::clipboard::copy_text(&jwt_token) {
                                                    err.set(Some("Could not copy JWT to clipboard.".into()));
                                                    return;
                                                }
                                                jwt_copied.set(true);
                                                ok.set(Some("JWT copied — paste into Swagger Authorize as Bearer.".into()));
                                                spawn(async move {
                                                    crate::platform_sleep::sleep(std::time::Duration::from_millis(1500)).await;
                                                    jwt_copied.set(false);
                                                });
                                            }
                                        },
                                        if jwt_copied() {
                                            span { class: "text-xs font-semibold", "✓" }
                                        } else {
                                            Copy { class: Some("h-3.5 w-3.5".into()) }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "border-t pt-3 space-y-3",
                            p { class: "text-sm font-medium", "Change password" }
                            p { class: "text-xs text-muted-foreground",
                                "Leave blank to keep your current password."
                            }
                            div { class: "flex flex-col gap-1.5",
                                Label { class: Some("text-xs text-muted-foreground".into()), "Current password" }
                                Input {
                                    r#type: Some("password".into()),
                                    autocomplete: Some("current-password".into()),
                                    value: current_password(),
                                    oninput: move |e: FormEvent| current_password.set(e.value()),
                                }
                            }
                            div { class: "flex flex-col gap-1.5",
                                Label { class: Some("text-xs text-muted-foreground".into()), "New password" }
                                Input {
                                    r#type: Some("password".into()),
                                    autocomplete: Some("new-password".into()),
                                    value: new_password(),
                                    oninput: move |e: FormEvent| new_password.set(e.value()),
                                }
                                if !new_password().is_empty() {
                                    PasswordRequirementsChecklist { password: new_password() }
                                }
                            }
                            div { class: "flex flex-col gap-1.5",
                                Label { class: Some("text-xs text-muted-foreground".into()), "Confirm new password" }
                                Input {
                                    r#type: Some("password".into()),
                                    autocomplete: Some("new-password".into()),
                                    value: confirm_password(),
                                    oninput: move |e: FormEvent| confirm_password.set(e.value()),
                                }
                                if !new_password().is_empty() || !confirm_password().is_empty() {
                                    ConfirmPasswordHint {
                                        password: new_password(),
                                        confirm: confirm_password(),
                                    }
                                }
                            }
                        }

                        Button {
                            disabled: busy(),
                            onclick: save,
                            "Save profile"
                        }
                    }
                }
            }
        }
    }
}
