//! File de tâches dans PostgreSQL, traitée par `gedeon worker`.
//!
//! Une tâche est réservée avec `FOR UPDATE SKIP LOCKED` : plusieurs workers
//! peuvent tourner sans se marcher dessus. Une tâche dont le worker a disparu
//! (arrêt brutal) est remise en file après un délai.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgExecutor, PgPool};
use uuid::Uuid;

use crate::{Error, Result};

/// Traitement complet d'un document : texte, OCR, vignettes, extraction, suggestions.
pub const PROCESS_DOCUMENT: &str = "process_document";
/// Proposition de classement par l'IA (F-60), après le traitement.
pub const AI_CLASSIFY: &str = "ai_classify";
/// Relecture de pages par l'IA (F-63), demandée sur la fiche.
pub const AI_REREAD: &str = "ai_reread";
/// Recalcul de la valeur retenue et de l'état d'un document (F-64), après un
/// changement des réglages ou du catalogue.
pub const RECOMPUTE: &str = "recompute";
/// Réapplication des règles de Gedeon à un document non confirmé (F-13), lancée par
/// un administrateur.
pub const REAPPLY_RULES: &str = "reapply_rules";
/// Réécriture du `metadata.json` d'un document (après une migration de la base).
pub const SYNC_METADATA: &str = "sync_metadata";
/// Titre d'après le modèle (issue #91), demandé pour les documents existants.
pub const GENERATE_TITLE: &str = "generate_title";

/// Priorités (plus petit = plus urgent).
pub const PRIORITY_INTERACTIVE: i16 = 10;
/// Suite d'un document déjà commencé (proposition de l'IA, réévaluation) : passe avant
/// le traitement de masse en arrière-plan, pour terminer les documents commencés avant
/// d'en commencer d'autres (issue #90).
pub const PRIORITY_FOLLOW_UP: i16 = 50;
pub const PRIORITY_BACKGROUND: i16 = 100;

/// Priorité de la suite d'une tâche : celle de la tâche, au plus `PRIORITY_FOLLOW_UP`.
/// Un document interactif reste interactif jusqu'au bout.
pub fn follow_up(priority: i16) -> i16 {
    priority.min(PRIORITY_FOLLOW_UP)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize)]
#[sqlx(type_name = "job_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub document_id: Option<Uuid>,
    pub priority: i16,
    pub status: JobStatus,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_after: DateTime<Utc>,
    pub locked_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// Met une tâche en file (sans doublon : une tâche déjà en attente est conservée,
/// avec la priorité la plus haute des deux).
pub async fn enqueue<'e>(
    db: impl PgExecutor<'e>,
    kind: &str,
    document_id: Uuid,
    priority: i16,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO jobs (kind, document_id, priority) VALUES ($1, $2, $3)
         ON CONFLICT (kind, document_id) WHERE status = 'queued'
         DO UPDATE SET priority = LEAST(jobs.priority, EXCLUDED.priority)",
    )
    .bind(kind)
    .bind(document_id)
    .bind(priority)
    .execute(db)
    .await?;
    Ok(())
}

/// Met la même tâche en file pour plusieurs documents (ceux qui existent encore).
pub async fn enqueue_all(
    pool: &PgPool,
    kind: &str,
    document_ids: &[Uuid],
    priority: i16,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO jobs (kind, document_id, priority)
         SELECT $1, d.id, $3 FROM documents d WHERE d.id = ANY($2)
         ON CONFLICT (kind, document_id) WHERE status = 'queued'
         DO UPDATE SET priority = LEAST(jobs.priority, EXCLUDED.priority)",
    )
    .bind(kind)
    .bind(document_ids)
    .bind(priority)
    .execute(pool)
    .await?;
    Ok(())
}

/// Réserve la prochaine tâche prête.
pub async fn claim(pool: &PgPool) -> Result<Option<Job>> {
    Ok(sqlx::query_as::<_, Job>(
        "UPDATE jobs SET status = 'running', locked_at = now(), attempts = attempts + 1
         WHERE id = (
             SELECT id FROM jobs
             WHERE status = 'queued' AND run_after <= now()
             ORDER BY priority, run_after, id
             LIMIT 1 FOR UPDATE SKIP LOCKED
         )
         RETURNING *",
    )
    .fetch_optional(pool)
    .await?)
}

/// Une tâche attend-elle ? (La vectorisation, moins urgente, lui cède la place.)
pub async fn ready(pool: &PgPool) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM jobs WHERE status = 'queued' AND run_after <= now())",
    )
    .fetch_one(pool)
    .await?)
}

pub async fn complete(pool: &PgPool, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET status = 'done', locked_at = NULL, last_error = NULL, finished_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Échec : nouvel essai différé (1, 4, 9… minutes) ou abandon après `max_attempts`.
pub async fn fail(pool: &PgPool, job: &Job, error: &str) -> Result<()> {
    let error: String = error.chars().take(2000).collect();
    if job.attempts >= job.max_attempts {
        sqlx::query(
            "UPDATE jobs SET status = 'failed', locked_at = NULL, last_error = $2, finished_at = now()
             WHERE id = $1",
        )
        .bind(job.id)
        .bind(&error)
        .execute(pool)
        .await?;
    } else {
        let delay = Duration::minutes(i64::from(job.attempts).pow(2));
        // Si une autre tâche identique a été mise en file entre-temps, celle-ci devient inutile.
        let requeued = sqlx::query(
            "UPDATE jobs SET status = 'queued', locked_at = NULL, last_error = $2, run_after = $3
             WHERE id = $1 AND NOT EXISTS (
                 SELECT 1 FROM jobs j WHERE j.kind = $4 AND j.document_id IS NOT DISTINCT FROM $5
                   AND j.status = 'queued')",
        )
        .bind(job.id)
        .bind(&error)
        .bind(Utc::now() + delay)
        .bind(&job.kind)
        .bind(job.document_id)
        .execute(pool)
        .await?
        .rows_affected();
        if requeued == 0 {
            complete(pool, job.id).await?;
        }
    }
    Ok(())
}

/// Remet en file les tâches réservées depuis trop longtemps (worker arrêté brutalement).
pub async fn requeue_stale(pool: &PgPool, older_than: Duration) -> Result<u64> {
    let stale: Vec<Job> =
        sqlx::query_as("SELECT * FROM jobs WHERE status = 'running' AND locked_at < $1")
            .bind(Utc::now() - older_than)
            .fetch_all(pool)
            .await?;
    for job in &stale {
        fail(
            pool,
            job,
            "tâche interrompue (worker arrêté ou délai dépassé)",
        )
        .await?;
    }
    Ok(stale.len() as u64)
}

/// Supprime l'historique des tâches terminées depuis plus de `days` jours.
pub async fn purge_finished(pool: &PgPool, days: i64) -> Result<u64> {
    Ok(
        sqlx::query("DELETE FROM jobs WHERE status = 'done' AND finished_at < $1")
            .bind(Utc::now() - Duration::days(days))
            .execute(pool)
            .await?
            .rows_affected(),
    )
}

#[derive(Debug, Default, Serialize)]
pub struct Stats {
    pub queued: i64,
    pub running: i64,
    pub failed: i64,
}

pub async fn stats(pool: &PgPool) -> Result<Stats> {
    let (queued, running, failed): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status = 'queued'),
                count(*) FILTER (WHERE status = 'running'),
                count(*) FILTER (WHERE status = 'failed')
         FROM jobs",
    )
    .fetch_one(pool)
    .await?;
    Ok(Stats {
        queued,
        running,
        failed,
    })
}

#[derive(Debug, FromRow, Serialize)]
pub struct FailedJob {
    pub id: i64,
    pub kind: String,
    pub document_id: Option<Uuid>,
    pub title: Option<String>,
    pub attempts: i32,
    pub last_error: Option<String>,
    pub finished_at: Option<DateTime<Utc>>,
}

pub async fn list_failed(pool: &PgPool) -> Result<Vec<FailedJob>> {
    Ok(sqlx::query_as::<_, FailedJob>(
        "SELECT j.id, j.kind, j.document_id, d.title, j.attempts, j.last_error, j.finished_at
         FROM jobs j LEFT JOIN documents d ON d.id = j.document_id
         WHERE j.status = 'failed' ORDER BY j.finished_at DESC LIMIT 200",
    )
    .fetch_all(pool)
    .await?)
}

/// Relance une tâche en échec (nouvelle tâche, l'ancienne est archivée).
pub async fn retry(pool: &PgPool, id: i64) -> Result<()> {
    let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id = $1 AND status = 'failed'")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)?;
    let mut tx = pool.begin().await?;
    if let Some(doc) = job.document_id {
        enqueue(&mut *tx, &job.kind, doc, PRIORITY_INTERACTIVE).await?;
    }
    sqlx::query("UPDATE jobs SET status = 'done', last_error = 'relancée : ' || coalesce(last_error, '') WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// État du traitement d'un document, pour l'interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Processing {
    /// Aucune tâche en cours.
    Idle,
    Pending,
    Failed,
}

pub async fn document_state(pool: &PgPool, document_id: Uuid) -> Result<Processing> {
    let row: Option<(JobStatus,)> = sqlx::query_as(
        "SELECT status FROM jobs WHERE document_id = $1 AND kind = $2
         ORDER BY (status IN ('queued', 'running')) DESC, id DESC LIMIT 1",
    )
    .bind(document_id)
    .bind(PROCESS_DOCUMENT)
    .fetch_optional(pool)
    .await?;
    // Proposition ou relecture de l'IA en attente : la fiche se met à jour à son arrivée (un
    // échec de l'IA n'est pas un échec du traitement).
    let ai_pending: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM jobs WHERE document_id = $1 AND kind IN ($2, $3)
                        AND status IN ('queued', 'running'))",
    )
    .bind(document_id)
    .bind(AI_CLASSIFY)
    .bind(AI_REREAD)
    .fetch_one(pool)
    .await?;
    Ok(match row.map(|r| r.0) {
        _ if ai_pending => Processing::Pending,
        Some(JobStatus::Queued | JobStatus::Running) => Processing::Pending,
        Some(JobStatus::Failed) => Processing::Failed,
        _ => Processing::Idle,
    })
}

/// Rend une tâche interrompue volontairement (arrêt du worker) sans compter d'essai.
pub async fn release(pool: &PgPool, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET status = 'queued', locked_at = NULL, attempts = greatest(attempts - 1, 0)
         WHERE id = $1 AND status = 'running'
           AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.kind = jobs.kind
                           AND j.document_id IS NOT DISTINCT FROM jobs.document_id AND j.status = 'queued')",
    )
    .bind(id)
    .execute(pool)
    .await?;
    // Une tâche identique attend déjà : celle-ci est simplement close.
    sqlx::query("UPDATE jobs SET status = 'done', locked_at = NULL, finished_at = now() WHERE id = $1 AND status = 'running'")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Met en file (priorité basse) les documents dont un fichier n'a jamais été traité
/// et qui n'ont pas de tâche en attente : rattrapage après mise à jour ou import.
pub async fn enqueue_unprocessed(pool: &PgPool) -> Result<u64> {
    Ok(sqlx::query(
        "INSERT INTO jobs (kind, document_id, priority)
         SELECT DISTINCT $1, d.id, $2::smallint FROM documents d
         JOIN document_files f ON f.document_id = d.id
         WHERE f.processed_at IS NULL AND d.deleted_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.document_id = d.id
                           AND j.kind = $1 AND j.status IN ('queued', 'running'))
         ON CONFLICT DO NOTHING",
    )
    .bind(PROCESS_DOCUMENT)
    .bind(PRIORITY_BACKGROUND)
    .execute(pool)
    .await?
    .rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priorite_des_suites() {
        assert_eq!(follow_up(PRIORITY_INTERACTIVE), PRIORITY_INTERACTIVE);
        assert_eq!(follow_up(PRIORITY_BACKGROUND), PRIORITY_FOLLOW_UP);
    }
}
