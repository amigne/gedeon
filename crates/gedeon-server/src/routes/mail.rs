//! E-mail : réglages SMTP et e-mail de test (administrateurs), envoi de documents
//! (F-42, tous les rôles : le lecteur peut envoyer ce qu'il peut consulter).

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use gedeon_core::archive::{self, Version};
use gedeon_core::mail::{self, OutAttachment, Outgoing, Settings, SettingsInput};
use gedeon_core::{Error, audit, folders};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Admin, Auth};
use crate::error::ApiResult;

/// Documents au plus par envoi.
pub const MAX_DOCUMENTS: usize = 50;
/// Envois au plus par compte et par heure (réussis ou non).
pub const MAX_SENDS_PER_HOUR: i64 = 20;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/settings/smtp", get(read_settings).put(save_settings))
        .route("/settings/smtp/test", post(test))
        .route("/email", post(send_documents))
}

async fn read_settings(State(s): State<AppState>, _: Admin) -> ApiResult<Json<Settings>> {
    Ok(Json(mail::settings(&s.pool).await?))
}

async fn save_settings(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Json(input): Json<SettingsInput>,
) -> ApiResult<Json<Settings>> {
    let saved = mail::save(&s.pool, &s.secrets, &input).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "smtp.updated",
        None,
        json!({
            "host": saved.host,
            "port": saved.port,
            "tls": saved.tls,
            "password_changed": input.password.is_some() && !saved.username.is_empty(),
        }),
    )
    .await?;
    Ok(Json(saved))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestRequest {
    /// Destinataire ; à défaut, l'adresse du compte de l'administrateur.
    #[serde(default)]
    to: Option<String>,
}

#[derive(Serialize)]
struct Sent {
    recipients: Vec<String>,
}

async fn test(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Json(req): Json<TestRequest>,
) -> ApiResult<Json<Sent>> {
    let raw = req
        .to
        .filter(|t| !t.trim().is_empty())
        .or_else(|| auth.user.email.clone())
        .ok_or_else(|| {
            Error::Validation(
                "indiquez un destinataire (votre compte n'a pas d'adresse e-mail)".into(),
            )
        })?;
    let to = mail::parse_address(&raw)?;
    let result = s
        .mailer
        .send(
            &s.pool,
            Outgoing {
                to: vec![to.clone()],
                reply_to: None,
                subject: format!("[{}] E-mail de test", s.instance_name),
                text: format!(
                    "Ce message confirme que {} peut envoyer des e-mails.\n\n\
                     Demandé par {}.\n",
                    s.instance_name, auth.user.username
                ),
                attachments: Vec::new(),
            },
        )
        .await;
    audit::record(
        &s.pool,
        &auth.actor(),
        "smtp.test",
        None,
        json!({ "to": to.to_string(), "ok": result.is_ok() }),
    )
    .await?;
    result?;
    Ok(Json(Sent {
        recipients: vec![to.to_string()],
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendRequest {
    /// Documents choisis (liste ou fiche) ; exclusif avec `folder_id`.
    #[serde(default)]
    document_ids: Vec<Uuid>,
    #[serde(default)]
    folder_id: Option<Uuid>,
    to: Vec<String>,
    subject: String,
    #[serde(default)]
    message: String,
    /// `original` (par défaut) ou `ocr`.
    #[serde(default)]
    version: Option<String>,
}

#[derive(Serialize)]
struct SendReport {
    recipients: Vec<String>,
    documents: usize,
    files: usize,
    bytes: u64,
}

/// `POST /email` : envoie des documents en pièces jointes.
async fn send_documents(
    State(s): State<AppState>,
    auth: Auth,
    Json(req): Json<SendRequest>,
) -> ApiResult<Json<SendReport>> {
    // Limitation de débit avant tout travail : un envoi à la fois par compte
    // (le compteur ne voit que les envois terminés), deux en tout.
    let _busy = s.busy.acquire("email", auth.user.id)?;
    let _slot = s.mail_slots.clone().try_acquire_owned().map_err(|_| {
        Error::RateLimited("d'autres envois sont en cours : réessayez dans un instant".into())
    })?;
    let recent = mail::recent_sends(&s.pool, auth.user.id, chrono::Duration::hours(1)).await?;
    if recent >= MAX_SENDS_PER_HOUR {
        return Err(Error::RateLimited(format!(
            "{MAX_SENDS_PER_HOUR} envois par heure au plus : réessayez plus tard"
        ))
        .into());
    }
    if !s.mailer.configured(&s.pool).await? {
        return Err(Error::Validation(
            "l'envoi d'e-mails n'est pas configuré (Paramètres, rubrique E-mail)".into(),
        )
        .into());
    }
    let version = match req.version.as_deref() {
        None | Some("original") => Version::Original,
        Some("ocr") => Version::Ocr,
        Some(_) => return Err(Error::Validation("version : original ou ocr".into()).into()),
    };
    let to = mail::parse_recipients(&req.to)?;
    let subject = mail::check_subject(&req.subject)?;
    mail::check_text(&req.message)?;
    let ids = match (req.folder_id, req.document_ids.is_empty()) {
        (Some(folder), true) => {
            folders::get(&s.pool, folder).await?;
            let ids = folders::document_ids(&s.pool, folder).await?;
            if ids.is_empty() {
                return Err(Error::Validation("le dossier est vide".into()).into());
            }
            ids
        }
        (None, false) => req.document_ids.clone(),
        (Some(_), false) => {
            return Err(
                Error::Validation("documents ou dossier, pas les deux à la fois".into()).into(),
            );
        }
        (None, true) => return Err(Error::Validation("aucun document sélectionné".into()).into()),
    };
    let mut unique = Vec::new();
    for id in ids {
        if unique.contains(&id) {
            continue;
        }
        if unique.len() == MAX_DOCUMENTS {
            return Err(
                Error::Validation(format!("{MAX_DOCUMENTS} documents au plus par envoi")).into(),
            );
        }
        unique.push(id);
    }
    let trashed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM documents WHERE id = ANY($1) AND deleted_at IS NOT NULL",
    )
    .bind(&unique)
    .fetch_one(&s.pool)
    .await
    .map_err(Error::from)?;
    if trashed > 0 {
        return Err(
            Error::Validation("un document de la sélection est dans la corbeille".into()).into(),
        );
    }
    let max_bytes = s.mailer.max_total_bytes(&s.pool).await?;
    let files = archive::select(&s.pool, &s.storage, &unique, version, max_bytes).await?;
    let total: u64 = files.iter().map(|f| f.size).sum();
    let mut attachments = Vec::with_capacity(files.len());
    for f in &files {
        attachments.push(OutAttachment {
            name: f.name.clone(),
            mime: f.mime.clone(),
            data: tokio::fs::read(&f.path).await.map_err(Error::from)?,
        });
    }
    let mut text = req.message.trim_end().to_owned();
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(&format!(
        "-- \nEnvoyé par {} avec {}.\n",
        auth.user.display_name, s.instance_name
    ));
    let reply_to = auth
        .user
        .email
        .as_deref()
        .and_then(|e| mail::parse_address(e).ok());
    let recipients: Vec<String> = to.iter().map(ToString::to_string).collect();
    let details = json!({
        "to": recipients,
        "documents": unique,
        "files": files.len(),
        "bytes": total,
        "version": if version == Version::Ocr { "ocr" } else { "original" },
    });
    let target = req.folder_id.map(|f| f.to_string());
    let result = s
        .mailer
        .send(
            &s.pool,
            Outgoing {
                to,
                reply_to,
                subject,
                text,
                attachments,
            },
        )
        .await;
    match result {
        Ok(()) => {
            // Le message est parti : un échec du journal ne doit pas faire croire
            // à un échec de l'envoi (l'utilisateur renverrait le message).
            if let Err(e) = audit::record(
                &s.pool,
                &auth.actor(),
                "documents.email",
                target.as_deref(),
                details,
            )
            .await
            {
                tracing::error!(erreur = %e, "envoi par e-mail réussi mais non journalisé");
            }
            Ok(Json(SendReport {
                recipients,
                documents: unique.len(),
                files: files.len(),
                bytes: total,
            }))
        }
        Err(e) => {
            // Un message refusé avant tout contact avec le serveur (objet invalide…)
            // n'est pas un envoi : seul l'échec SMTP est journalisé et compté.
            if matches!(e, Error::Mail(_)) {
                let mut details = details;
                details["error"] = json!(e.to_string());
                audit::record(
                    &s.pool,
                    &auth.actor(),
                    "documents.email_failed",
                    target.as_deref(),
                    details,
                )
                .await?;
            }
            Err(e.into())
        }
    }
}
