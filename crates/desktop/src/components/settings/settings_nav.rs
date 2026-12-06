#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsPageId {
    Profile,
    Users,
    Roles,
    Companies,
    Authentication,
    Mcp,
    Assistant,
    Agents,
    Context,
    Chat,
    Api,
    MongoDb,
    Cutover,
}

impl SettingsPageId {
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Users => "users",
            Self::Roles => "roles",
            Self::Companies => "companies",
            Self::Authentication => "authentication",
            Self::Mcp => "mcp",
            Self::Assistant => "assistant",
            Self::Agents => "agents",
            Self::Context => "context",
            Self::Chat => "chat",
            Self::Api => "api",
            Self::MongoDb => "mongodb",
            Self::Cutover => "cutover",
        }
    }

    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "users" => Self::Users,
            "roles" => Self::Roles,
            "companies" => Self::Companies,
            "authentication" => Self::Authentication,
            "mcp" => Self::Mcp,
            "assistant" => Self::Assistant,
            "agents" => Self::Agents,
            "context" => Self::Context,
            "chat" => Self::Chat,
            "api" => Self::Api,
            "mongodb" | "policies" => Self::MongoDb,
            "cutover" => Self::Cutover,
            _ => Self::Profile,
        }
    }
}


#[derive(Clone, PartialEq)]
pub struct SettingsNavItem {
    pub id: SettingsPageId,
    pub label: &'static str,
    pub badge: Option<&'static str>,
    pub admin_only: bool,
    /// Hidden unless the caller has this permission (or `*`).
    pub permission: Option<&'static str>,
}

impl SettingsNavItem {
    const fn new(id: SettingsPageId, label: &'static str) -> Self {
        Self {
            id,
            label,
            badge: None,
            admin_only: false,
            permission: None,
        }
    }

    const fn admin(mut self) -> Self {
        self.admin_only = true;
        self
    }

    const fn badge(mut self, badge: &'static str) -> Self {
        self.badge = Some(badge);
        self
    }

    const fn requires(mut self, permission: &'static str) -> Self {
        self.permission = Some(permission);
        self
    }
}

#[derive(Clone, PartialEq)]
pub struct SettingsNavGroup {
    pub label: Option<&'static str>,
    pub items: Vec<SettingsNavItem>,
}

fn has_permission(permissions: &[String], permission: &str) -> bool {
    permissions.iter().any(|p| p == permission || p == "*")
}

pub fn visible_settings_nav(is_admin: bool, permissions: &[String]) -> Vec<SettingsNavGroup> {
    let groups: Vec<SettingsNavGroup> = vec![
        SettingsNavGroup {
            label: Some("Personal"),
            items: vec![SettingsNavItem::new(SettingsPageId::Profile, "Profile & preferences")],
        },
        SettingsNavGroup {
            label: Some("People & access"),
            items: vec![
                SettingsNavItem::new(SettingsPageId::Users, "Users").admin(),
                SettingsNavItem::new(SettingsPageId::Roles, "Instance Roles").admin(),
                SettingsNavItem::new(SettingsPageId::Companies, "Companies").admin(),
            ],
        },
        SettingsNavGroup {
            label: None,
            items: vec![SettingsNavItem::new(SettingsPageId::Authentication, "Authentication").admin()],
        },
        SettingsNavGroup {
            label: Some("AI"),
            items: vec![
                SettingsNavItem::new(SettingsPageId::Mcp, "Instance-level MCP").requires("settings.manage"),
                SettingsNavItem::new(SettingsPageId::Assistant, "Assistant"),
                SettingsNavItem::new(SettingsPageId::Context, "Context").badge("Preview"),
            ],
        },
        SettingsNavGroup {
            label: Some("Integrations"),
            items: vec![SettingsNavItem::new(SettingsPageId::Api, "API Integration").requires("keys.manage")],
        },
        SettingsNavGroup {
            label: Some("Database"),
            items: vec![SettingsNavItem::new(SettingsPageId::MongoDb, "MongoDB Management").admin()],
        },
    ];

    groups
        .into_iter()
        .map(|mut g| {
            g.items.retain(|i| {
                (!i.admin_only || is_admin)
                    && i.permission.map_or(true, |p| has_permission(permissions, p))
            });
            g
        })
        .filter(|g| !g.items.is_empty())
        .collect()
}
