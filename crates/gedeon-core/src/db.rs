//! Accès à PostgreSQL.

use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::Result;
use crate::config::DatabaseConfig;

/// Ouvre le pool de connexions.
pub async fn connect(config: &DatabaseConfig) -> Result<PgPool> {
    let url = config.resolve_url()?;
    let pool = PgPoolOptions::new()
        .max_connections(config.max_connections)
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

/// Vérifie que la base répond.
pub async fn ping(pool: &PgPool) -> Result<()> {
    sqlx::query("SELECT 1").execute(pool).await?;
    Ok(())
}
