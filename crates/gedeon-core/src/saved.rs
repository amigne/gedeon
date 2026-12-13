//! Recherches enregistrées (F-33) : filtres nommés de la liste des documents,
//! propres à chaque utilisateur, épinglables (« dossiers virtuels »).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::{Error, Result};

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct SavedSearch {
    pub id: Uuid,
    pub name: String,
    pub query: String,
    pub pinned: bool,
    pub position: i32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SavedSearchInput {
    pub name: String,
    pub query: String,
    #[serde(default)]
    pub pinned: bool,
}

const MAX_PER_USER: i64 = 100;

fn validate(input: &SavedSearchInput) -> Result<(String, String)> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Error::Validation(
            "le nom doit compter de 1 à 100 caractères".into(),
        ));
    }
    // Chaîne de requête de la liste des documents (déjà encodée), sans « ? ».
    let query = input.query.trim().trim_start_matches('?').to_owned();
    if query.len() > 2000 || !query.chars().all(|c| c.is_ascii_graphic()) {
        return Err(Error::Validation("filtres invalides".into()));
    }
    Ok((name, query))
}

fn conflict(e: sqlx::Error, name: &str) -> Error {
    match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            Error::Conflict(format!("une recherche « {name} » existe déjà"))
        }
        e => e.into(),
    }
}

pub async fn list(pool: &PgPool, user: Uuid) -> Result<Vec<SavedSearch>> {
    Ok(sqlx::query_as(
        "SELECT id, name, query, pinned, position, created_at FROM saved_searches
         WHERE user_id = $1 ORDER BY pinned DESC, position, lower(name)",
    )
    .bind(user)
    .fetch_all(pool)
    .await?)
}

pub async fn create(pool: &PgPool, user: Uuid, input: &SavedSearchInput) -> Result<SavedSearch> {
    let (name, query) = validate(input)?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM saved_searches WHERE user_id = $1")
        .bind(user)
        .fetch_one(pool)
        .await?;
    if n >= MAX_PER_USER {
        return Err(Error::Validation(format!(
            "{MAX_PER_USER} recherches enregistrées au plus"
        )));
    }
    sqlx::query_as(
        "INSERT INTO saved_searches (id, user_id, name, query, pinned, position)
         VALUES ($1, $2, $3, $4, $5,
                 (SELECT coalesce(max(position), 0) + 1 FROM saved_searches WHERE user_id = $2))
         RETURNING id, name, query, pinned, position, created_at",
    )
    .bind(Uuid::now_v7())
    .bind(user)
    .bind(&name)
    .bind(&query)
    .bind(input.pinned)
    .fetch_one(pool)
    .await
    .map_err(|e| conflict(e, &name))
}

pub async fn update(
    pool: &PgPool,
    user: Uuid,
    id: Uuid,
    input: &SavedSearchInput,
) -> Result<SavedSearch> {
    let (name, query) = validate(input)?;
    sqlx::query_as(
        "UPDATE saved_searches SET name = $3, query = $4, pinned = $5
         WHERE id = $1 AND user_id = $2
         RETURNING id, name, query, pinned, position, created_at",
    )
    .bind(id)
    .bind(user)
    .bind(&name)
    .bind(&query)
    .bind(input.pinned)
    .fetch_optional(pool)
    .await
    .map_err(|e| conflict(e, &name))?
    .ok_or(Error::NotFound)
}

pub async fn delete(pool: &PgPool, user: Uuid, id: Uuid) -> Result<()> {
    let r = sqlx::query("DELETE FROM saved_searches WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user)
        .execute(pool)
        .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}
