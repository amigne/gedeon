//! Connexion, déconnexion, compte courant, mot de passe, sessions et 2FA.

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use gedeon_core::accounts::{self, Language, Login, UserView};
use gedeon_core::audit::{self, Actor};
use gedeon_core::sessions;
use qrcode::QrCode;
use qrcode::render::svg;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{
    Auth, ClientInfo, clear_cookie, cookie_name, device_cookie, device_cookie_name, read_cookie,
    session_cookie,
};
use crate::error::{ApiError, ApiResult};

/// Largest login request: a name, a password and a code.
const LOGIN_MAX_BYTES: usize = 16 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/login",
            post(login).layer(DefaultBodyLimit::max(LOGIN_MAX_BYTES)),
        )
        .route("/logout", post(logout))
        .route("/me", get(me))
        .route("/language", put(set_language))
        .route("/deadline-period", put(set_deadline_period))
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
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> ApiResult<Response> {
    let attempted: String = req.username.trim().chars().take(64).collect();
    let device = read_cookie(&headers, device_cookie_name(state.cookie_secure));
    // Appareil déjà connecté avec succès au compte visé : dispensé de la limitation
    // par adresse, qu'un autre appareil du même réseau pourrait épuiser (issue #59).
    // Il garde son propre compteur d'échecs et son verrou.
    let known = accounts::is_known_device(&state.pool, &req.username, device).await?;
    if !known {
        rate_limit(&state, &client)?;
    }
    let outcome = accounts::authenticate(
        &state.pool,
        &state.secrets,
        &req.username,
        &req.password,
        req.totp.as_deref(),
        accounts::LoginContext {
            device,
            ip: client.ip,
        },
    )
    .await?;

    if !known && matches!(outcome, Login::Success(_) | Login::TotpRequired) {
        // Mot de passe juste : la tentative n'est pas un échec.
        state.login_limiter.forgive(client.ip);
    }
    match outcome {
        Login::Success(user) => {
            // Reconnexion depuis ce navigateur : l'ancienne session est fermée.
            if let Some(old) = read_cookie(&headers, cookie_name(state.cookie_secure)) {
                sessions::delete_by_token(&state.pool, old).await?;
            }
            let opened = sessions::create(
                &state.pool,
                &user,
                client.ip,
                client.user_agent.as_deref(),
                state.session_policy,
            )
            .await?;
            // Mot de passe changé pendant la connexion : celui-ci ne vaut plus.
            let Some((token, session)) = opened else {
                return login_failed(&state, &client, &attempted).await;
            };
            let device_token = accounts::remember_device(&state.pool, user.id, device).await?;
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
            let mut headers = HeaderMap::new();
            headers.append(
                header::SET_COOKIE,
                session_cookie(state.cookie_secure, &token, max_age),
            );
            headers.append(
                header::SET_COOKIE,
                device_cookie(state.cookie_secure, &device_token),
            );
            Ok((headers, Json(body)).into_response())
        }
        Login::TotpRequired => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "totp_required",
            "code de double authentification requis",
        )),
        Login::Failed => login_failed(&state, &client, &attempted).await,
    }
}

async fn login_failed(
    state: &AppState,
    client: &ClientInfo,
    attempted: &str,
) -> ApiResult<Response> {
    let actor = Actor {
        ip: client.ip,
        ..Actor::default()
    };
    audit::record(
        &state.pool,
        &actor,
        "auth.login_failed",
        Some(attempted),
        json!({}),
    )
    .await?;
    Err(ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "identifiants invalides ; après plusieurs échecs, le compte est bloqué quelques minutes",
    ))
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
/// Après [`sessions::MAX_PASSWORD_FAILURES`] mots de passe faux, la session est
/// fermée : une session volée ne permet pas de chercher le mot de passe en
/// changeant d'adresse (issue #69).
async fn confirm_password(state: &AppState, auth: &Auth, password: &str) -> ApiResult<()> {
    rate_limit(state, &auth.client)?;
    if accounts::check_password(&auth.user, password).await? {
        state.login_limiter.forgive(auth.client.ip);
        return Ok(());
    }
    Err(secret_failure(state, auth, "wrong_password", "mot de passe incorrect").await?)
}

/// Compte un secret faux (mot de passe actuel, code de double authentification) pour la
/// session et la ferme au [`sessions::MAX_PASSWORD_FAILURES`]e ; retourne l'erreur à
/// renvoyer.
async fn secret_failure(
    state: &AppState,
    auth: &Auth,
    code: &'static str,
    message: &'static str,
) -> ApiResult<ApiError> {
    if sessions::password_failure(&state.pool, auth.session.id).await? {
        audit::record(
            &state.pool,
            &auth.actor(),
            "auth.session_closed_password_failures",
            None,
            json!({ "failures": sessions::MAX_PASSWORD_FAILURES }),
        )
        .await?;
        return Ok(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "trop de mots de passe ou de codes incorrects : la session est fermée, reconnectez-vous",
        ));
    }
    Ok(ApiError::new(StatusCode::FORBIDDEN, code, message))
}

async fn logout(State(state): State<AppState>, auth: Auth) -> ApiResult<Response> {
    sessions::delete(&state.pool, auth.session.id).await?;
    audit::record(&state.pool, &auth.actor(), "auth.logout", None, json!({})).await?;
    let mut headers = HeaderMap::new();
    headers.insert(header::SET_COOKIE, clear_cookie(state.cookie_secure));
    Ok((StatusCode::NO_CONTENT, headers).into_response())
}

/// Renouvelle le jeton de la session courante après un changement de ses
/// conditions d'accès (mot de passe, double authentification). Le navigateur
/// recharge ensuite `/auth/me` pour obtenir le nouveau jeton CSRF.
async fn renew_session(state: &AppState, auth: &Auth) -> ApiResult<Response> {
    let token = sessions::rotate(&state.pool, auth.session.id).await?;
    let max_age = (auth.session.expires_at - chrono::Utc::now())
        .num_seconds()
        .max(0);
    Ok((
        StatusCode::NO_CONTENT,
        [(
            header::SET_COOKIE,
            session_cookie(state.cookie_secure, &token, max_age),
        )],
    )
        .into_response())
}

async fn me(auth: Auth) -> Json<MeResponse> {
    Json(MeResponse {
        user: UserView::from(&auth.user),
        csrf_token: auth.session.csrf_token,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LanguageChange {
    /// `null` : langue du navigateur. Champ obligatoire (d'où `deserialize_with`).
    #[serde(deserialize_with = "Option::deserialize")]
    language: Option<Language>,
}

async fn set_language(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<LanguageChange>,
) -> ApiResult<StatusCode> {
    accounts::set_language(&state.pool, auth.user.id, req.language).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeadlinePeriod {
    days: i16,
}

/// Period of the upcoming deadlines on the home page: each account, readers included, sets its
/// own.
async fn set_deadline_period(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<DeadlinePeriod>,
) -> ApiResult<StatusCode> {
    accounts::set_deadline_days(&state.pool, auth.user.id, req.days).await?;
    Ok(StatusCode::NO_CONTENT)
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
) -> ApiResult<Response> {
    confirm_password(&state, &auth, &req.current_password).await?;
    // Les autres appareils doivent se reconnecter.
    let keep = Some(auth.session.id);
    accounts::set_password(&state.pool, auth.user.id, req.new_password, keep).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "auth.password_changed",
        None,
        json!({}),
    )
    .await?;
    renew_session(&state, &auth).await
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
) -> ApiResult<Response> {
    // Une session volée ne doit pas permettre d'essayer tous les codes.
    rate_limit(&state, &auth.client)?;
    if !accounts::confirm_totp(&state.pool, &state.secrets, auth.user.id, &req.code).await? {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_totp",
            "code incorrect",
        ));
    }
    state.login_limiter.forgive(auth.client.ip);
    sessions::delete_for_user(&state.pool, auth.user.id, Some(auth.session.id)).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "auth.totp_enabled",
        None,
        json!({}),
    )
    .await?;
    renew_session(&state, &auth).await
}

async fn totp_disable(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<TotpDisable>,
) -> ApiResult<Response> {
    // Le mot de passe seul ne rend pas l'essai au limiteur : un code faux compte autant
    // qu'un mot de passe faux (issue #141).
    rate_limit(&state, &auth.client)?;
    if !accounts::check_password(&auth.user, &req.password).await? {
        return Err(
            secret_failure(&state, &auth, "wrong_password", "mot de passe incorrect").await?,
        );
    }
    if !accounts::check_totp(&state.pool, &state.secrets, &auth.user, &req.code).await? {
        audit::record(
            &state.pool,
            &auth.actor(),
            "auth.totp_disable_failed",
            None,
            json!({}),
        )
        .await?;
        return Err(secret_failure(
            &state,
            &auth,
            "invalid_totp",
            "code de double authentification incorrect",
        )
        .await?);
    }
    state.login_limiter.forgive(auth.client.ip);
    accounts::disable_totp(&state.pool, auth.user.id).await?;
    audit::record(
        &state.pool,
        &auth.actor(),
        "auth.totp_disabled",
        None,
        json!({}),
    )
    .await?;
    renew_session(&state, &auth).await
}
