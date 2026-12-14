//! Échéances (F-50, F-51) : liste de l'accueil, échéances d'un document, suite
//! donnée (éditeurs) et réglage du récapitulatif par e-mail (chaque compte).

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use gedeon_core::deadlines::{self, Action, Digest, Item, Upcoming};
use gedeon_core::{audit, documents};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Auth, Writer};
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/deadlines", get(list))
        .route("/deadlines/{document}", get(of_document))
        .route("/deadlines/{document}/{field}", post(act))
        .route("/account/reminders", get(read_digest).put(save_digest))
}

#[derive(Deserialize)]
struct ListQuery {
    days: Option<i64>,
}

async fn list(
    State(s): State<AppState>,
    _: Auth,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Upcoming>> {
    Ok(Json(
        deadlines::upcoming(&s.pool, deadlines::today(), q.days.unwrap_or(30)).await?,
    ))
}

async fn of_document(
    State(s): State<AppState>,
    _: Auth,
    Path(document): Path<Uuid>,
) -> ApiResult<Json<Vec<Item>>> {
    documents::get(&s.pool, document).await?;
    Ok(Json(deadlines::for_document(&s.pool, document).await?))
}

async fn act(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path((document, field)): Path<(Uuid, Uuid)>,
    Json(action): Json<Action>,
) -> ApiResult<Json<Item>> {
    let it = deadlines::act(
        &s.pool,
        document,
        field,
        &action,
        auth.user.id,
        deadlines::today(),
    )
    .await?;
    let (name, extra) = match &action {
        Action::Done => ("deadline.done", json!({})),
        Action::Postpone { to } => ("deadline.postponed", json!({ "to": to })),
        Action::Reopen => ("deadline.reopened", json!({})),
    };
    let mut details = json!({ "field": it.field_name, "due_date": it.due_date });
    if let (Some(d), Some(e)) = (details.as_object_mut(), extra.as_object()) {
        d.extend(e.clone());
    }
    audit::record(
        &s.pool,
        &auth.actor(),
        name,
        Some(&document.to_string()),
        details,
    )
    .await?;
    Ok(Json(it))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reminders {
    digest: Digest,
}

async fn read_digest(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Reminders>> {
    Ok(Json(Reminders {
        digest: deadlines::digest(&s.pool, auth.user.id).await?,
    }))
}

async fn save_digest(
    State(s): State<AppState>,
    auth: Auth,
    Json(r): Json<Reminders>,
) -> ApiResult<Json<Reminders>> {
    deadlines::set_digest(&s.pool, auth.user.id, r.digest).await?;
    Ok(Json(r))
}
