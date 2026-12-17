//! Administration des comptes (réservée aux administrateurs).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use gedeon_core::accounts::{self, NewUser, UserUpdate, UserView};
use gedeon_core::audit;
use gedeon_core::sessions;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Admin, Auth};
use crate::error::{ApiError, ApiResult};

/// Mot de passe et double authentification de son propre compte : par « Mon compte »,
/// qui demande le mot de passe actuel et renouvelle le jeton de la session. Les routes
/// d'administration ne doivent pas permettre de contourner ces garanties avec une
/// session volée (issue #69).
fn not_self(auth: &Auth, id: Uuid) -> ApiResult<()> {
    if auth.user.id == id {
        return Err(ApiError::bad_request(
            "pour votre propre compte, passez par « Mon compte » (mot de passe actuel demandé)",
        ));
    }
    Ok(())
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", get(read).patch(update))
        .route("/{id}/password", post(reset_password))
        .route("/{id}/unlock", post(unlock))
        .route("/{id}/totp", delete(reset_totp))
}

async fn list(State(state): State<AppState>, _: Admin) -> ApiResult<Json<Vec<UserView>>> {
    let users = accounts::list(&state.pool).await?;
    Ok(Json(users.iter().map(UserView::from).collect()))
}

async fn read(
    State(state): State<AppState>,
    _: Admin,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<UserView>> {
    Ok(Json(UserView::from(&accounts::get(&state.pool, id).await?)))
}

async fn create(
    State(state): State<AppState>,
    Admin(auth): Admin,
    Json(new): Json<NewUser>,
) -> ApiResult<(StatusCode, Json<UserView>)> {
    let user = accounts::create(&state.pool, new).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "user.created",
        Some(&user.username),
        json!({ "role": user.role }),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(UserView::from(&user))))
}

async fn update(
    State(state): State<AppState>,
    Admin(auth): Admin,
    Path(id): Path<Uuid>,
    Json(upd): Json<UserUpdate>,
) -> ApiResult<Json<UserView>> {
    let changes = json!({
        "display_name": upd.display_name.is_some(),
        "email": upd.email.is_some(),
        "role": upd.role,
        "disabled": upd.disabled,
    });
    let user = accounts::update(&state.pool, id, upd).await?;
    if user.disabled {
        sessions::delete_for_user(&state.pool, user.id, None).await?;
    }
    audit::record(
        &state.pool,
        &auth.actor(),
        "user.updated",
        Some(&user.username),
        changes,
    )
    .await?;
    Ok(Json(UserView::from(&user)))
}

#[derive(Deserialize)]
struct NewPassword {
    new_password: String,
}

async fn reset_password(
    State(state): State<AppState>,
    Admin(auth): Admin,
    Path(id): Path<Uuid>,
    Json(req): Json<NewPassword>,
) -> ApiResult<StatusCode> {
    not_self(&auth, id)?;
    let user = accounts::get(&state.pool, id).await?;
    accounts::set_password(&state.pool, id, req.new_password).await?;
    sessions::delete_for_user(&state.pool, id, None).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "user.password_reset",
        Some(&user.username),
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlock(
    State(state): State<AppState>,
    Admin(auth): Admin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let user = accounts::get(&state.pool, id).await?;
    accounts::unlock(&state.pool, id).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "user.unlocked",
        Some(&user.username),
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn reset_totp(
    State(state): State<AppState>,
    Admin(auth): Admin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    not_self(&auth, id)?;
    let user = accounts::get(&state.pool, id).await?;
    accounts::disable_totp(&state.pool, id).await?;
    // Sessions de l'utilisateur fermées, comme après un changement de mot de passe.
    sessions::delete_for_user(&state.pool, id, None).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "user.totp_reset",
        Some(&user.username),
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
