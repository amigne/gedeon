//! IA : classification (F-60), relecture des pages (F-63), reprise du fonds migré
//! (F-62). Réglages, test de connexion, consommation et reprise : administrateurs ;
//! proposition et relecture à la demande : éditeurs.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use gedeon_core::ai::backfill::{self, Backfill, Filters};
use gedeon_core::ai::reread::{self, PageInfo, PageRef, Reread};
use gedeon_core::ai::{self, Classified, Settings, SettingsInput, Trigger, UsageReport};
use gedeon_core::{Error, audit, documents};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Admin, Auth, Writer};
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/settings/ai", get(read_settings).put(save_settings))
        .route(
            "/settings/classification",
            get(read_classification).put(save_classification),
        )
        .route("/settings/classification/stats", get(classification_stats))
        .route("/settings/title", get(read_title).put(save_title))
        .route("/settings/title/apply", post(apply_title))
        .route(
            "/settings/classification/resume",
            post(classification_resume),
        )
        .route("/settings/ai/test", post(test))
        .route("/settings/ai/usage", get(usage))
        .route("/settings/ai/usage/reset", post(reset_usage))
        .route("/ai/status", get(status))
        .route("/documents/{id}/ai-suggest", post(suggest))
        .route(
            "/documents/{id}/reread",
            get(reread_state).post(reread_request),
        )
        .route("/documents/{id}/reread/preview", post(reread_preview))
        .route("/documents/{id}/reread/revert", post(reread_revert))
        .route("/documents/{id}/reread/{rid}/apply", post(reread_apply))
        .route("/documents/{id}/reread/{rid}/discard", post(reread_discard))
        .route("/ai/backfill", get(backfill_state).post(backfill_start))
        .route("/ai/backfill/preview", post(backfill_preview))
        .route("/ai/backfill/cancel", post(backfill_cancel))
        .route("/ai/backfill/resume", post(backfill_resume))
}

/// Réglages du classement (F-64) : auto-confirmation, seuil et écart.
async fn read_classification(
    State(s): State<AppState>,
    _: Admin,
) -> ApiResult<Json<gedeon_core::candidates::Settings>> {
    Ok(Json(gedeon_core::candidates::settings(&s.pool).await?))
}

async fn save_classification(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Json(input): Json<gedeon_core::candidates::SettingsInput>,
) -> ApiResult<Json<gedeon_core::candidates::Settings>> {
    Ok(Json(
        gedeon_core::candidates::save_settings(&s.pool, &input, &auth.actor()).await?,
    ))
}

/// Titre automatique d'après un modèle (issue #91).
async fn read_title(
    State(s): State<AppState>,
    _: Admin,
) -> ApiResult<Json<gedeon_core::titles::View>> {
    Ok(Json(gedeon_core::titles::view(&s.pool).await?))
}

async fn save_title(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Json(input): Json<gedeon_core::titles::Settings>,
) -> ApiResult<Json<gedeon_core::titles::View>> {
    Ok(Json(
        gedeon_core::titles::save_settings(&s.pool, &input, &auth.actor()).await?,
    ))
}

/// Applique le modèle aux documents existants dont le titre est par défaut ou
/// généré (en tâche de fond).
async fn apply_title(
    State(s): State<AppState>,
    Admin(auth): Admin,
) -> ApiResult<Json<serde_json::Value>> {
    let queued = gedeon_core::titles::apply_all(&s.pool, &auth.actor()).await?;
    Ok(Json(json!({ "queued": queued })))
}

/// Échantillon « à contrôler » : taux d'erreur, palier, garde-fou.
async fn classification_stats(
    State(s): State<AppState>,
    _: Admin,
) -> ApiResult<Json<gedeon_core::sampling::Stats>> {
    Ok(Json(gedeon_core::sampling::stats(&s.pool).await?))
}

/// Reprise manuelle de l'auto-confirmation suspendue par le garde-fou.
async fn classification_resume(
    State(s): State<AppState>,
    Admin(auth): Admin,
) -> ApiResult<Json<gedeon_core::candidates::Settings>> {
    gedeon_core::sampling::resume(&s.pool, &auth.actor()).await?;
    Ok(Json(gedeon_core::candidates::settings(&s.pool).await?))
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
            "reread_enabled": saved.reread_enabled,
            "backfill_enabled": saved.backfill_enabled,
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

/// Remise à zéro du compteur du mois (la dépense réelle reste dans l'historique).
async fn reset_usage(
    State(s): State<AppState>,
    Admin(auth): Admin,
) -> ApiResult<Json<UsageReport>> {
    ai::reset_month(&s.pool, &auth.actor()).await?;
    Ok(Json(ai::usage(&s.pool).await?))
}

async fn usage(State(s): State<AppState>, _: Admin) -> ApiResult<Json<UsageReport>> {
    Ok(Json(ai::usage(&s.pool).await?))
}

#[derive(Serialize)]
struct Status {
    enabled: bool,
    /// Relecture des pages (F-63) proposée sur la fiche.
    reread: bool,
    provider: &'static str,
    model: String,
}

/// État de la classification, pour la fiche (tous les comptes) : sans détail de coût.
async fn status(State(s): State<AppState>, _: Auth) -> ApiResult<Json<Status>> {
    let st = ai::settings(&s.pool).await?;
    let usable = st.has_key && st.provider.available();
    Ok(Json(Status {
        enabled: st.enabled && usable,
        reread: st.reread_enabled && usable,
        provider: st.provider.label(),
        model: st.model,
    }))
}

#[derive(Serialize)]
struct Suggested {
    #[serde(flatten)]
    classified: Classified,
    /// Document après la proposition : candidats de l'IA, valeur retenue et état
    /// recalculés (F-64).
    document: documents::Detail,
}

/// « Proposer un classement par l'IA » : même proposition que l'automatique, à la
/// demande, y compris pour un document déjà proposé (la nouvelle remplace l'ancienne).
async fn suggest(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Suggested>> {
    // Une proposition à la fois par compte : le compteur ne voit que les appels
    // terminés, inscrits au journal.
    let _busy = s.busy.acquire("ai", auth.user.id)?;
    // Un document classé ou en cours de traitement ne montrerait pas la proposition :
    // l'appel serait payé pour rien.
    let doc = documents::get(&s.pool, id).await?;
    if doc.summary.status == documents::Status::Confirmed {
        return Err(Error::Validation(
            "le document est confirmé : renvoyez-le à classer pour demander une proposition".into(),
        )
        .into());
    }
    if doc.summary.processing_pending {
        return Err(Error::Validation(
            "le document est en cours de traitement : réessayez quand il sera terminé".into(),
        )
        .into());
    }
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
    gedeon_core::candidates::recompute(&s.pool, &s.storage, id).await?;
    Ok(Json(Suggested {
        classified,
        document: documents::get(&s.pool, id).await?,
    }))
}

// --- Relecture des pages (F-63) ---------------------------------------------------

#[derive(Serialize)]
struct RereadState {
    pages: Vec<PageInfo>,
    latest: Option<Reread>,
    max_pages: usize,
}

async fn reread_state(
    State(s): State<AppState>,
    _: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RereadState>> {
    documents::get(&s.pool, id).await?;
    Ok(Json(RereadState {
        pages: reread::pages(&s.pool, id).await?,
        latest: reread::latest(&s.pool, id).await?,
        max_pages: reread::MAX_PAGES,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PagesInput {
    pages: Vec<PageRef>,
}

async fn reread_preview(
    State(s): State<AppState>,
    Writer(_): Writer,
    Path(id): Path<Uuid>,
    Json(input): Json<PagesInput>,
) -> ApiResult<Json<reread::Preview>> {
    let _slot = s
        .render_slots
        .acquire()
        .await
        .map_err(|_| Error::NotFound)?;
    Ok(Json(
        s.ai.reread_preview(&s.pool, &s.storage, &s.tools, id, &input.pages)
            .await?,
    ))
}

#[derive(Serialize)]
struct Requested {
    id: Uuid,
}

async fn reread_request(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
    Json(input): Json<PagesInput>,
) -> ApiResult<(axum::http::StatusCode, Json<Requested>)> {
    let _busy = s.busy.acquire("ai.reread", auth.user.id)?;
    if reread::requested_count(&s.pool, auth.user.id).await? >= reread::PER_HOUR {
        return Err(Error::RateLimited(format!(
            "{} relectures par heure au plus : réessayez plus tard",
            reread::PER_HOUR
        ))
        .into());
    }
    let rid =
        s.ai.reread_request(&s.pool, id, &input.pages, &auth.actor())
            .await?;
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(Requested { id: rid }),
    ))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ApplyInput {
    /// Numéros des pages à appliquer ; absent : toutes.
    #[serde(default)]
    pages: Option<Vec<u32>>,
}

#[derive(Serialize)]
struct Applied {
    pages: Vec<u32>,
}

async fn reread_apply(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path((id, rid)): Path<(Uuid, Uuid)>,
    Json(input): Json<ApplyInput>,
) -> ApiResult<Json<Applied>> {
    let pages = reread::apply(
        &s.pool,
        &s.storage,
        id,
        rid,
        input.pages.as_deref(),
        &auth.actor(),
    )
    .await?;
    Ok(Json(Applied { pages }))
}

async fn reread_discard(
    State(s): State<AppState>,
    Writer(_): Writer,
    Path((id, rid)): Path<(Uuid, Uuid)>,
) -> ApiResult<axum::http::StatusCode> {
    reread::discard(&s.pool, id, rid).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

async fn reread_revert(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<axum::http::StatusCode> {
    documents::get(&s.pool, id).await?;
    reread::revert(&s.pool, &s.storage, id, &auth.actor()).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

// --- Reprise du fonds migré (F-62) -------------------------------------------------

async fn backfill_state(State(s): State<AppState>, _: Admin) -> ApiResult<Json<Option<Backfill>>> {
    Ok(Json(backfill::current(&s.pool).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FiltersInput {
    #[serde(default)]
    filters: Filters,
}

async fn backfill_preview(
    State(s): State<AppState>,
    _: Admin,
    Json(input): Json<FiltersInput>,
) -> ApiResult<Json<backfill::Preview>> {
    Ok(Json(backfill::preview(&s.pool, &input.filters).await?))
}

async fn backfill_start(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Json(input): Json<FiltersInput>,
) -> ApiResult<(axum::http::StatusCode, Json<Requested>)> {
    let id = backfill::start(&s.pool, &input.filters, &auth.actor()).await?;
    Ok((axum::http::StatusCode::ACCEPTED, Json(Requested { id })))
}

async fn backfill_cancel(
    State(s): State<AppState>,
    Admin(auth): Admin,
) -> ApiResult<axum::http::StatusCode> {
    backfill::cancel(&s.pool, &auth.actor()).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

async fn backfill_resume(
    State(s): State<AppState>,
    Admin(auth): Admin,
) -> ApiResult<axum::http::StatusCode> {
    backfill::resume(&s.pool, &auth.actor()).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}
