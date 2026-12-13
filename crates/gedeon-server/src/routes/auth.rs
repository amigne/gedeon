//! Connexion, déconnexion, compte courant, mot de passe, sessions et 2FA.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use gedeon_core::accounts::{self, Login, UserView};
use gedeon_core::audit::{self, Actor};
use gedeon_core::sessions;
use qrcode::QrCode;
use qrcode::render::svg;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Auth, ClientInfo, clear_cookie, session_cookie};
use crate::error::{ApiError, ApiResult};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/me", get(me))
        .route("/password", post(change_password))
        .route("/sessions", get(list_sessions))
        .route("/sessions/{id}", delete(close_session))
        .route("/totp/setup", post(totp_setup))
        .route("/totp/confirm", post(totp_confirm))
        .route("/totp/disable", post(totp_disable))
}

#[derive(Serialize)]
struct MeResponse {
    user: UserView,
    csrf_token: String,
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
    totp: Option<String>,
}

async fn login(
    State(state): State<AppState>,
    client: ClientInfo,
    Json(req): Json<LoginRequest>,
) -> ApiResult<Response> {
    rate_limit(&state, &client)?;
    let attempted: String = req.username.trim().chars().take(64).collect();
    let outcome = accounts::authenticate(
        &state.pool,
        &state.secrets,
        &req.username,
        &req.password,
        req.totp.as_deref(),
    )
    .await?;

    match outcome {
        Login::Success(user) => {
            let (token, session) = sessions::create(
                &state.pool,
                user.id,
                client.ip,
                client.user_agent.as_deref(),
                state.session_policy,
            )
            .await?;
            let actor = Actor {
                user_id: Some(user.id),
                username: Some(user.username.clone()),
                ip: client.ip,
            };
            audit::record(&state.pool, &actor, "auth.login", None, json!({})).await?;
            let max_age = state.session_policy.absolute.num_seconds();
            let body = MeResponse {
                user: UserView::from(user.as_ref()),
                csrf_token: session.csrf_token,
            };
            Ok((
                [(
                    header::SET_COOKIE,
                    session_cookie(state.cookie_secure, &token, max_age),
                )],
                Json(body),
            )
                .into_response())
        }
        Login::TotpRequired => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "totp_required",
            "code de double authentification requis",
        )),
        Login::Failed => {
            let actor = Actor {
                ip: client.ip,
                ..Actor::default()
            };
            audit::record(
                &state.pool,
                &actor,
                "auth.login_failed",
                Some(&attempted),
                json!({}),
            )
            .await?;
            Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "identifiants invalides ; après plusieurs échecs, le compte est bloqué quelques minutes",
            ))
        }
    }
}

/// Limite les tentatives par adresse : connexion et toute vérification du mot de
/// passe actuel (une session volée ne doit pas permettre de le deviner).
fn rate_limit(state: &AppState, client: &ClientInfo) -> ApiResult<()> {
    if state.login_limiter.check(client.ip) {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "trop de tentatives, réessayez dans quelques minutes",
        ))
    }
}

/// Vérifie le mot de passe actuel du compte connecté, avec limitation des essais.
async fn confirm_password(state: &AppState, auth: &Auth, password: &str) -> ApiResult<()> {
    rate_limit(state, &auth.client)?;
    if accounts::check_password(&auth.user, password).await? {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong_password",
            "mot de passe incorrect",
        ))
    }
}

async fn logout(State(state): State<AppState>, auth: Auth) -> ApiResult<Response> {
    sessions::delete(&state.pool, auth.session.id).await?;
    audit::record(&state.pool, &auth.actor(), "auth.logout", None, json!({})).await?;
    let mut headers = HeaderMap::new();
    headers.insert(header::SET_COOKIE, clear_cookie(state.cookie_secure));
    Ok((StatusCode::NO_CONTENT, headers).into_response())
}

async fn me(auth: Auth) -> Json<MeResponse> {
    Json(MeResponse {
        user: UserView::from(&auth.user),
        csrf_token: auth.session.csrf_token,
    })
}

#[derive(Deserialize)]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<PasswordChange>,
) -> ApiResult<StatusCode> {
    confirm_password(&state, &auth, &req.current_password).await?;
    accounts::set_password(&state.pool, auth.user.id, req.new_password).await?;
    // Les autres appareils doivent se reconnecter.
    sessions::delete_for_user(&state.pool, auth.user.id, Some(auth.session.id)).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "auth.password_changed",
        None,
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct SessionView {
    #[serde(flatten)]
    session: sessions::Session,
    current: bool,
}

async fn list_sessions(
    State(state): State<AppState>,
    auth: Auth,
) -> ApiResult<Json<Vec<SessionView>>> {
    let list = sessions::list_for_user(&state.pool, auth.user.id, state.session_policy).await?;
    Ok(Json(
        list.into_iter()
            .map(|s| SessionView {
                current: s.id == auth.session.id,
                session: s,
            })
            .collect(),
    ))
}

async fn close_session(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    if !sessions::delete_owned(&state.pool, id, auth.user.id).await? {
        return Err(gedeon_core::Error::NotFound.into());
    }
    audit::record(
        &state.pool,
        &auth.actor(),
        "auth.session_closed",
        Some(&id.to_string()),
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PasswordConfirm {
    password: String,
}

#[derive(Deserialize)]
struct TotpDisable {
    password: String,
    /// Code actuel de l'application : une session et un mot de passe volés ne
    /// suffisent pas. Téléphone perdu : `gedeon user reset-totp`.
    #[serde(default)]
    code: String,
}

#[derive(Serialize)]
struct TotpSetupResponse {
    uri: String,
    secret: String,
    /// QR code SVG à afficher pour le scanner.
    qr_svg: String,
}

async fn totp_setup(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<PasswordConfirm>,
) -> ApiResult<Json<TotpSetupResponse>> {
    if auth.user.totp_secret.is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "conflict",
            "la double authentification est déjà active",
        ));
    }
    confirm_password(&state, &auth, &req.password).await?;
    let setup = accounts::begin_totp(
        &state.pool,
        &state.secrets,
        &auth.user,
        &state.instance_name,
    )
    .await?;
    let qr_svg = QrCode::new(setup.uri.as_bytes())
        .map_err(|e| ApiError::bad_request(format!("QR code : {e}")))?
        .render::<svg::Color<'_>>()
        .min_dimensions(200, 200)
        .build();
    Ok(Json(TotpSetupResponse {
        uri: setup.uri,
        secret: setup.secret,
        qr_svg,
    }))
}

#[derive(Deserialize)]
struct TotpCode {
    code: String,
}

async fn totp_confirm(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<TotpCode>,
) -> ApiResult<StatusCode> {
    if !accounts::confirm_totp(&state.pool, &state.secrets, auth.user.id, &req.code).await? {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_totp",
            "code incorrect",
        ));
    }
    sessions::delete_for_user(&state.pool, auth.user.id, Some(auth.session.id)).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "auth.totp_enabled",
        None,
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn totp_disable(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<TotpDisable>,
) -> ApiResult<StatusCode> {
    confirm_password(&state, &auth, &req.password).await?;
    if !accounts::check_totp(&state.pool, &state.secrets, &auth.user, &req.code).await? {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "invalid_totp",
            "code de double authentification incorrect",
        ));
    }
    accounts::disable_totp(&state.pool, auth.user.id).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "auth.totp_disabled",
        None,
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
