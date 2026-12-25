//! Accès à PostgreSQL.

use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::Result;
use crate::config::DatabaseConfig;
use crate::crypto::{SecretBox, Slot};
use uuid::Uuid;

/// Ouvre le pool de connexions.
pub async fn connect(config: &DatabaseConfig) -> Result<PgPool> {
    let url = config.resolve_url()?;
    let pool = PgPoolOptions::new()
        // Deux au moins : une opération sous verrou lit avec une seconde connexion.
        .max_connections(config.max_connections.max(2))
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await?;
    Ok(pool)
}

/// Applique les migrations en attente. Plusieurs processus peuvent l'appeler
/// en même temps : sqlx sérialise via un verrou consultatif.
pub async fn migrate(pool: &PgPool) -> Result<()> {
    sqlx::migrate!("../../migrations").run(pool).await?;
    update_vector(pool).await
}

/// Met l'extension pgvector à la version fournie par l'image de la base. Une nouvelle
/// image apporte la bibliothèque, mais les objets SQL de l'extension restent à
/// l'ancienne version tant que `ALTER EXTENSION vector UPDATE` n'a pas été lancé.
/// Sans effet si elle est à jour ; un processus à la fois (verrou consultatif).
pub async fn update_vector(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('gedeon:vector_update'))")
        .execute(&mut *tx)
        .await?;
    let versions: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT e.extversion, a.default_version FROM pg_extension e
         LEFT JOIN pg_available_extensions a ON a.name = e.extname
         WHERE e.extname = 'vector'",
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((installed, Some(available))) = versions
        && installed != available
    {
        sqlx::query("ALTER EXTENSION vector UPDATE")
            .execute(&mut *tx)
            .await?;
        tracing::info!(avant = %installed, apres = %available, "extension vector mise à jour");
    }
    tx.commit().await?;
    Ok(())
}

/// Emplacement d'un secret selon l'identifiant de sa ligne (`None` : ligne unique).
type SlotOf = fn(Option<Uuid>) -> Option<Slot>;

/// Résultat du rechiffrement des secrets à l'ancien format.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reseal {
    /// Secrets rechiffrés au format lié à leur emplacement.
    pub resealed: u64,
    /// Secrets indéchiffrables (clé maîtresse différente ou donnée altérée), laissés tels quels.
    pub failed: u64,
}

/// Rechiffre au format courant (lié à l'emplacement) les secrets écrits sans donnée
/// associée par une version antérieure, ou restaurés depuis une telle sauvegarde.
/// Une fois tous les secrets lisibles rechiffrés, l'ancien format n'est plus accepté
/// (drapeau `secrets_format.resealed`). En cas d'échec, par exemple avec une mauvaise
/// clé maîtresse, rien n'est perdu : le rechiffrement reprend au démarrage suivant.
/// Un processus à la fois (verrou consultatif), le tout dans une transaction.
pub async fn reseal_secrets(pool: &PgPool, secrets: &SecretBox) -> Result<Reseal> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('gedeon:secrets_reseal'))")
        .execute(&mut *tx)
        .await?;
    // Ligne unique créée par la migration. Absente, ou rechiffrement déjà fait : l'ancien
    // format n'est plus lu.
    let done: Option<bool> = sqlx::query_scalar("SELECT resealed FROM secrets_format FOR UPDATE")
        .fetch_optional(&mut *tx)
        .await?;
    if done != Some(false) {
        return Ok(Reseal::default());
    }
    let mut report = Reseal::default();
    // Chaque colonne chiffrée : (table, colonne, emplacement selon l'identifiant de la
    // ligne ; `None` pour les tables à ligne unique).
    let columns: [(&str, &str, SlotOf); 5] = [
        ("users", "totp_secret", |id| id.map(Slot::TotpSecret)),
        ("users", "totp_pending", |id| id.map(Slot::TotpPending)),
        ("sources", "secret", |id| id.map(Slot::SourcePassword)),
        ("smtp_settings", "secret", |_| Some(Slot::SmtpPassword)),
        ("ai_settings", "secret", |_| Some(Slot::AiApiKey)),
    ];
    for (table, column, slot_of) in columns {
        // Noms de table et de colonne issus de la liste ci-dessus, jamais de l'extérieur.
        // Les tables à ligne unique ont un identifiant booléen, sans intérêt ici.
        let id = if slot_of(None).is_some() {
            "NULL::uuid"
        } else {
            "id"
        };
        let rows: Vec<(Option<Uuid>, Vec<u8>)> = sqlx::query_as(&format!(
            "SELECT {id}, {column} FROM {table} WHERE {column} IS NOT NULL"
        ))
        .fetch_all(&mut *tx)
        .await?;
        for (id, sealed) in rows {
            let Some(slot) = slot_of(id) else { continue };
            let new = match secrets.reseal(&sealed, slot) {
                Ok(Some(new)) => new,
                Ok(None) => continue,
                Err(_) => {
                    tracing::warn!(
                        table,
                        colonne = column,
                        "secret indéchiffrable, laissé tel quel"
                    );
                    report.failed += 1;
                    continue;
                }
            };
            let sql = match id {
                Some(_) => format!("UPDATE {table} SET {column} = $1 WHERE id = $2"),
                None => format!("UPDATE {table} SET {column} = $1"),
            };
            let mut update = sqlx::query(&sql).bind(new);
            if let Some(id) = id {
                update = update.bind(id);
            }
            update.execute(&mut *tx).await?;
            report.resealed += 1;
        }
    }
    if report.failed == 0 {
        sqlx::query("UPDATE secrets_format SET resealed = true, updated_at = now()")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(report)
}

/// Vérifie que la base répond.
pub async fn ping(pool: &PgPool) -> Result<()> {
    sqlx::query("SELECT 1").execute(pool).await?;
    Ok(())
}
