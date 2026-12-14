//! Recherche par le sens : avancement de la vectorisation (administrateurs).

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use gedeon_core::semantic::{self, Progress};

use crate::app::AppState;
use crate::auth::Admin;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/semantic", get(status))
}

async fn status(State(s): State<AppState>, _: Admin) -> ApiResult<Json<Progress>> {
    Ok(Json(
        semantic::progress(&s.pool, s.semantic.is_some()).await?,
    ))
}
