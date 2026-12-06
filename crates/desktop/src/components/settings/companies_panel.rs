use dioxus::prelude::*;

use super::company_properties::{
    CompanyCrmPage, CompanyGeneralPage, CompanyPropertiesPage, CompanyPropertiesSidebar,
    CompanyStatusPage,
};
use super::principal_properties::PropertiesActions;
use crate::components::icons::Search;
use crate::components::ui::{
    parse_phone_number, Alert, AlertDescription, AlertVariant, Button, ButtonVariant, Card,
    CardContent, ConfirmDeleteDialog, Country, Empty, EmptyDescription, Input, PhoneNumber,
};

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

#[component]
pub fn CompaniesPanel() -> Element {
    let mut companies = use_signal(Vec::<serde_json::Value>::new);
    let mut loading = use_signal(|| true);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut confirm_delete = use_signal(|| None::<(String, String)>);
    let mut query = use_signal(String::new);

    let mut editor_open = use_signal(|| false);
    let mut editing_id = use_signal(|| None::<String>);
    let mut page = use_signal(|| CompanyPropertiesPage::General);

    let mut name = use_signal(String::new);
    let mut external_ref = use_signal(String::new);
    let mut website = use_signal(String::new);
    let mut phone_number = use_signal(PhoneNumber::default);
    let mut phone_country = use_signal(|| Country::SouthAfrica);
    let mut email = use_signal(String::new);
    let mut industry = use_signal(String::new);
    let mut company_type = use_signal(String::new);
    let mut description = use_signal(String::new);
    let mut address = use_signal(String::new);
    let mut city = use_signal(String::new);
    let mut state = use_signal(String::new);
    let mut postal_code = use_signal(String::new);
    let mut country = use_signal(String::new);
    let mut enabled = use_signal(|| true);

    let reload = move || {
        spawn(async move {
            loading.set(true);
            match crate::api::get_json("/api/companies").await {
                Ok(v) => {
                    companies.set(
                        v.get("companies")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default(),
                    );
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

    let open_create = move |_| {
        editing_id.set(None);
        name.set(String::new());
        external_ref.set(String::new());
        website.set(String::new());
        phone_number.set(PhoneNumber::default());
        phone_country.set(Country::SouthAfrica);
        email.set(String::new());
        industry.set(String::new());
        company_type.set(String::new());
        description.set(String::new());
        address.set(String::new());
        city.set(String::new());
        state.set(String::new());
        postal_code.set(String::new());
        country.set(String::new());
        enabled.set(true);
        page.set(CompanyPropertiesPage::General);
        editor_open.set(true);
    };

    let save = move |_| {
        let n = name().trim().to_string();
        if n.is_empty() {
            err.set(Some("Enter a company name".into()));
            return;
        }
        busy.set(true);
        let edit = editing_id();
        let phone_stored = {
            let pn = phone_number();
            let pc = phone_country();
            if pn.is_empty() {
                String::new()
            } else {
                pn.format_international(pc)
            }
        };
        let mut body = serde_json::json!({
            "name": n,
            "externalRef": external_ref().trim(),
            "website": website().trim(),
            "phone": phone_stored,
            "email": email().trim(),
            "industry": industry().trim(),
            "description": description().trim(),
            "address": address().trim(),
            "city": city().trim(),
            "state": state().trim(),
            "postalCode": postal_code().trim(),
            "country": country().trim(),
            "type": company_type().trim(),
        });
        if edit.is_some() {
            body["status"] = serde_json::json!(if enabled() { "active" } else { "disabled" });
        }
        spawn(async move {
            let result = if let Some(cid) = edit {
                crate::api::patch_json(&format!("/api/companies/{cid}"), body).await
            } else {
                crate::api::post_json("/api/companies", body).await
            };
            match result {
                Ok(_) => {
                    editor_open.set(false);
                    editing_id.set(None);
                    name.set(String::new());
                    external_ref.set(String::new());
                    website.set(String::new());
                    phone_number.set(PhoneNumber::default());
                    phone_country.set(Country::SouthAfrica);
                    email.set(String::new());
                    industry.set(String::new());
                    company_type.set(String::new());
                    description.set(String::new());
                    address.set(String::new());
                    city.set(String::new());
                    state.set(String::new());
                    postal_code.set(String::new());
                    country.set(String::new());
                    enabled.set(true);
                    err.set(None);
                    if let Ok(v) = crate::api::get_json("/api/companies").await {
                        companies.set(
                            v.get("companies")
                                .and_then(|x| x.as_array())
                                .cloned()
                                .unwrap_or_default(),
                        );
                    }
                }
                Err(e) => err.set(Some(e)),
            }
            busy.set(false);
        });
    };

    let creating = editing_id().is_none();
    let q = query().trim().to_lowercase();
    let filtered_companies: Vec<serde_json::Value> = companies()
        .into_iter()
        .filter(|c| {
            if q.is_empty() {
                return true;
            }
            let hay = [
                json_str(c, "id"),
                json_str(c, "name"),
                json_str(c, "externalRef"),
                json_str(c, "email"),
                json_str(c, "phone"),
                json_str(c, "industry"),
                json_str(c, "type"),
                json_str(c, "city"),
                json_str(c, "country"),
                json_str(c, "status"),
            ]
            .join(" ")
            .to_lowercase();
            hay.contains(&q)
        })
        .collect();

    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-auto",
            div { class: "flex flex-wrap items-start justify-between gap-4 border-b px-8 py-5",
                div {
                    h1 { class: "text-[1.75rem] font-normal leading-[1.25] tracking-normal",
                        "Companies"
                    }
                    p { class: "mt-1 text-sm text-muted-foreground",
                        "Tenants that scope users, API keys, and access — with basic CRM company details."
                    }
                }
                div { class: "flex items-center gap-2",
                    div { class: "relative",
                        Search { class: Some("pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-muted-foreground".into()) }
                        Input {
                            class: Some("w-56 pl-8".into()),
                            placeholder: Some("Search companies…".into()),
                            value: query(),
                            oninput: move |e: FormEvent| query.set(e.value()),
                        }
                    }
                    Button { onclick: open_create, "New company" }
                }
            }

            if !editor_open() {
                if let Some(message) = err() {
                    Alert {
                        variant: AlertVariant::Destructive,
                        class: Some("mx-6 mt-2".into()),
                        AlertDescription { class: Some("text-destructive".into()), "{message}" }
                    }
                }
            }

            if editor_open() {
                {
                    let dialog_title = if creating {
                        "Company properties — New".to_string()
                    } else {
                        format!("Company properties — {}", name())
                    };
                    rsx! {
                        div { class: "fixed inset-0 z-[200]", "data-company-properties": "1",
                            button {
                                r#type: "button",
                                class: "absolute inset-0 bg-black/45",
                                "aria-label": "Close company properties",
                                onclick: move |_| {
                                    editor_open.set(false);
                                    err.set(None);
                                },
                            }
                            aside {
                                role: "dialog",
                                "aria-modal": "true",
                                "aria-label": "{dialog_title}",
                                class: "absolute inset-4 flex flex-col overflow-hidden rounded-xl border bg-background shadow-2xl sm:inset-5 md:inset-x-[12%] md:inset-y-10 lg:inset-x-[18%]",
                                onclick: move |e| e.stop_propagation(),
                                div { class: "shrink-0 border-b px-4 py-3 text-sm font-medium",
                                    "{dialog_title}"
                                }
                                div { class: "flex min-h-0 flex-1 overflow-hidden",
                                    CompanyPropertiesSidebar {
                                        page: page(),
                                        on_select: move |p| page.set(p),
                                    }
                                    div { class: "min-h-0 flex-1 overflow-auto",
                                        match page() {
                                            CompanyPropertiesPage::General => rsx! {
                                                CompanyGeneralPage {
                                                    name,
                                                    external_ref,
                                                }
                                            },
                                            CompanyPropertiesPage::Crm => rsx! {
                                                CompanyCrmPage {
                                                    website,
                                                    phone_number,
                                                    phone_country,
                                                    email,
                                                    industry,
                                                    company_type,
                                                    description,
                                                    address,
                                                    city,
                                                    state,
                                                    postal_code,
                                                    country,
                                                }
                                            },
                                            CompanyPropertiesPage::Status => rsx! {
                                                CompanyStatusPage { enabled }
                                            },
                                        }
                                    }
                                }
                                PropertiesActions {
                                    busy: busy(),
                                    error: err(),
                                    on_dismiss_error: move |_| err.set(None),
                                    on_save: save,
                                    on_cancel: move |_| {
                                        editor_open.set(false);
                                        err.set(None);
                                    },
                                }
                            }
                        }
                    }
                }
            }

            div { class: "min-h-0 flex-1 space-y-2 overflow-auto p-6",
                if loading() {
                    p { class: "text-sm text-muted-foreground", "Loading…" }
                } else if companies().is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No companies yet." }
                    }
                } else if filtered_companies.is_empty() {
                    Empty { class: Some("border py-10".into()),
                        EmptyDescription { "No companies match your search." }
                    }
                } else {
                    for c in filtered_companies {
                        {
                            let id = json_str(&c, "id");
                            let cname = json_str(&c, "name");
                            let ext = json_str(&c, "externalRef");
                            let status = json_str(&c, "status");
                            let industry_label = json_str(&c, "industry");
                            let city_label = json_str(&c, "city");
                            let type_label = json_str(&c, "type");
                            let id_del = id.clone();
                            let name_del = cname.clone();
                            let c_edit = c.clone();
                            let id_edit = id.clone();
                            rsx! {
                                Card { class: Some("p-0".into()),
                                    CardContent { class: Some("flex flex-wrap items-center justify-between gap-3 px-4 py-3".into()),
                                        div { class: "min-w-0",
                                            div { class: "font-medium", "{cname}" }
                                            div { class: "text-xs text-muted-foreground",
                                                "{id}"
                                                if !ext.is_empty() { " · ref {ext}" }
                                                if !type_label.is_empty() { " · {type_label}" }
                                                if !industry_label.is_empty() { " · {industry_label}" }
                                                if !city_label.is_empty() { " · {city_label}" }
                                                if !status.is_empty() { " · {status}" }
                                            }
                                        }
                                        div { class: "flex gap-2",
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                class: Some("h-8 text-xs".into()),
                                                onclick: move |_| {
                                                    editing_id.set(Some(id_edit.clone()));
                                                    name.set(json_str(&c_edit, "name"));
                                                    external_ref.set(json_str(&c_edit, "externalRef"));
                                                    website.set(json_str(&c_edit, "website"));
                                                    {
                                                        let (pc, pn) =
                                                            parse_phone_number(&json_str(&c_edit, "phone"));
                                                        phone_country.set(pc);
                                                        phone_number.set(pn);
                                                    }
                                                    email.set(json_str(&c_edit, "email"));
                                                    industry.set(json_str(&c_edit, "industry"));
                                                    company_type.set(json_str(&c_edit, "type"));
                                                    description.set(json_str(&c_edit, "description"));
                                                    address.set(json_str(&c_edit, "address"));
                                                    city.set(json_str(&c_edit, "city"));
                                                    state.set(json_str(&c_edit, "state"));
                                                    postal_code.set(json_str(&c_edit, "postalCode"));
                                                    country.set(json_str(&c_edit, "country"));
                                                    let st = json_str(&c_edit, "status");
                                                    enabled.set(st.is_empty() || st == "active");
                                                    page.set(CompanyPropertiesPage::General);
                                                    editor_open.set(true);
                                                },
                                                "Properties"
                                            }
                                            Button {
                                                variant: ButtonVariant::Ghost,
                                                class: Some("h-8 text-xs text-destructive".into()),
                                                onclick: move |_| {
                                                    confirm_delete.set(Some((id_del.clone(), name_del.clone())));
                                                },
                                                "Delete"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some((id, label)) = confirm_delete() {
                ConfirmDeleteDialog {
                    title: "Delete company?".to_string(),
                    description: format!(
                        "Delete {label}? Company is cleared from users and API clients that reference it."
                    ),
                    on_cancel: move |_| confirm_delete.set(None),
                    on_confirm: move |_| {
                        let id = id.clone();
                        spawn(async move {
                            let _ = crate::api::delete_json(&format!("/api/companies/{id}")).await;
                            confirm_delete.set(None);
                            if let Ok(v) = crate::api::get_json("/api/companies").await {
                                companies.set(
                                    v.get("companies")
                                        .and_then(|x| x.as_array())
                                        .cloned()
                                        .unwrap_or_default(),
                                );
                            }
                        });
                    },
                }
            }
        }
    }
}
