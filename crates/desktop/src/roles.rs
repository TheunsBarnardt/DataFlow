#[allow(dead_code)]
pub struct RoleCapability {
    pub id: &'static str,
    pub label: &'static str,
}

#[allow(dead_code)]
pub struct RoleDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub capabilities: &'static [RoleCapability],
}

#[allow(dead_code)]
pub static ROLE_DEFINITIONS: &[RoleDefinition] = &[
    RoleDefinition {
        id: "admin",
        name: "Admin",
        description: "Full instance control, including users and settings. MCP inherits the same rights.",
        capabilities: &[
            RoleCapability {
                id: "settings",
                label: "Manage settings & users",
            },
            RoleCapability {
                id: "workflows_write",
                label: "Create and edit workflows / API projects",
            },
            RoleCapability {
                id: "credentials",
                label: "Manage credentials",
            },
            RoleCapability {
                id: "execute",
                label: "Execute workflows",
            },
            RoleCapability {
                id: "api",
                label: "Call API projects",
            },
        ],
    },
    RoleDefinition {
        id: "editor",
        name: "Editor",
        description: "Build and run workflows; MCP can create/edit/run within these rights.",
        capabilities: &[
            RoleCapability {
                id: "workflows_write",
                label: "Create and edit workflows / API projects",
            },
            RoleCapability {
                id: "credentials",
                label: "Manage credentials",
            },
            RoleCapability {
                id: "execute",
                label: "Execute workflows",
            },
            RoleCapability {
                id: "api",
                label: "Call API projects",
            },
        ],
    },
    RoleDefinition {
        id: "viewer",
        name: "Viewer",
        description: "Read-only access to workflows, runs, and insights (MCP search/details only).",
        capabilities: &[
            RoleCapability {
                id: "workflows_read",
                label: "View workflows",
            },
            RoleCapability {
                id: "runs_read",
                label: "View executions & insights",
            },
        ],
    },
    RoleDefinition {
        id: "api_consumer",
        name: "API consumer",
        description: "Call published API project endpoints with scoped keys.",
        capabilities: &[RoleCapability {
            id: "api",
            label: "Call API projects",
        }],
    },
    RoleDefinition {
        id: "mcp_consumer",
        name: "MCP consumer",
        description: "Agent client: read workflows, execute Available-in-MCP flows, call APIs — same rights via MCP (no separate MCP grant).",
        capabilities: &[
            RoleCapability {
                id: "workflows_read",
                label: "View workflows",
            },
            RoleCapability {
                id: "execute",
                label: "Execute workflows",
            },
            RoleCapability {
                id: "api",
                label: "Call API projects",
            },
        ],
    },
    RoleDefinition {
        id: "shell_user",
        name: "Shell user",
        description: "End-user of a dumb client shell (BFF / screen APIs).",
        capabilities: &[
            RoleCapability {
                id: "bff",
                label: "Call screen / BFF endpoints",
            },
            RoleCapability {
                id: "api",
                label: "Call API projects",
            },
        ],
    },
];
