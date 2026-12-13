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
    Ok(())
}

/// Vérifie que la base répond.
pub async fn ping(pool: &PgPool) -> Result<()> {
    sqlx::query("SELECT 1").execute(pool).await?;
    Ok(())
}
