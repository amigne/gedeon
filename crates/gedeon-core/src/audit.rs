//! Journal d'activité : connexions, actions d'administration, suppressions…

use std::net::IpAddr;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// Auteur d'une action.
#[derive(Debug, Clone, Default)]
pub struct Actor {
    pub user_id: Option<Uuid>,
    pub username: Option<String>,
    pub ip: Option<IpAddr>,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Entry {
    pub id: i64,
    pub at: DateTime<Utc>,
    pub user_id: Option<Uuid>,
    pub username: Option<String>,
    pub action: String,
    pub target: Option<String>,
    pub ip: Option<IpAddr>,
    pub details: Value,
}

/// Enregistre une action. Ne doit jamais contenir de secret dans `details`.
pub async fn record(
    pool: &PgPool,
    actor: &Actor,
    action: &str,
    target: Option<&str>,
    details: Value,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO audit_log (user_id, username, action, target, ip, details)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(actor.user_id)
    .bind(actor.username.as_deref())
    .bind(action)
    .bind(target)
    .bind(actor.ip)
    .bind(details)
    .execute(pool)
    .await?;
    Ok(())
}

/// Entrées les plus récentes, paginées par identifiant décroissant.
pub async fn list(pool: &PgPool, limit: i64, before: Option<i64>) -> Result<Vec<Entry>> {
    Ok(sqlx::query_as::<_, Entry>(
        "SELECT id, at, user_id, username, action, target, ip, details FROM audit_log
         WHERE ($2::bigint IS NULL OR id < $2) ORDER BY id DESC LIMIT $1",
    )
    .bind(limit.clamp(1, 500))
    .bind(before)
    .fetch_all(pool)
    .await?)
}
