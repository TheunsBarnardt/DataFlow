mod email;
mod files;
mod llm;
pub mod mcp_client;
mod mssql;
mod postgres;

use botflow_node_api::NodeRegistry;
use std::sync::Arc;

pub use email::SendEmailNode;
pub use files::{ReadFileNode, WriteFileNode};
pub use llm::{AiTransformNode, ApprovalNode, LlmNode};
pub use mssql::{
    test_mssql_connection, MssqlNode, MssqlStoredProcNode, MssqlTestResult,
};
pub use postgres::{PostgresNode, PostgresStoredProcNode};

pub fn register_integration_nodes(registry: &mut NodeRegistry) {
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
