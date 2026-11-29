//! Settings → Context: shared agent preferences.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch},
    Json, Router,
};
use botflow_storage::{self as storage};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routes::{audit_actor, error_response, HttpState};

pub fn router() -> Router<HttpState> {
    Router::new()
        .route(
            "/api/settings/context",
            get(get_context).patch(patch_context),
        )
        .route(
            "/api/settings/context/preferences",
            get(list_preferences).post(create_preference),
        )
        .route(
            "/api/settings/context/preferences/{id}",
            patch(update_preference).delete(delete_preference),
        )
}

async fn get_context(State(state): State<HttpState>, _user: AuthUser) -> Response {
    match state.app.get_context_settings().await {
        Ok(settings) => Json(json!({ "settings": settings })).into_response(),
        Err(e) => error_response(e),
    }
}

async fn patch_context(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<Value>,
) -> Response {
    let (actor_id, actor) = audit_actor(&user);
    match state.app.update_context_settings(body).await {
        Ok(settings) => {
            let _ = storage::record_change(
                &state.app.db,
                &actor_id,
                &actor,
                "settings",
                "update",
                "context",
                "Context preferences",
                None,
                Some(json!({ "enabled": settings.get("enabled") })),
            )
            .await;
            Json(json!({ "settings": settings })).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn list_preferences(State(state): State<HttpState>, _user: AuthUser) -> Response {
    match state.app.list_context_preferences().await {
        Ok(preferences) => Json(json!({ "preferences": preferences })).into_response(),
        Err(e) => error_response(e),
    }
}

#[derive(Debug, Deserialize)]
struct PrefBody {
    #[serde(alias = "content")]
    text: String,
}

async fn create_preference(
    State(state): State<HttpState>,
    user: AuthUser,
    Json(body): Json<PrefBody>,
) -> Response {
    let (actor_id, actor) = audit_actor(&user);
    match state.app.create_context_preference(&body.text).await {
        Ok(pref) => {
            let id = pref
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let _ = storage::record_change(
                &state.app.db,
                &actor_id,
                &actor,
                "preference",
                "create",
                &id,
                "AI preference",
                None,
                Some(pref.clone()),
            )
            .await;
            (StatusCode::CREATED, Json(json!({ "preference": pref }))).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn update_preference(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<PrefBody>,
) -> Response {
    let (actor_id, actor) = audit_actor(&user);
    match state.app.update_context_preference(&id, &body.text).await {
        Ok(pref) => {
            let _ = storage::record_change(
                &state.app.db,
                &actor_id,
                &actor,
                "preference",
                "update",
                &id,
                "AI preference",
                None,
                Some(pref.clone()),
            )
            .await;
            Json(json!({ "preference": pref })).into_response()
        }
        Err(e) => error_response(e),
    }
}

async fn delete_preference(
    State(state): State<HttpState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Response {
    let (actor_id, actor) = audit_actor(&user);
    match state.app.delete_context_preference(&id).await {
        Ok(true) => {
            let _ = storage::record_change(
                &state.app.db,
                &actor_id,
                &actor,
                "preference",
                "delete",
                &id,
                "AI preference",
                None,
                None,
            )
            .await;
            Json(json!({ "ok": true })).into_response()
        }
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "preference not found" })),
        )
            .into_response(),
        Err(e) => error_response(e),
    }
}
