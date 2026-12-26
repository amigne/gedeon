//! Dossiers : ensembles de documents assemblés volontairement (un envoi, un
//! sinistre, un voyage…). Un document peut appartenir à plusieurs dossiers.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::documents::{self, Summary};
use crate::storage::Storage;
use crate::{Error, Result};

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Folder {
    pub id: Uuid,
    pub title: String,
    pub folder_date: Option<NaiveDate>,
    pub notes: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub document_count: i64,
}

#[derive(Debug, Serialize)]
pub struct FolderDetail {
    #[serde(flatten)]
    pub folder: Folder,
    pub documents: Vec<Summary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FolderInput {
    pub title: String,
    #[serde(default)]
    pub folder_date: Option<NaiveDate>,
    #[serde(default)]
    pub notes: String,
}

const SELECT: &str = "SELECT f.id, f.title, f.folder_date, f.notes, f.created_at, f.updated_at,
       (SELECT count(*) FROM folder_documents fd JOIN documents d ON d.id = fd.document_id
        WHERE fd.folder_id = f.id AND d.deleted_at IS NULL) AS document_count
FROM folders f";

fn clean_title(raw: &str) -> Result<String> {
    let t = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() || t.chars().count() > 300 {
        return Err(Error::Validation(
            "titre du dossier : 1 à 300 caractères".into(),
        ));
    }
    Ok(t)
}

pub async fn list(pool: &PgPool, q: Option<&str>) -> Result<Vec<Folder>> {
    let pattern = q.map(str::trim).filter(|q| !q.is_empty()).map(|q| {
        format!(
            "%{}%",
            q.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    Ok(sqlx::query_as::<_, Folder>(&format!(
        "{SELECT} WHERE ($1::text IS NULL OR unaccent(f.title) ILIKE unaccent($1))
         ORDER BY f.folder_date DESC NULLS LAST, f.created_at DESC"
    ))
    .bind(pattern)
    .fetch_all(pool)
    .await?)
}

pub async fn get(pool: &PgPool, id: Uuid) -> Result<FolderDetail> {
    let folder = sqlx::query_as::<_, Folder>(&format!("{SELECT} WHERE f.id = $1"))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)?;
    let page = documents::list(
        pool,
        &documents::ListFilter {
            folder_id: Some(id),
            sort: Some(documents::Sort::Date),
            limit: Some(500),
            ..Default::default()
        },
    )
    .await?;
    Ok(FolderDetail {
        folder,
        documents: page.items,
    })
}

/// Documents actifs (hors corbeille) d'un dossier, dans l'ordre de la fiche.
pub async fn document_ids(pool: &PgPool, id: Uuid) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT d.id FROM folder_documents fd JOIN documents d ON d.id = fd.document_id
         WHERE fd.folder_id = $1 AND d.deleted_at IS NULL
         ORDER BY d.document_date DESC NULLS LAST, d.created_at DESC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

pub async fn create(pool: &PgPool, input: FolderInput) -> Result<FolderDetail> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO folders (id, title, folder_date, notes) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(clean_title(&input.title)?)
        .bind(input.folder_date)
        .bind(input.notes.trim())
        .execute(pool)
        .await?;
    get(pool, id).await
}

async fn member_ids(pool: &PgPool, id: Uuid) -> Result<Vec<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT document_id FROM folder_documents WHERE folder_id = $1")
            .bind(id)
            .fetch_all(pool)
            .await?,
    )
}

pub async fn update(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    input: FolderInput,
) -> Result<FolderDetail> {
    let n = sqlx::query(
        "UPDATE folders SET title = $2, folder_date = $3, notes = $4, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(clean_title(&input.title)?)
    .bind(input.folder_date)
    .bind(input.notes.trim())
    .execute(pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    documents::sync_metadata_where(pool, storage, &member_ids(pool, id).await?).await?;
    get(pool, id).await
}

/// Supprime le dossier ; les documents qu'il contenait sont conservés.
pub async fn delete(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let members = member_ids(pool, id).await?;
    let n = sqlx::query("DELETE FROM folders WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    documents::sync_metadata_where(pool, storage, &members).await
}

pub async fn add_documents(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    document_ids: &[Uuid],
) -> Result<()> {
    let max = crate::organize::MAX_BULK;
    if document_ids.len() > max {
        return Err(Error::Validation(format!("{max} documents au plus")));
    }
    let mut tx = pool.begin().await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM folders WHERE id = $1)")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if !exists {
        return Err(Error::NotFound);
    }
    let mut position: i32 = sqlx::query_scalar(
        "SELECT COALESCE(max(position) + 1, 0) FROM folder_documents WHERE folder_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    for doc in document_ids {
        sqlx::query(
            "INSERT INTO folder_documents (folder_id, document_id, position) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(doc)
        .bind(position)
        .execute(&mut *tx)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
                Error::Validation("document inconnu".into())
            }
            _ => e.into(),
        })?;
        position += 1;
    }
    sqlx::query("UPDATE folders SET updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    documents::sync_metadata_where(pool, storage, document_ids).await
}

pub async fn remove_document(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    document_id: Uuid,
) -> Result<()> {
    let n = sqlx::query("DELETE FROM folder_documents WHERE folder_id = $1 AND document_id = $2")
        .bind(id)
        .bind(document_id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    documents::sync_metadata(pool, storage, document_id).await
}
