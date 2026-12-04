mod access_filter;
mod email;
mod files;
mod llm;
pub mod mcp_client;
mod mssql;
pub mod data_api_mssql;
mod popia_scrub;
mod postgres;

use botflow_node_api::NodeRegistry;
use std::sync::Arc;

pub use access_filter::AccessFilterNode;
pub use email::SendEmailNode;
pub use files::{ReadFileNode, WriteFileNode};
pub use llm::{AiTransformNode, ApprovalNode, LlmNode};
pub use mssql::{
    build_mssql_exec_batch, build_mssql_exec_batch_with_meta, format_mssql_type_display,
    get_mssql_procedure_signature, list_mssql_procedures, test_mssql_connection, MssqlNode,
    MssqlStoredProcNode, MssqlTestResult,
};
pub use popia_scrub::PopiaScrubNode;
pub use postgres::{PostgresNode, PostgresStoredProcNode};

pub fn register_integration_nodes(registry: &mut NodeRegistry) {
    registry.register(Arc::new(AccessFilterNode));
    registry.register(Arc::new(PopiaScrubNode));
    registry.register(Arc::new(MssqlNode));
    registry.register(Arc::new(MssqlStoredProcNode));
    registry.register(Arc::new(PostgresNode));
    registry.register(Arc::new(PostgresStoredProcNode));
    registry.register(Arc::new(SendEmailNode));
    registry.register(Arc::new(ReadFileNode));
    registry.register(Arc::new(WriteFileNode));
    registry.register(Arc::new(LlmNode::default()));
    registry.register(Arc::new(AiTransformNode));
    registry.register(Arc::new(ApprovalNode));
}
