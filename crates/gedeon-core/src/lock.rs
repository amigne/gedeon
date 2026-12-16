//! Tâches périodiques exclusives : un seul worker à la fois (deux workers peuvent
//! coexister brièvement lors d'une recréation des conteneurs).

use std::future::Future;

use sqlx::PgPool;

use crate::Result;

/// Clés des verrous consultatifs (espace de Gedeon ; la sauvegarde a la sienne).
pub const ALERTS: i64 = 0x6765_6465_6f6e_0002;
pub const DEADLINES: i64 = 0x6765_6465_6f6e_0003;
/// Création d'une règle de classement (plafond de règles, issue #75).
pub const RULES: i64 = 0x6765_6465_6f6e_0004;

/// Exécute `task` sous le verrou consultatif `key`, ou renvoie `None` sans rien
/// faire si un autre processus le détient. Le verrou est libéré dans tous les cas.
pub async fn exclusive<T>(
    pool: &PgPool,
    key: i64,
    task: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    let mut conn = pool.acquire().await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(key)
        .fetch_one(&mut *conn)
        .await?;
    if !locked {
        return Ok(None);
    }
    let result = task.await;
    let unlocked = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(key)
        .execute(&mut *conn)
        .await;
    if unlocked.is_err() {
        // Connexion inutilisable : la fermer libère le verrou côté serveur.
        let _ = conn.detach();
    }
    result.map(Some)
}
