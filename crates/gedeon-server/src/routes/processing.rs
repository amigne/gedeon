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
use crate::auth::Auth;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/rules", get(list_rules).post(create_rule))
        .route("/rules/{id}", put(update_rule).delete(delete_rule))
        .route("/jobs/stats", get(stats))
        .route("/jobs/failed", get(failed))
        .route("/jobs/{id}/retry", post(retry))
}

async fn list_rules(State(s): State<AppState>, _auth: Auth) -> ApiResult<Json<Vec<Rule>>> {
    Ok(Json(suggest::list_rules(&s.pool).await?))
}

async fn create_rule(
    State(s): State<AppState>,
    auth: Auth,
    Json(input): Json<RuleInput>,
) -> ApiResult<(StatusCode, Json<Rule>)> {
    auth.require_writer()?;
    Ok((
        StatusCode::CREATED,
        Json(suggest::create_rule(&s.pool, input).await?),
    ))
}

async fn update_rule(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(input): Json<RuleInput>,
) -> ApiResult<Json<Rule>> {
    auth.require_writer()?;
    Ok(Json(suggest::update_rule(&s.pool, id, input).await?))
}

async fn delete_rule(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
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

async fn stats(State(s): State<AppState>, _auth: Auth) -> ApiResult<Json<jobs::Stats>> {
    Ok(Json(jobs::stats(&s.pool).await?))
}

async fn failed(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Vec<jobs::FailedJob>>> {
    auth.require_writer()?;
    Ok(Json(jobs::list_failed(&s.pool).await?))
}

async fn retry(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    jobs::retry(&s.pool, id).await?;
    Ok(StatusCode::ACCEPTED)
}
