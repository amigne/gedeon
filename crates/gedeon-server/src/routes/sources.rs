//! Sources automatiques : paramétrage réservé aux administrateurs.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use gedeon_core::audit;
use gedeon_core::sources::{self, Source, SourceInput};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::Auth;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/sources", get(list).post(create))
        .route("/sources/{id}", put(update).delete(delete))
        .route("/sources/{id}/run", post(run))
}

async fn list(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Vec<Source>>> {
    auth.require_admin()?;
    Ok(Json(sources::list(&s.pool).await?))
}

async fn create(
    State(s): State<AppState>,
    auth: Auth,
    Json(input): Json<SourceInput>,
) -> ApiResult<(StatusCode, Json<Source>)> {
    auth.require_admin()?;
    let src = sources::create(&s.pool, &s.secrets, &input).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "source.created",
        Some(&src.id.to_string()),
        json!({ "name": src.name, "kind": src.kind }),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(src)))
}

async fn update(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(input): Json<SourceInput>,
) -> ApiResult<Json<Source>> {
    auth.require_admin()?;
    let src = sources::update(&s.pool, &s.secrets, id, &input).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "source.updated",
        Some(&id.to_string()),
        json!({ "name": src.name, "password_changed": input.password.is_some() }),
    )
    .await?;
    Ok(Json(src))
}

async fn delete(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    let src = sources::get(&s.pool, id).await?;
    sources::delete(&s.pool, id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "source.deleted",
        Some(&id.to_string()),
        json!({ "name": src.name }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn run(State(s): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    sources::request_run(&s.pool, id).await?;
    Ok(StatusCode::ACCEPTED)
}
