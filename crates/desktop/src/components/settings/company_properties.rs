//! Company properties dialog pages: General / CRM / Status.

use dioxus::prelude::*;

use crate::components::ui::{
    Country, Input, InputPhone, Label, PhoneNumber, Select, SelectOption,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CompanyPropertiesPage {
    General,
    Crm,
    Status,
}

#[component]
pub fn CompanyPropertiesSidebar(
    page: CompanyPropertiesPage,
    on_select: EventHandler<CompanyPropertiesPage>,
) -> Element {
    let items = [
        (CompanyPropertiesPage::General, "General"),
        (CompanyPropertiesPage::Crm, "CRM"),
        (CompanyPropertiesPage::Status, "Status"),
    ];
    rsx! {
        div { class: "flex w-44 shrink-0 flex-col border-r bg-muted/30",
            div { class: "border-b px-3 py-2 text-[11px] font-medium uppercase tracking-wide text-muted-foreground",
                "Select a page"
            }
            for (p, label) in items {
                button {
                    class: if page == p {
                        "px-3 py-2 text-left text-sm bg-background font-medium border-l-2 border-primary"
                    } else {
                        "px-3 py-2 text-left text-sm text-muted-foreground hover:bg-muted/50 border-l-2 border-transparent"
                    },
                    onclick: move |_| on_select.call(p),
                    "{label}"
                }
            }
        }
    }
}

#[component]
pub fn CompanyGeneralPage(
    name: Signal<String>,
    external_ref: Signal<String>,
) -> Element {
    rsx! {
        div { class: "space-y-3 p-4",
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "Name" }
                Input {
                    value: name(),
                    placeholder: Some("Acme Advisors".into()),
                    oninput: move |e: FormEvent| name.set(e.value()),
                }
            }
            div { class: "flex flex-col gap-1.5",
                Label { class: Some("text-xs text-muted-foreground".into()), "External ref (optional)" }
                Input {
                    value: external_ref(),
                    placeholder: Some("dynamics-account-guid".into()),
                    oninput: move |e: FormEvent| external_ref.set(e.value()),
                }
            }
            p { class: "text-xs text-muted-foreground",
                "Companies scope users and API clients. External ref can map to a CRM account id."
            }
        }
    }
}

const COMPANY_TYPES: &[(&str, &str)] = &[
    ("", "— none —"),
    ("prospect", "Prospect"),
    ("customer", "Customer"),
    ("partner", "Partner"),
    ("vendor", "Vendor"),
    ("other", "Other"),
];

#[component]
pub fn CompanyCrmPage(
    website: Signal<String>,
    phone_number: Signal<PhoneNumber>,
    phone_country: Signal<Country>,
    email: Signal<String>,
    industry: Signal<String>,
    company_type: Signal<String>,
    description: Signal<String>,
    address: Signal<String>,
    city: Signal<String>,
    state: Signal<String>,
    postal_code: Signal<String>,
    country: Signal<String>,
) -> Element {
    rsx! {
        div { class: "space-y-4 p-4",
            p { class: "text-sm text-muted-foreground",
                "Basic CRM company details for contact, classification, and location."
            }

            div { class: "grid gap-3 sm:grid-cols-2",
                div { class: "flex flex-col gap-1.5 sm:col-span-2",
                    Label { class: Some("text-xs text-muted-foreground".into()), "Website" }
                    Input {
                        value: website(),
                        placeholder: Some("https://example.com".into()),
                        oninput: move |e: FormEvent| website.set(e.value()),
                    }
                }
                div { class: "flex flex-col gap-1.5",
                    Label { class: Some("text-xs text-muted-foreground".into()), "Phone" }
                    InputPhone {
                        value_signal: Some(phone_number),
                        country_signal: Some(phone_country),
                    }
                }
                div { class: "flex flex-col gap-1.5",
                    Label { class: Some("text-xs text-muted-foreground".into()), "Email" }
                    Input {
                        r#type: Some("email".into()),
                        value: email(),
                        placeholder: Some("info@example.com".into()),
                        oninput: move |e: FormEvent| email.set(e.value()),
                    }
                }
                div { class: "flex flex-col gap-1.5",
                    Label { class: Some("text-xs text-muted-foreground".into()), "Industry" }
                    Input {
                        value: industry(),
                        placeholder: Some("Financial Services".into()),
                        oninput: move |e: FormEvent| industry.set(e.value()),
                    }
                }
                div { class: "flex flex-col gap-1.5",
                    Label { class: Some("text-xs text-muted-foreground".into()), "Type" }
                    Select {
                        value: company_type(),
                        onchange: move |e: FormEvent| company_type.set(e.value()),
                        for (value, label) in COMPANY_TYPES {
                            SelectOption {
                                value: (*value).to_string(),
                                selected: company_type() == *value,
                                "{label}"
                            }
                        }
                    }
                }
                div { class: "flex flex-col gap-1.5 sm:col-span-2",
                    Label { class: Some("text-xs text-muted-foreground".into()), "Description" }
                    Input {
                        value: description(),
                        placeholder: Some("Short company overview".into()),
                        oninput: move |e: FormEvent| description.set(e.value()),
                    }
                }
            }

            div { class: "border-t pt-3",
                Label { class: Some("mb-2 block text-xs font-medium".into()), "Address" }
                div { class: "grid gap-3 sm:grid-cols-2",
                    div { class: "flex flex-col gap-1.5 sm:col-span-2",
                        Label { class: Some("text-xs text-muted-foreground".into()), "Street" }
                        Input {
                            value: address(),
                            placeholder: Some("1 Main Street".into()),
                            oninput: move |e: FormEvent| address.set(e.value()),
                        }
                    }
                    div { class: "flex flex-col gap-1.5",
                        Label { class: Some("text-xs text-muted-foreground".into()), "City" }
                        Input {
                            value: city(),
                            oninput: move |e: FormEvent| city.set(e.value()),
                        }
                    }
                    div { class: "flex flex-col gap-1.5",
                        Label { class: Some("text-xs text-muted-foreground".into()), "State / region" }
                        Input {
                            value: state(),
                            oninput: move |e: FormEvent| state.set(e.value()),
                        }
                    }
                    div { class: "flex flex-col gap-1.5",
                        Label { class: Some("text-xs text-muted-foreground".into()), "Postal code" }
                        Input {
                            value: postal_code(),
                            oninput: move |e: FormEvent| postal_code.set(e.value()),
                        }
                    }
                    div { class: "flex flex-col gap-1.5",
                        Label { class: Some("text-xs text-muted-foreground".into()), "Country" }
                        Input {
                            value: country(),
                            placeholder: Some("ZA".into()),
                            oninput: move |e: FormEvent| country.set(e.value()),
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn CompanyStatusPage(enabled: Signal<bool>) -> Element {
    rsx! {
        div { class: "space-y-6 p-4",
            div {
                Label { class: Some("mb-2 block text-sm font-medium".into()),
                    "Company status"
                }
                div { class: "flex gap-4",
                    label { class: "flex items-center gap-2 text-sm",
                        input {
                            r#type: "radio",
                            checked: enabled(),
                            onchange: move |_| enabled.set(true),
                        }
                        "Active"
                    }
                    label { class: "flex items-center gap-2 text-sm",
                        input {
                            r#type: "radio",
                            checked: !enabled(),
                            onchange: move |_| enabled.set(false),
                        }
                        "Disabled"
                    }
                }
                p { class: "mt-2 text-xs text-muted-foreground",
                    "Disabled companies remain listed but should not be used for new principals."
                }
            }
        }
    }
}
