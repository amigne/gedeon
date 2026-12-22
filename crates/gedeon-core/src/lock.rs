//! Tâches périodiques exclusives : un seul worker à la fois (deux workers peuvent
//! coexister brièvement lors d'une recréation des conteneurs).

use std::future::Future;

use sqlx::PgPool;
use uuid::Uuid;

use crate::Result;

/// Clés des verrous consultatifs (espace de Gedeon ; la sauvegarde a la sienne).
pub const ALERTS: i64 = 0x6765_6465_6f6e_0002;
pub const DEADLINES: i64 = 0x6765_6465_6f6e_0003;
/// Création d'une règle de classement (plafond de règles, issue #75).
pub const RULES: i64 = 0x6765_6465_6f6e_0004;

/// Classe des verrous propres à une source (forme à deux clés de PostgreSQL, dont
/// l'espace ne recoupe pas celui des clés uniques ci-dessus).
const SOURCE: i32 = 0x6765_0001;

/// Verrou consultatif : une clé globale, ou une clé par source relevée.
enum Key {
    Global(i64),
    Source(Uuid),
}

/// Exécute `task` sous le verrou consultatif `key`, ou renvoie `None` sans rien
/// faire si un autre processus le détient. Le verrou est libéré dans tous les cas.
pub async fn exclusive<T>(
    pool: &PgPool,
    key: i64,
    task: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    locked(pool, Key::Global(key), task).await
}

/// Comme [`exclusive`], pour la relève d'une source : deux workers ne relèvent jamais
/// la même source en même temps (issue #99). Deux sources dont les clés se confondent
/// (empreinte sur 32 bits) sont simplement relevées l'une après l'autre.
pub async fn exclusive_source<T>(
    pool: &PgPool,
    id: Uuid,
    task: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    locked(pool, Key::Source(id), task).await
}

async fn locked<T>(
    pool: &PgPool,
    key: Key,
    task: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    let mut conn = pool.acquire().await?;
    let got: bool = match &key {
        Key::Global(k) => {
            sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
                .bind(k)
                .fetch_one(&mut *conn)
                .await?
        }
        Key::Source(id) => {
            sqlx::query_scalar("SELECT pg_try_advisory_lock($1, hashtext($2::text))")
                .bind(SOURCE)
                .bind(id)
                .fetch_one(&mut *conn)
                .await?
        }
    };
    if !got {
        return Ok(None);
    }
    let result = task.await;
    let unlocked = match &key {
        Key::Global(k) => {
            sqlx::query("SELECT pg_advisory_unlock($1)")
                .bind(k)
                .execute(&mut *conn)
                .await
        }
        Key::Source(id) => {
            sqlx::query("SELECT pg_advisory_unlock($1, hashtext($2::text))")
                .bind(SOURCE)
                .bind(id)
                .execute(&mut *conn)
                .await
        }
    };
    if unlocked.is_err() {
        // Connexion inutilisable : la fermer libère le verrou côté serveur.
        let _ = conn.detach();
    }
    result.map(Some)
}
