//! Envois : documents reçus ou expédiés ensemble (issue #4).
//!
//! Morceaux d'un scan découpé, fichier détaché d'un document, pièces jointes d'un
//! même courriel. Un envoi n'a pas de métadonnées : il relie ses documents, quels que
//! soient leurs dossiers. Il réunit toujours au moins deux documents (corbeille
//! comprise) ; en dessous, il est dissous.

use serde::Serialize;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::storage::Storage;
use crate::{Result, documents};

/// Autre document du même envoi, tel que montré sur la fiche.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Member {
    pub id: Uuid,
    pub title: String,
    pub document_date: Option<chrono::NaiveDate>,
}

/// Regroupe `ids` dans un nouvel envoi (au moins deux documents ; sinon rien). Un
/// document déjà dans un envoi le quitte.
pub async fn group(pool: &PgPool, storage: &Storage, ids: &[Uuid]) -> Result<Option<Uuid>> {
    if ids.len() < 2 {
        return Ok(None);
    }
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO shipments (id) VALUES ($1)")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE documents SET shipment_id = $1 WHERE id = ANY($2)")
        .bind(id)
        .bind(ids)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    after_change(pool, storage, ids).await?;
    Ok(Some(id))
}

/// Fait entrer `ids` dans l'envoi de `of` ; si `of` n'en a pas, crée un envoi qui
/// les réunit tous.
pub async fn join(pool: &PgPool, storage: &Storage, of: Uuid, ids: &[Uuid]) -> Result<()> {
    let current: Option<Uuid> =
        sqlx::query_scalar("SELECT shipment_id FROM documents WHERE id = $1")
            .bind(of)
            .fetch_optional(pool)
            .await?
            .flatten();
    match current {
        Some(s) => {
            sqlx::query("UPDATE documents SET shipment_id = $1 WHERE id = ANY($2)")
                .bind(s)
                .bind(ids)
                .execute(pool)
                .await?;
            after_change(pool, storage, ids).await
        }
        None => {
            let mut all = vec![of];
            all.extend(ids.iter().copied().filter(|i| *i != of));
            group(pool, storage, &all).await.map(|_| ())
        }
    }
}

/// Retire un document de son envoi.
pub async fn leave(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let left = sqlx::query(
        "UPDATE documents SET shipment_id = NULL WHERE id = $1 AND shipment_id IS NOT NULL",
    )
    .bind(id)
    .execute(pool)
    .await?
    .rows_affected();
    if left == 0 {
        return Ok(());
    }
    after_change(pool, storage, &[id]).await
}

/// Autres documents du même envoi, hors corbeille.
pub async fn members(pool: &PgPool, id: Uuid) -> Result<Vec<Member>> {
    Ok(sqlx::query_as::<_, Member>(
        "SELECT o.id, o.title, o.document_date FROM documents d
         JOIN documents o ON o.shipment_id = d.shipment_id AND o.id <> d.id
         WHERE d.id = $1 AND o.deleted_at IS NULL
         ORDER BY o.created_at, o.title",
    )
    .bind(id)
    .fetch_all(pool)
    .await?)
}

/// Dissout les envois de moins de deux documents (après une purge, un retrait…) et
/// met à jour le `metadata.json` des documents concernés.
pub async fn cleanup(pool: &PgPool, storage: &Storage) -> Result<()> {
    let freed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE documents SET shipment_id = NULL
         WHERE shipment_id IN (SELECT shipment_id FROM documents WHERE shipment_id IS NOT NULL
                               GROUP BY shipment_id HAVING count(*) < 2)
         RETURNING id",
    )
    .fetch_all(pool)
    .await?;
    sqlx::query(
        "DELETE FROM shipments s WHERE NOT EXISTS (SELECT 1 FROM documents d WHERE d.shipment_id = s.id)",
    )
    .execute(pool)
    .await?;
    documents::sync_metadata_where(pool, storage, &freed).await
}

async fn after_change(pool: &PgPool, storage: &Storage, ids: &[Uuid]) -> Result<()> {
    documents::sync_metadata_where(pool, storage, ids).await?;
    cleanup(pool, storage).await
}
