//! Recherches enregistrées de l'utilisateur connecté (lecteurs compris).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use gedeon_core::saved::{self, SavedSearch, SavedSearchInput};
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::Auth;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/saved-searches", get(list).post(create))
        .route("/saved-searches/{id}", put(update).delete(delete))
}

async fn list(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Vec<SavedSearch>>> {
    Ok(Json(saved::list(&s.pool, auth.user.id).await?))
}

async fn create(
    State(s): State<AppState>,
    auth: Auth,
    Json(input): Json<SavedSearchInput>,
) -> ApiResult<(StatusCode, Json<SavedSearch>)> {
    Ok((
        StatusCode::CREATED,
        Json(saved::create(&s.pool, auth.user.id, &input).await?),
    ))
}

async fn update(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(input): Json<SavedSearchInput>,
) -> ApiResult<Json<SavedSearch>> {
    Ok(Json(
        saved::update(&s.pool, auth.user.id, id, &input).await?,
    ))
}

async fn delete(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    saved::delete(&s.pool, auth.user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
