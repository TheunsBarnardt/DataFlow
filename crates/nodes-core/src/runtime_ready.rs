//! Types safe to include in activated (enabled) durable flows.

/// Allowlist of node types with real executors suitable for activated runs.
pub const RUNTIME_READY_TYPES: &[&str] = &[
    // Triggers
    "manual",
    "webhook",
    "schedule",
    "apiEndpoint",
    "interval",
    "rabbitmqTrigger",
    "redisTrigger",
    "outlookTrigger",
    "teamsTrigger",
    "whatsappTrigger",
    "formTrigger",
    "errorTrigger",
    "localFileTrigger",
    "sseTrigger",
    "rssFeedTrigger",
    "emailTriggerImap",
    "executeWorkflowTrigger",
    "workflowTrigger",
    "activationTrigger",
    "simulateTrigger",
    "mcpServerTrigger",
    "evaluationTrigger",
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
    "executeCommand",
    "executeWorkflow",
    "mcpCall",
    // Data helpers
    "filter",
    "sort",
    "limit",
    "splitInBatches",
    "splitOut",
    "aggregate",
    "summarize",
    "itemLists",
    "renameKeys",
    "removeDuplicates",
    "compareDatasets",
    "dateTime",
    "crypto",
    "html",
    "htmlExtract",
    "markdown",
    "code",
    "aiTransform",
    "totp",
    "timeSaved",
    "dataTable",
    "executionData",
    "simulate",
    "debugHelper",
    "evaluation",
    // Integrations
    "llm",
    "approval",
    "sendEmail",
    "accessFilter",
    "popiaScrub",
    "mssql",
    "mssqlStoredProc",
    "postgres",
    "postgresStoredProc",
    "readFile",
    "writeFile",
    "listFiles",
    "moveFile",
    "copyFile",
    "deleteFile",
    "csv",
    "json",
    "xml",
    "excel",
    "zip",
    "compression",
    "convertToFile",
    "extractFromFile",
    "partitionFile",
    "fixedCut",
    "readPdf",
    "moveBinaryData",
    "editImage",
    "icalendar",
    // API
    "graphql",
    "jwt",
    "rssRead",
    "form",
    "ftp",
    "ssh",
    "git",
    "ldap",
    "webhookRespond",
    "apiRespond",
    // Microsoft
    "outlook",
    "microsoftGraph",
    "dynamics",
    "excelOnline",
    "sharepoint",
    "cmCom",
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
    fn former_stubs_now_ready() {
        for t in ["outlookTrigger", "mcpCall", "aiTransform", "ftp", "rabbitmqTrigger", "excel"] {
            assert!(is_runtime_ready(t), "{t} should be runtime ready");
        }
    }

    #[test]
    fn n8n_removed() {
        assert!(!is_runtime_ready("n8nApi"));
        assert!(!is_runtime_ready("n8nTrigger"));
    }
}
