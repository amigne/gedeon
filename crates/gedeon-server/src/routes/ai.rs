//! Classification par l'IA (F-60) : réglages, test de connexion et consommation
//! (administrateurs) ; proposition de classement à la demande (éditeurs).

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use gedeon_core::ai::{self, Classified, Settings, SettingsInput, Trigger, UsageReport};
use gedeon_core::{Error, audit, documents};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Admin, Auth, Writer};
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/settings/ai", get(read_settings).put(save_settings))
        .route("/settings/ai/test", post(test))
        .route("/settings/ai/usage", get(usage))
        .route("/ai/status", get(status))
        .route("/documents/{id}/ai-suggest", post(suggest))
}

async fn read_settings(State(s): State<AppState>, _: Admin) -> ApiResult<Json<Settings>> {
    Ok(Json(ai::settings(&s.pool).await?))
}

async fn save_settings(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Json(input): Json<SettingsInput>,
) -> ApiResult<Json<Settings>> {
    let saved = ai::save(&s.pool, &s.secrets, &input).await?;
    // Jamais la clé : seulement le fait qu'elle a changé.
    audit::record(
        &s.pool,
        &auth.actor(),
        "ai.settings_updated",
        None,
        json!({
            "enabled": saved.enabled,
            "provider": saved.provider,
            "model": saved.model,
            "monthly_budget_cents": saved.monthly_budget_cents,
            "max_chars": saved.max_chars,
            "key_changed": input.api_key.is_some() || input.clear_key,
        }),
    )
    .await?;
    Ok(Json(saved))
}

#[derive(Serialize)]
struct TestResult {
    ok: bool,
}

async fn test(State(s): State<AppState>, Admin(auth): Admin) -> ApiResult<Json<TestResult>> {
    let result = s.ai.test(&s.pool).await;
    audit::record(
        &s.pool,
        &auth.actor(),
        "ai.test",
        None,
        json!({ "ok": result.is_ok() }),
    )
    .await?;
    result?;
    Ok(Json(TestResult { ok: true }))
}

async fn usage(State(s): State<AppState>, _: Admin) -> ApiResult<Json<UsageReport>> {
    Ok(Json(ai::usage(&s.pool).await?))
}

#[derive(Serialize)]
struct Status {
    enabled: bool,
    provider: &'static str,
    model: String,
}

/// État de la classification, pour la fiche (tous les comptes) : sans détail de coût.
async fn status(State(s): State<AppState>, _: Auth) -> ApiResult<Json<Status>> {
    let st = ai::settings(&s.pool).await?;
    Ok(Json(Status {
        enabled: st.enabled && st.has_key && st.provider.available(),
        provider: st.provider.label(),
        model: st.model,
    }))
}

#[derive(Serialize)]
struct Suggested {
    #[serde(flatten)]
    classified: Classified,
    /// Suggestions du document après fusion (règles d'abord, puis l'IA).
    suggestions: serde_json::Value,
}

/// « Proposer un classement par l'IA » : même proposition que l'automatique, à la
/// demande, y compris pour un document déjà proposé (la nouvelle remplace l'ancienne).
async fn suggest(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Suggested>> {
    if ai::manual_count(&s.pool, auth.user.id).await? >= ai::MANUAL_PER_HOUR {
        return Err(Error::RateLimited(format!(
            "{} propositions par heure au plus : réessayez plus tard",
            ai::MANUAL_PER_HOUR
        ))
        .into());
    }
    let classified =
        s.ai.classify(&s.pool, id, Trigger::Manual, &auth.actor())
            .await?;
    let doc = documents::get(&s.pool, id).await?;
    Ok(Json(Suggested {
        classified,
        suggestions: doc.suggestions,
    }))
}
