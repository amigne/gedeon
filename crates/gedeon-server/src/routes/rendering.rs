//! Format des pages des PDF produits par Gedeon (administrateurs).

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use gedeon_core::rendering::{self, Settings};

use crate::app::AppState;
use crate::auth::Admin;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/settings/rendering", get(read_settings).put(save_settings))
}

async fn read_settings(State(s): State<AppState>, _: Admin) -> ApiResult<Json<Settings>> {
    Ok(Json(rendering::settings(&s.pool).await?))
}

async fn save_settings(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Json(input): Json<Settings>,
) -> ApiResult<Json<Settings>> {
    Ok(Json(rendering::save(&s.pool, input, &auth.actor()).await?))
}
