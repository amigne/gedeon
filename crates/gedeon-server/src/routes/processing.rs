//! Règles de suggestion et file de traitement.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use gedeon_core::suggest::{self, Rule, RuleInput};
use gedeon_core::{audit, jobs};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Admin, Auth, Writer};
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/rules", get(list_rules).post(create_rule))
        .route("/rules/{id}", put(update_rule).delete(delete_rule))
        .route("/rules/reapply", get(reapply_preview).post(reapply))
        .route("/jobs/stats", get(stats))
        .route("/jobs/failed", get(failed))
        .route("/jobs/{id}/retry", post(retry))
}

async fn list_rules(State(s): State<AppState>, _auth: Auth) -> ApiResult<Json<Vec<Rule>>> {
    Ok(Json(suggest::list_rules(&s.pool).await?))
}

async fn create_rule(
    State(s): State<AppState>,
    _: Writer,
    Json(input): Json<RuleInput>,
) -> ApiResult<(StatusCode, Json<Rule>)> {
    Ok((
        StatusCode::CREATED,
        Json(suggest::create_rule(&s.pool, input).await?),
    ))
}

async fn update_rule(
    State(s): State<AppState>,
    _: Writer,
    Path(id): Path<Uuid>,
    Json(input): Json<RuleInput>,
) -> ApiResult<Json<Rule>> {
    Ok(Json(suggest::update_rule(&s.pool, id, input).await?))
}

async fn delete_rule(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    suggest::delete_rule(&s.pool, id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "rule.deleted",
        Some(&id.to_string()),
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Aperçu de « réappliquer les règles aux documents non confirmés ».
async fn reapply_preview(
    State(s): State<AppState>,
    _: Admin,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(
        json!({ "documents": suggest::reapply_count(&s.pool).await? }),
    ))
}

/// Réapplique les règles aux documents non confirmés, en tâche de fond.
async fn reapply(
    State(s): State<AppState>,
    Admin(auth): Admin,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let n = suggest::reapply(&s.pool).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "rules.reapplied",
        None,
        json!({ "documents": n }),
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "documents": n }))))
}

async fn stats(State(s): State<AppState>, _auth: Auth) -> ApiResult<Json<jobs::Stats>> {
    Ok(Json(jobs::stats(&s.pool).await?))
}

async fn failed(State(s): State<AppState>, _: Writer) -> ApiResult<Json<Vec<jobs::FailedJob>>> {
    Ok(Json(jobs::list_failed(&s.pool).await?))
}

async fn retry(State(s): State<AppState>, _: Writer, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    jobs::retry(&s.pool, id).await?;
    Ok(StatusCode::ACCEPTED)
}
