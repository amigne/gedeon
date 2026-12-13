//! Sauvegardes : état, archives présentes et lancement manuel (administrateurs).

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use gedeon_core::audit;
use gedeon_core::backup::{self, ArchiveInfo, State as BackupState};
use serde::Serialize;
use serde_json::json;

use crate::app::AppState;
use crate::auth::Auth;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/backups", get(overview))
        .route("/backups/run", post(run))
}

#[derive(Serialize)]
struct Overview {
    /// Au moins une clé publique age est configurée.
    configured: bool,
    /// Nombre de destinataires (les clés publiques ne sont pas renvoyées).
    recipients: usize,
    /// Heure quotidienne (« HH:MM »), absente si non planifiée.
    schedule: Option<String>,
    dir: String,
    keep_daily: u32,
    keep_weekly: u32,
    keep_monthly: u32,
    state: BackupState,
    archives: Vec<ArchiveInfo>,
    /// Le dossier des sauvegardes n'est pas lisible par le serveur web.
    archives_unavailable: bool,
}

async fn overview(State(s): State<AppState>, auth: Auth) -> ApiResult<Json<Overview>> {
    auth.require_admin()?;
    let cfg = &s.backup;
    let (archives, unavailable) = match backup::list(&cfg.dir).await {
        Ok(a) => (a, false),
        Err(e) => {
            tracing::warn!(erreur = %e, "lecture du dossier des sauvegardes");
            (Vec::new(), true)
        }
    };
    Ok(Json(Overview {
        configured: !cfg.recipients.is_empty(),
        recipients: cfg.recipients.len(),
        schedule: cfg.schedule()?.map(|t| t.format("%H:%M").to_string()),
        dir: cfg.dir.display().to_string(),
        keep_daily: cfg.keep_daily,
        keep_weekly: cfg.keep_weekly,
        keep_monthly: cfg.keep_monthly,
        state: backup::state(&s.pool).await?,
        archives,
        archives_unavailable: unavailable,
    }))
}

async fn run(State(s): State<AppState>, auth: Auth) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    if s.backup.recipients.is_empty() {
        return Err(gedeon_core::Error::Validation(
            "aucune clé publique age configurée (backup.recipients)".into(),
        )
        .into());
    }
    backup::request_run(&s.pool).await?;
    audit::record(&s.pool, &auth.actor(), "backup.requested", None, json!({})).await?;
    Ok(StatusCode::ACCEPTED)
}
