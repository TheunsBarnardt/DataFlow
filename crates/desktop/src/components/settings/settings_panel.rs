use dioxus::prelude::*;

use super::assistant_panel::AssistantPanel;
use super::authentication_panel::AuthenticationPanel;
use super::companies_panel::CompaniesPanel;
use super::context_panel::ContextPanel;
use super::cutover_panel::CutoverPanel;
use super::dataflow_api_panel::DataFlowApiPanel;
use super::mcp_panel::McpPanel;
use super::mongodb_panel::MongodbPanel;
use super::profile_panel::ProfilePanel;
use super::roles_panel::RolesPanel;
use super::settings_nav::SettingsPageId;
use super::users_panel::UsersPanel;

#[component]
pub fn SettingsPanel(
    page: SettingsPageId,
    is_admin: bool,
    #[allow(unused_variables)] on_navigate: Option<EventHandler<SettingsPageId>>,
) -> Element {
    rsx! {
        div { class: "flex h-full min-h-0 flex-1 flex-col overflow-hidden",
            if page == SettingsPageId::Profile {
                ProfilePanel {}
            } else if page == SettingsPageId::Users && is_admin {
                UsersPanel {}
            } else if page == SettingsPageId::Roles {
                RolesPanel {}
            } else if page == SettingsPageId::Companies && is_admin {
                CompaniesPanel {}
            } else if page == SettingsPageId::Authentication {
                AuthenticationPanel {}
            } else if page == SettingsPageId::Cutover && is_admin {
                CutoverPanel {}
            } else if page == SettingsPageId::Mcp {
                McpPanel {}
            } else if page == SettingsPageId::Assistant
                || page == SettingsPageId::Agents
                || page == SettingsPageId::Chat
            {
                AssistantPanel {}
            } else if page == SettingsPageId::Context {
                ContextPanel {}
            } else if page == SettingsPageId::Api {
                DataFlowApiPanel {}
            } else if page == SettingsPageId::MongoDb && is_admin {
                MongodbPanel {}
            } else {
                ProfilePanel {}
            }
        }
    }
}