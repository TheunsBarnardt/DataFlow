use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routes::{audit_actor, error_response, HttpState};

pub fn router() -> Router<HttpState> {
    Router::new()
        .route("/api/threads", get(list_threads).post(create_thread))
        .route("/api/v1/threads", get(list_threads).post(create_thread))
        .route("/api/threads/{id}", get(get_thread).delete(delete_thread))
        .route("/api/v1/threads/{id}", get(get_thread).delete(delete_thread))
        .route("/api/threads/{id}/messages", post(post_message))
        .route("/api/v1/threads/{id}/messages", post(post_message))
}

#[derive(Debug, Deserialize)]
struct ListThreadsQuery {
    #[serde(default, rename = "workflowId", alias = "workflow_id")]
    workflow_id: Option<String>,
}

async fn list_threads(
    State(state): State<HttpState>,
    user: AuthUser,
    Query(q): Query<ListThreadsQuery>,
) -> Response {
    let workflow_id = q
        .workflow_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match state.app.list_threads(workflow_id, &user.sub).await {
        Ok(threads) => {
            let list: Vec<Value> = threads
                .into_iter()
                .map(|t| {
                    json!({
                        "id": t.id,
                        "_id": t.id,
                        "title": t.title,
                        "workflowId": t.workflow_id,
                        "createdAt": t.created_at,
                        "updatedAt": t.updated_at,
                    })
                })
                .collect();
            Json(json!({ "threads": list })).into_response()
        }
        Err(e) => error_response(e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateThreadBody {
    #[serde(default)]
    workflow_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

async fn create_thread(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<CreateThreadBody>,
) -> Response {
    match state
        .app
        .create_thread(body.workflow_id, body.title, Some(user.sub.clone()))
        .await
    {
        Ok(thread) => (
            StatusCode::CREATED,
            Json(json!({ "thread": thread_json(&thread) })),
        )
            .into_response(),
        Err(e) => error_response(e),
    }
}

async fn get_thread(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    match state.app.get_thread_for_owner(&id, &user.sub).await {
        Ok(Some(thread)) => Json(json!({ "thread": thread_json(&thread) })).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "not found" })),
        )
            .into_response(),
        Err(e) => error_response(e),
    }
}

async fn delete_thread(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    match state.app.get_thread_for_owner(&id, &user.sub).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "not found" })),
            )
                .into_response()
        }
        Err(e) => return error_response(e),
    }
    match state.app.delete_thread(&id).await {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "not found" })),
        )
            .into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostMessageBody {
    content: String,
    #[serde(default)]
    workflow_id: Option<String>,
    /// `plan` = design only; `agent` (default) = create/edit with tools.
    #[serde(default)]
    mode: Option<String>,
}

async fn post_message(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<PostMessageBody>,
) -> Response {
    let content = body.content.trim().to_string();
    if content.is_empty() {
        return error_response("content is required");
    }
    match state.app.get_thread_for_owner(&id, &user.sub).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "thread not found" })),
            )
                .into_response()
        }
        Err(e) => return error_response(e),
    }
    let mode = botflow_application_services::AgentChatMode::parse(body.mode.as_deref());
    let (aid, alabel) = audit_actor(&user);
    match state
        .app
        .post_thread_message(&id, content, body.workflow_id, mode, aid, alabel)
        .await
    {
        Ok(thread) => Json(json!({ "thread": thread_json(&thread) })).into_response(),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("not found") {
                (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": msg })),
                )
                    .into_response()
            } else {
                error_response(e)
            }
        }
    }
}

fn thread_json(t: &botflow_storage::ThreadDoc) -> Value {
    json!({
        "id": t.id,
        "_id": t.id,
        "title": t.title,
        "workflowId": t.workflow_id,
        "messages": t.messages.iter().map(|m| json!({
            "id": m.id,
            "role": m.role,
            "content": m.content,
            "toolName": m.tool_name,
            "createdAt": m.created_at,
        })).collect::<Vec<_>>(),
        "createdAt": t.created_at,
        "updatedAt": t.updated_at,
        "createdBy": t.created_by,
    })
}
