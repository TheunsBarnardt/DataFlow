//! Types safe to include in activated (enabled) durable flows.

/// Allowlist of node types with real executors suitable for activated runs.
/// PassThrough stubs, execute-noop event triggers, and AI Transform stub are excluded.
pub const RUNTIME_READY_TYPES: &[&str] = &[
    // Triggers that the engine/poller can actually fire
    "manual",
    "webhook",
    "schedule",
    "apiEndpoint",
    // Core graph
    "httpRequest",
    "set",
    "editFields",
    "if",
    "switch",
    "merge",
    "wait",
    "noOp",
    "stopAndError",
    "stickyNote",
    // Data helpers with real logic
    "filter",
    "sort",
    "limit",
    "splitInBatches",
    "splitOut",
    "aggregate",
    "summarize",
    "renameKeys",
    "removeDuplicates",
    "compareDatasets",
    "dateTime",
    "crypto",
    "html",
    "htmlExtract",
    "markdown",
    "code",
    // Integrations (credential/env backed)
    "llm",
    "approval",
    "sendEmail",
    "mssql",
    "postgres",
    "readFile",
    "writeFile",
    // Microsoft (Graph token / credentialId)
    "outlook",
    "microsoftGraph",
    "dynamics",
    "cmCom",
    "webhookRespond",
    "apiRespond",
];

/// AI / generative node types (allowed only when the task needs them).
pub const AI_NODE_TYPES: &[&str] = &["llm", "aiTransform", "approval"];

pub fn is_runtime_ready(type_name: &str) -> bool {
    RUNTIME_READY_TYPES.contains(&type_name)
}

pub fn is_ai_node(type_name: &str) -> bool {
    AI_NODE_TYPES.contains(&type_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_types_ready() {
        for t in ["schedule", "outlook", "llm", "sendEmail", "manual", "if", "httpRequest"] {
            assert!(is_runtime_ready(t), "{t} should be runtime ready");
        }
    }

    #[test]
    fn stubs_not_ready() {
        for t in ["outlookTrigger", "mcpCall", "aiTransform", "ftp", "rabbitmqTrigger"] {
            assert!(!is_runtime_ready(t), "{t} should not be runtime ready");
        }
    }
}
