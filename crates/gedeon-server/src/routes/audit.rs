//! Consultation du journal d'activité (administrateurs).

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use gedeon_core::audit::{self, Entry};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::Auth;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/", get(list))
}

#[derive(Deserialize)]
struct Page {
    limit: Option<i64>,
    before: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    auth: Auth,
    Query(page): Query<Page>,
) -> ApiResult<Json<Vec<Entry>>> {
    auth.require_admin()?;
    Ok(Json(
        audit::list(&state.pool, page.limit.unwrap_or(100), page.before).await?,
    ))
}
