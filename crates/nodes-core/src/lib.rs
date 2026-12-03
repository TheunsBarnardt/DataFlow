mod api_extra;
mod catalog;
mod cm_com;
mod control_extra;
mod data;
mod dataverse;
mod convert_to_file;
mod files_extra;
mod fixed_width;
mod partition_file;
mod fixed_cut;
mod form_trigger;
mod http;
mod logic;
mod microsoft;
mod runtime_ready;
mod triggers;
mod triggers_extra;
mod wait;

use botflow_node_api::NodeRegistry;

pub use catalog::{register_all_nodes, ALL_NODE_SPECS};
pub use form_trigger::{
    binary_payload_for_field, evaluate_form_access, form_fields_from_params,
    prepare_form_return_item, render_completion_html, render_form_html,
    render_form_html_with_options, trigger_respond_with, FormAccessDeny, FormRenderOptions,
    UploadedFile,
};
pub use runtime_ready::{is_ai_node, is_runtime_ready, AI_NODE_TYPES, RUNTIME_READY_TYPES};
pub use http::HttpRequestNode;
pub use logic::{IfNode, MergeNode, SetNode};
pub use triggers::{ManualTrigger, ScheduleTrigger, WebhookTrigger};
pub use wait::WaitNode;

/// Legacy helper — prefers [`register_all_nodes`].
pub fn register_core_nodes(registry: &mut NodeRegistry) {
    register_all_nodes(registry);
}
