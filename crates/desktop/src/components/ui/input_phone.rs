//! Rust/UI Input Phone — https://rust-ui.com/docs/components/input-phone
//! Country picker uses a Dioxus-controlled panel (WebView-safe) instead of
//! the full Popover + Command portal stack.

use dioxus::prelude::*;
use crate::components::icons::{ChevronsUpDown, Search, X};
use serde::{Deserialize, Serialize};
use tw_merge::tw_merge;

use super::input::Input;

/* ========================================================== */
/*                  ✨ INLINE UTILS ✨                        */
/* ========================================================== */

macro_rules! define_countries {
    ($($variant:ident, $alpha2:expr, $alpha3:expr, $dial_code:expr);+ $(;)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum Country {
            $($variant),+
        }

        impl Country {
            pub const fn alpha2(&self) -> &'static str {
                match self {
                    $(Self::$variant => $alpha2),+
                }
            }

            pub const fn dial_code(&self) -> u16 {
                match self {
                    $(Self::$variant => $dial_code),+
                }
            }

            pub fn dial_code_formatted(&self) -> String {
                format!("+{}", self.dial_code())
            }

            pub const fn all() -> &'static [Self] {
                &[$(Self::$variant),+]
            }
        }
    };
}

define_countries![
    Afghanistan,                      "AF", "AFG",  93;
    Albania,                          "AL", "ALB",  355;
    Algeria,                          "DZ", "DZA",  213;
    Andorra,                          "AD", "AND",  376;
    Angola,                           "AO", "AGO",  244;
    AntiguaAndBarbuda,                "AG", "ATG",  1;
    Argentina,                        "AR", "ARG",  54;
    Armenia,                          "AM", "ARM",  374;
    Australia,                        "AU", "AUS",  61;
    Austria,                          "AT", "AUT",  43;
    Azerbaijan,                       "AZ", "AZE",  994;
    Bahamas,                          "BS", "BHS",  1;
    Bahrain,                          "BH", "BHR",  973;
    Bangladesh,                       "BD", "BGD",  880;
    Barbados,                         "BB", "BRB",  1;
    Belarus,                          "BY", "BLR",  375;
    Belgium,                          "BE", "BEL",  32;
    Belize,                           "BZ", "BLZ",  501;
    Benin,                            "BJ", "BEN",  229;
    Bhutan,                           "BT", "BTN",  975;
    Bolivia,                          "BO", "BOL",  591;
    BosniaAndHerzegovina,             "BA", "BIH",  387;
    Botswana,                         "BW", "BWA",  267;
    Brazil,                           "BR", "BRA",  55;
    Brunei,                           "BN", "BRN",  673;
    Bulgaria,                         "BG", "BGR",  359;
    BurkinaFaso,                      "BF", "BFA",  226;
    Burundi,                          "BI", "BDI",  257;
    Cambodia,                         "KH", "KHM",  855;
    Cameroon,                         "CM", "CMR",  237;
    Canada,                           "CA", "CAN",  1;
    CapeVerde,                        "CV", "CPV",  238;
    CentralAfricanRepublic,           "CF", "CAF",  236;
    Chad,                             "TD", "TCD",  235;
    Chile,                            "CL", "CHL",  56;
    China,                            "CN", "CHN",  86;
    Colombia,                         "CO", "COL",  57;
    Comoros,                          "KM", "COM",  269;
    CongoBrazzaville,                 "CG", "COG",  242;
    CongoKinshasa,                    "CD", "COD",  243;
    CostaRica,                        "CR", "CRI",  506;
    Croatia,                          "HR", "HRV",  385;
    Cuba,                             "CU", "CUB",  53;
    Cyprus,                           "CY", "CYP",  357;
    CzechRepublic,                    "CZ", "CZE",  420;
    Denmark,                          "DK", "DNK",  45;
    Djibouti,                         "DJ", "DJI",  253;
    Dominica,                         "DM", "DMA",  1;
    DominicanRepublic,                "DO", "DOM",  1;
    Ecuador,                          "EC", "ECU",  593;
    Egypt,                            "EG", "EGY",  20;
    ElSalvador,                       "SV", "SLV",  503;
    EquatorialGuinea,                 "GQ", "GNQ",  240;
    Eritrea,                          "ER", "ERI",  291;
    Estonia,                          "EE", "EST",  372;
    Eswatini,                         "SZ", "SWZ",  268;
    Ethiopia,                         "ET", "ETH",  251;
    Fiji,                             "FJ", "FJI",  679;
    Finland,                          "FI", "FIN",  358;
    France,                           "FR", "FRA",  33;
    Gabon,                            "GA", "GAB",  241;
    Gambia,                           "GM", "GMB",  220;
    Georgia,                          "GE", "GEO",  995;
    Germany,                          "DE", "DEU",  49;
    Ghana,                            "GH", "GHA",  233;
    Greece,                           "GR", "GRC",  30;
    Grenada,                          "GD", "GRD",  1;
    Guatemala,                        "GT", "GTM",  502;
    Guinea,                           "GN", "GIN",  224;
    GuineaBissau,                     "GW", "GNB",  245;
    Guyana,                           "GY", "GUY",  592;
    Haiti,                            "HT", "HTI",  509;
    Honduras,                         "HN", "HND",  504;
    Hungary,                          "HU", "HUN",  36;
    Iceland,                          "IS", "ISL",  354;
    India,                            "IN", "IND",  91;
    Indonesia,                        "ID", "IDN",  62;
    Iran,                             "IR", "IRN",  98;
    Iraq,                             "IQ", "IRQ",  964;
    Ireland,                          "IE", "IRL",  353;
    Israel,                           "IL", "ISR",  972;
    Italy,                            "IT", "ITA",  39;
    IvoryCoast,                       "CI", "CIV",  225;
    Jamaica,                          "JM", "JAM",  1;
    Japan,                            "JP", "JPN",  81;
    Jordan,                           "JO", "JOR",  962;
    Kazakhstan,                       "KZ", "KAZ",  7;
    Kenya,                            "KE", "KEN",  254;
    Kiribati,                         "KI", "KIR",  686;
    Kosovo,                           "XK", "XKS",  383;
    Kuwait,                           "KW", "KWT",  965;
    Kyrgyzstan,                       "KG", "KGZ",  996;
    Laos,                             "LA", "LAO",  856;
    Latvia,                           "LV", "LVA",  371;
    Lebanon,                          "LB", "LBN",  961;
    Lesotho,                          "LS", "LSO",  266;
    Liberia,                          "LR", "LBR",  231;
    Libya,                            "LY", "LBY",  218;
    Liechtenstein,                    "LI", "LIE",  423;
    Lithuania,                        "LT", "LTU",  370;
    Luxembourg,                       "LU", "LUX",  352;
    Madagascar,                       "MG", "MDG",  261;
    Malawi,                           "MW", "MWI",  265;
    Malaysia,                         "MY", "MYS",  60;
    Maldives,                         "MV", "MDV",  960;
    Mali,                             "ML", "MLI",  223;
    Malta,                            "MT", "MLT",  356;
    MarshallIslands,                  "MH", "MHL",  692;
    Mauritania,                       "MR", "MRT",  222;
    Mauritius,                        "MU", "MUS",  230;
    Mexico,                           "MX", "MEX",  52;
    Micronesia,                       "FM", "FSM",  691;
    Moldova,                          "MD", "MDA",  373;
    Monaco,                           "MC", "MCO",  377;
    Mongolia,                         "MN", "MNG",  976;
    Montenegro,                       "ME", "MNE",  382;
    Morocco,                          "MA", "MAR",  212;
    Mozambique,                       "MZ", "MOZ",  258;
    Myanmar,                          "MM", "MMR",  95;
    Namibia,                          "NA", "NAM",  264;
    Nauru,                            "NR", "NRU",  674;
    Nepal,                            "NP", "NPL",  977;
    Netherlands,                      "NL", "NLD",  31;
    NewZealand,                       "NZ", "NZL",  64;
    Nicaragua,                        "NI", "NIC",  505;
    Niger,                            "NE", "NER",  227;
    Nigeria,                          "NG", "NGA",  234;
    NorthKorea,                       "KP", "PRK",  850;
    NorthMacedonia,                   "MK", "MKD",  389;
    Norway,                           "NO", "NOR",  47;
    Oman,                             "OM", "OMN",  968;
    Pakistan,                         "PK", "PAK",  92;
    Palau,                            "PW", "PLW",  680;
    Palestine,                        "PS", "PSE",  970;
    Panama,                           "PA", "PAN",  507;
    PapuaNewGuinea,                   "PG", "PNG",  675;
    Paraguay,                         "PY", "PRY",  595;
    Peru,                             "PE", "PER",  51;
    Philippines,                      "PH", "PHL",  63;
    Poland,                           "PL", "POL",  48;
    Portugal,                         "PT", "PRT",  351;
    Qatar,                            "QA", "QAT",  974;
    Romania,                          "RO", "ROU",  40;
    Russia,                           "RU", "RUS",  7;
    Rwanda,                           "RW", "RWA",  250;
    SaintKittsAndNevis,               "KN", "KNA",  1;
    SaintLucia,                       "LC", "LCA",  1;
    SaintVincentAndTheGrenadines,     "VC", "VCT",  1;
    Samoa,                            "WS", "WSM",  685;
    SanMarino,                        "SM", "SMR",  378;
    SaoTomeAndPrincipe,               "ST", "STP",  239;
    SaudiArabia,                      "SA", "SAU",  966;
    Senegal,                          "SN", "SEN",  221;
    Serbia,                           "RS", "SRB",  381;
    Seychelles,                       "SC", "SYC",  248;
    SierraLeone,                      "SL", "SLE",  232;
    Singapore,                        "SG", "SGP",  65;
    Slovakia,                         "SK", "SVK",  421;
    Slovenia,                         "SI", "SVN",  386;
    SolomonIslands,                   "SB", "SLB",  677;
    Somalia,                          "SO", "SOM",  252;
    SouthAfrica,                      "ZA", "ZAF",  27;
    SouthKorea,                       "KR", "KOR",  82;
    SouthSudan,                       "SS", "SSD",  211;
    Spain,                            "ES", "ESP",  34;
    SriLanka,                         "LK", "LKA",  94;
    Sudan,                            "SD", "SDN",  249;
    Suriname,                         "SR", "SUR",  597;
    Sweden,                           "SE", "SWE",  46;
    Switzerland,                      "CH", "CHE",  41;
    Syria,                            "SY", "SYR",  963;
    Taiwan,                           "TW", "TWN",  886;
    Tajikistan,                       "TJ", "TJK",  992;
    Tanzania,                         "TZ", "TZA",  255;
    Thailand,                         "TH", "THA",  66;
    TimorLeste,                       "TL", "TLS",  670;
    Togo,                             "TG", "TGO",  228;
    Tonga,                            "TO", "TON",  676;
    TrinidadAndTobago,                "TT", "TTO",  1;
    Tunisia,                          "TN", "TUN",  216;
    Turkey,                           "TR", "TUR",  90;
    Turkmenistan,                     "TM", "TKM",  993;
    Tuvalu,                           "TV", "TUV",  688;
    Uganda,                           "UG", "UGA",  256;
    Ukraine,                          "UA", "UKR",  380;
    UnitedArabEmirates,               "AE", "ARE",  971;
    UnitedKingdom,                    "GB", "GBR",  44;
    UnitedStatesOfAmerica,            "US", "USA",  1;
    Uruguay,                          "UY", "URY",  598;
    Uzbekistan,                       "UZ", "UZB",  998;
    Vanuatu,                          "VU", "VUT",  678;
    VaticanCity,                      "VA", "VAT",  39;
    Venezuela,                        "VE", "VEN",  58;
    Vietnam,                          "VN", "VNM",  84;
    VirginIslandsBritish,             "VG", "VGB",  1;
    VirginIslandsUS,                  "VI", "VIR",  1;
    Yemen,                            "YE", "YEM",  967;
    Zambia,                           "ZM", "ZMB",  260;
    Zimbabwe,                         "ZW", "ZWE",  263;
];

impl Country {
    #[must_use]
    pub fn name(self) -> String {
        let variant_name = format!("{self:?}");
        let mut result = String::new();
        for (i, c) in variant_name.chars().enumerate() {
            if c.is_uppercase() && i > 0 {
                result.push(' ');
            }
            result.push(c);
        }
        result
    }

    #[must_use]
    pub fn flag_emoji(self) -> String {
        self.alpha2()
            .chars()
            .filter_map(|c| std::char::from_u32(0x1F1E6 + (c.to_ascii_uppercase() as u32 - 'A' as u32)))
            .collect()
    }

    // Per-country reference table: identical arms are kept split by country so each
    // entry stays independently editable.
    #[allow(clippy::match_same_arms)]
    #[must_use]
    pub const fn trunk_prefix(self) -> Option<&'static str> {
        match self {
            Self::UnitedStatesOfAmerica
            | Self::Canada
            | Self::Bahamas
            | Self::Barbados
            | Self::DominicanRepublic
            | Self::Jamaica
            | Self::TrinidadAndTobago => None,
            Self::Italy | Self::SanMarino | Self::VaticanCity => None,
            Self::Denmark | Self::Norway | Self::Iceland | Self::Liechtenstein | Self::Monaco | Self::Andorra => None,
            _ => Some("0"),
        }
    }
}

/// A phone number containing only digits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhoneNumber(String);

impl PhoneNumber {
    pub fn new(input: &str, max_digits: usize) -> Self {
        Self(input.chars().filter(char::is_ascii_digit).take(max_digits).collect())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn format(&self, country: Country) -> String {
        PhoneFormat::for_country(country).format(&self.0)
    }

    #[must_use]
    pub fn format_international(&self, country: Country) -> String {
        if self.0.is_empty() {
            return String::new();
        }
        let subscriber = match country.trunk_prefix() {
            Some(prefix) => self.0.strip_prefix(prefix).unwrap_or(&self.0),
            None => &self.0,
        };
        format!("{} {}", country.dial_code_formatted(), PhoneFormat::for_country(country).format(subscriber))
    }
}

pub struct PhoneFormat {
    pub groups: &'static [usize],
    pub max_digits: usize,
}

impl PhoneFormat {
    // Per-country reference table: identical group layouts are kept split by country
    // so each entry stays independently editable.
    #[allow(clippy::match_same_arms)]
    #[must_use]
    pub const fn for_country(country: Country) -> Self {
        match country {
            Country::UnitedStatesOfAmerica
            | Country::Canada
            | Country::Bahamas
            | Country::Barbados
            | Country::DominicanRepublic
            | Country::Jamaica
            | Country::TrinidadAndTobago => Self { groups: &[3, 3, 4], max_digits: 10 },
            Country::France => Self { groups: &[1, 2, 2, 2, 2], max_digits: 9 },
            Country::UnitedKingdom => Self { groups: &[4, 3, 3], max_digits: 10 },
            Country::Germany => Self { groups: &[3, 3, 4], max_digits: 10 },
            Country::Thailand => Self { groups: &[2, 3, 4], max_digits: 9 },
            Country::Japan => Self { groups: &[2, 4, 4], max_digits: 10 },
            Country::China => Self { groups: &[3, 4, 4], max_digits: 11 },
            Country::India => Self { groups: &[5, 5], max_digits: 10 },
            Country::Australia => Self { groups: &[3, 3, 3], max_digits: 9 },
            Country::Brazil => Self { groups: &[2, 5, 4], max_digits: 11 },
            Country::Mexico => Self { groups: &[2, 4, 4], max_digits: 10 },
            Country::Spain => Self { groups: &[3, 3, 3], max_digits: 9 },
            Country::Italy => Self { groups: &[3, 3, 4], max_digits: 10 },
            _ => Self { groups: &[3, 3, 4], max_digits: 15 },
        }
    }

    #[must_use]
    pub fn format(&self, digits: &str) -> String {
        let mut result = String::new();
        let mut chars = digits.chars().peekable();

        for (i, &group_size) in self.groups.iter().enumerate() {
            if chars.peek().is_none() {
                break;
            }
            if i > 0 {
                result.push(' ');
            }
            for _ in 0..group_size {
                if let Some(c) = chars.next() {
                    result.push(c);
                } else {
                    break;
                }
            }
        }

        for c in chars {
            result.push(c);
        }

        result
    }

    #[must_use]
    pub fn placeholder(&self) -> String {
        // `i % 10` is bounded to 0..10, so the `u8` cast never truncates.
        #[allow(clippy::cast_possible_truncation)]
        let digits: String = (0..self.max_digits).map(|i| char::from(b'0' + (i % 10) as u8)).collect();
        self.format(&digits)
    }
}

/* ========================================================== */
/*                     ✨ CONSTANTS ✨                        */
/* ========================================================== */

const COMMON_COUNTRIES: &[Country] = &[
    Country::SouthAfrica,
    Country::UnitedStatesOfAmerica,
    Country::UnitedKingdom,
    Country::France,
    Country::Germany,
    Country::Canada,
    Country::Australia,
    Country::Spain,
    Country::Italy,
    Country::Japan,
    Country::China,
    Country::India,
    Country::Brazil,
    Country::Mexico,
];

/// Parse a stored phone string into country + national digits.
/// Prefers an international `+` prefix; otherwise defaults to South Africa.
#[must_use]
pub fn parse_phone_number(raw: &str) -> (Country, PhoneNumber) {
    let trimmed = raw.trim();
    let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return (Country::SouthAfrica, PhoneNumber::default());
    }

    if trimmed.starts_with('+') {
        let mut best: Option<(Country, usize)> = None;
        for &country in Country::all() {
            let code = country.dial_code().to_string();
            if digits.starts_with(&code) {
                let len = code.len();
                if best.map_or(true, |(_, prev)| len > prev) {
                    best = Some((country, len));
                }
            }
        }
        if let Some((country, len)) = best {
            let rest = &digits[len..];
            let max = PhoneFormat::for_country(country).max_digits;
            return (country, PhoneNumber::new(rest, max));
        }
    }

    let country = Country::SouthAfrica;
    let max = PhoneFormat::for_country(country).max_digits;
    (country, PhoneNumber::new(&digits, max))
}

/* ========================================================== */
/*                     ✨ CLX COMPONENTS ✨                   */
/* ========================================================== */

#[component]
pub fn InputPhoneWrapper(#[props(default)] class: Option<String>, children: Element) -> Element {
    let merged = tw_merge!("flex w-full", class.as_deref().unwrap_or(""));
    rsx! { div { "data-name": "InputPhoneWrapper", class: "{merged}", {children} } }
}

/* ========================================================== */
/*                     ✨ FUNCTIONS ✨                        */
/* ========================================================== */

#[component]
fn CountryItem(
    country: Country,
    mut selected_country: Signal<Country>,
    mut open: Signal<bool>,
    mut search: Signal<String>,
) -> Element {
    let is_selected = selected_country() == country;
    let flag = country.flag_emoji();
    let name = country.name();
    let dial = country.dial_code_formatted();

    rsx! {
        button {
            r#type: "button",
            class: if is_selected {
                "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm bg-accent text-accent-foreground"
            } else {
                "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent hover:text-accent-foreground"
            },
            onclick: move |_| {
                selected_country.set(country);
                search.set(String::new());
                open.set(false);
            },
            span { class: "text-base", "{flag}" }
            span { class: "flex-1 truncate", "{name}" }
            span { class: "w-12 text-right text-muted-foreground", "{dial}" }
        }
    }
}

#[component]
pub fn InputPhone(
    #[props(default)] class: Option<String>,
    #[props(default)] value_signal: Option<Signal<PhoneNumber>>,
    #[props(default)] country_signal: Option<Signal<Country>>,
    #[props(default)] disabled: bool,
) -> Element {
    let internal_value_signal = use_signal(PhoneNumber::default);
    let internal_country_signal = use_signal(|| Country::SouthAfrica);
    let mut open = use_signal(|| false);
    let mut search = use_signal(String::new);

    let mut value = value_signal.unwrap_or(internal_value_signal);
    let selected_country = country_signal.unwrap_or(internal_country_signal);

    let wrapper_class = tw_merge!("relative flex w-full", class.as_deref().unwrap_or(""));
    let country = selected_country();
    let placeholder = PhoneFormat::for_country(country).placeholder();
    let formatted_value = value().format(country);
    let flag = country.flag_emoji();
    let dial = country.dial_code_formatted();
    let is_empty = value().is_empty();
    let query = search().to_lowercase();

    let matches = |c: Country| -> bool {
        if query.is_empty() {
            return true;
        }
        let hay = format!("{} {} {}", c.name(), c.alpha2(), c.dial_code_formatted()).to_lowercase();
        hay.contains(&query)
    };

    let common: Vec<Country> = COMMON_COUNTRIES.iter().copied().filter(|&c| matches(c)).collect();
    let rest: Vec<Country> = Country::all()
        .iter()
        .copied()
        .filter(|c| !COMMON_COUNTRIES.contains(c) && matches(*c))
        .collect();
    let none_found = common.is_empty() && rest.is_empty();

    rsx! {
        InputPhoneWrapper { class: Some(wrapper_class),
            button {
                r#type: "button",
                class: "inline-flex h-9 w-auto shrink-0 items-center gap-1 rounded-l-md rounded-r-none border border-r-0 border-input bg-background px-3 text-sm hover:bg-accent hover:text-accent-foreground disabled:cursor-not-allowed disabled:opacity-50",
                disabled: disabled,
                "aria-label": "Select country",
                "aria-expanded": if open() { "true" } else { "false" },
                onclick: move |_| {
                    if !disabled {
                        open.set(!open());
                    }
                },
                span { class: "text-base", "{flag}" }
                span { class: "text-xs text-muted-foreground", "{dial}" }
                ChevronsUpDown { class: Some("ml-1 size-3 opacity-50".into()) }
            }

            if open() {
                div {
                    class: "absolute left-0 top-full z-50 mt-1 w-[280px] overflow-hidden rounded-md border bg-popover text-popover-foreground shadow-md",
                    div { class: "flex items-center gap-2 border-b px-2",
                        Search { class: Some("size-4 shrink-0 text-muted-foreground".into()) }
                        input {
                            class: "h-10 w-full bg-transparent py-3 text-sm outline-none placeholder:text-muted-foreground",
                            placeholder: "Search country…",
                            value: "{search()}",
                            oninput: move |ev: FormEvent| search.set(ev.value()),
                        }
                    }
                    div { class: "max-h-[280px] min-h-0 overflow-y-auto p-1",
                        if none_found {
                            div { class: "py-6 text-center text-sm text-muted-foreground",
                                "No country found."
                            }
                        } else {
                            if !common.is_empty() {
                                div { class: "overflow-hidden p-1 text-foreground",
                                    for country in common {
                                        CountryItem {
                                            country,
                                            selected_country,
                                            open,
                                            search,
                                        }
                                    }
                                }
                            }
                            if !rest.is_empty() {
                                div { class: "overflow-hidden p-1 text-foreground",
                                    div { class: "px-2 py-1.5 text-xs font-medium text-muted-foreground",
                                        "All countries"
                                    }
                                    for country in rest {
                                        CountryItem {
                                            country,
                                            selected_country,
                                            open,
                                            search,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Phone number input - displays formatted, stores raw digits
            div { class: "relative flex-1",
                Input {
                    class: Some("w-full rounded-l-none pr-8".into()),
                    r#type: Some("tel".into()),
                    placeholder: Some(placeholder),
                    disabled: disabled,
                    value: formatted_value,
                    oninput: move |ev: FormEvent| {
                        let format = PhoneFormat::for_country(selected_country());
                        let phone = PhoneNumber::new(&ev.value(), format.max_digits);
                        value.set(phone);
                    },
                }
                if !(is_empty || disabled) {
                    button {
                        r#type: "button",
                        tabindex: "-1",
                        class: "absolute right-2 top-1/2 -translate-y-1/2 rounded-sm p-0.5 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground",
                        "aria-label": "Clear phone number",
                        onclick: move |_| value.set(PhoneNumber::default()),
                        X { class: Some("size-4".into()) }
                    }
                }
            }
        }
    }
}
