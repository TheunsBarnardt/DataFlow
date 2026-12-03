use async_trait::async_trait;
use botflow_node_api::{
    ExecutionContext, NodeError, NodeExecutor, NodeMetadata, NodeResult, PortDef,
};
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde_json::{json, Value};

pub struct SendEmailNode;

fn param_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

fn cred_str(data: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = data.get(*k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
    }
    None
}

#[async_trait]
impl NodeExecutor for SendEmailNode {
    fn metadata(&self) -> NodeMetadata {
        NodeMetadata {
            type_name: "sendEmail".into(),
            display_name: "Send Email".into(),
            category: "communication".into(),
            description: "Send email via SMTP credential (select/create); SMTP_* env is fallback only".into(),
            version: 1,
            is_trigger: false,
            runtime_ready: true,
            inputs: vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
            outputs: vec![PortDef {
                id: "main".into(),
                name: "Main".into(),
            }],
        }
    }

    async fn execute(&self, ctx: ExecutionContext) -> Result<NodeResult, NodeError> {
        let to = param_str(&ctx.node.parameters, "to")
            .ok_or_else(|| NodeError::Config("to is required".into()))?;
        let subject = param_str(&ctx.node.parameters, "subject").unwrap_or("(no subject)");
        let body = param_str(&ctx.node.parameters, "text")
            .or_else(|| param_str(&ctx.node.parameters, "body"))
            .or_else(|| param_str(&ctx.node.parameters, "html"))
            .unwrap_or("");

        let cred_id = param_str(&ctx.node.parameters, "credentialId");
        let cred = cred_id.and_then(|id| ctx.credentials.get(id));

        let from = param_str(&ctx.node.parameters, "from")
            .map(|s| s.to_string())
            .or_else(|| cred.and_then(|c| cred_str(c, &["from", "user", "username"])))
            .or_else(|| std::env::var("SMTP_FROM").ok())
            .ok_or_else(|| NodeError::Config("from, credential from/user, or SMTP_FROM required".into()))?;

        let host = param_str(&ctx.node.parameters, "host")
            .map(|s| s.to_string())
            .or_else(|| cred.and_then(|c| cred_str(c, &["host", "smtpHost"])))
            .or_else(|| std::env::var("SMTP_HOST").ok())
            .unwrap_or_else(|| "localhost".into());

        let port: u16 = ctx
            .node
            .parameters
            .get("port")
            .and_then(|v| v.as_u64())
            .map(|n| n as u16)
            .or_else(|| {
                cred.and_then(|c| {
                    c.get("port")
                        .and_then(|v| v.as_u64())
                        .or_else(|| c.get("port").and_then(|v| v.as_str()).and_then(|s| s.parse().ok()))
                })
                .map(|n| n as u16)
            })
            .or_else(|| std::env::var("SMTP_PORT").ok().and_then(|p| p.parse().ok()))
            .unwrap_or(587);

        let user = param_str(&ctx.node.parameters, "user")
            .map(|s| s.to_string())
            .or_else(|| cred.and_then(|c| cred_str(c, &["user", "username", "smtpUser"])))
            .or_else(|| std::env::var("SMTP_USER").ok());
        let pass = param_str(&ctx.node.parameters, "password")
            .map(|s| s.to_string())
            .or_else(|| cred.and_then(|c| cred_str(c, &["password", "pass", "smtpPassword"])))
            .or_else(|| std::env::var("SMTP_PASSWORD").ok());

        let email = Message::builder()
            .from(
                from.parse::<Mailbox>()
                    .map_err(|e| NodeError::Config(e.to_string()))?,
            )
            .to(to
                .parse::<Mailbox>()
                .map_err(|e| NodeError::Config(e.to_string()))?)
            .subject(subject)
            .body(body.to_string())
            .map_err(|e| NodeError::msg(e.to_string()))?;

        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host)
            .map_err(|e| NodeError::msg(e.to_string()))?
            .port(port);
        if let (Some(u), Some(p)) = (user, pass) {
            builder = builder.credentials(Credentials::new(u, p));
        }
        let mailer = builder.build();
        mailer
            .send(email)
            .await
            .map_err(|e| NodeError::msg(e.to_string()))?;
        Ok(NodeResult::single(vec![json!({ "sent": true, "to": to })]))
    }
}
