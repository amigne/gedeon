//! Sessions de navigation. Le navigateur détient un jeton aléatoire ; la base
//! n'en conserve que l'empreinte, si bien qu'une fuite de la base ne permet pas
//! de reprendre une session.

use std::net::IpAddr;

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::Result;
use crate::accounts::User;
use crate::crypto::{random_token, sha256};

/// Durées de vie d'une session.
#[derive(Debug, Clone, Copy)]
pub struct SessionPolicy {
    /// Inactivité au-delà de laquelle la session expire.
    pub idle: Duration,
    /// Durée maximale, quelle que soit l'activité.
    pub absolute: Duration,
}

#[derive(Clone, FromRow, Serialize)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub csrf_token: String,
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

// Écrit à la main : le jeton anti-CSRF n'apparaît jamais dans une trace.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("csrf_token", &crate::crypto::Redacted(&self.csrf_token))
            .field("ip", &self.ip)
            .field("user_agent", &self.user_agent)
            .field("created_at", &self.created_at)
            .field("last_seen_at", &self.last_seen_at)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Ouvre une session et retourne le jeton à confier au navigateur. `user` : compte tel que
/// lu pour vérifier le mot de passe. `None` si le mot de passe a changé ou si le compte a été
/// désactivé depuis (issue #165) ; `FOR SHARE` attend la fin d'un changement en cours.
pub async fn create(
    pool: &PgPool,
    user: &User,
    ip: Option<IpAddr>,
    user_agent: Option<&str>,
    policy: SessionPolicy,
) -> Result<Option<(String, Session)>> {
    let token = random_token();
    let user_agent = user_agent.map(|ua| ua.chars().take(512).collect::<String>());
    let session = sqlx::query_as::<_, Session>(
        "INSERT INTO sessions (id, token_hash, user_id, csrf_token, ip, user_agent, expires_at)
         SELECT $1, $2, u.id, $4, $5, $6, $7 FROM users u
         WHERE u.id = $3 AND u.password_hash = $8 AND NOT u.disabled FOR SHARE
         RETURNING id, user_id, csrf_token, ip, user_agent, created_at, last_seen_at, expires_at",
    )
    .bind(Uuid::now_v7())
    .bind(sha256(token.as_bytes()).as_slice())
    .bind(user.id)
    .bind(random_token())
    .bind(ip)
    .bind(user_agent)
    .bind(Utc::now() + policy.absolute)
    .bind(&user.password_hash)
    .fetch_optional(pool)
    .await?;
    Ok(session.map(|s| (token, s)))
}

/// Retrouve la session valide associée à `token` et son compte (actif).
/// Prolonge la session (activité) au plus une fois par minute.
pub async fn resolve(
    pool: &PgPool,
    token: &str,
    policy: SessionPolicy,
) -> Result<Option<(Session, User)>> {
    let hash = sha256(token.as_bytes());
    let now = Utc::now();
    let session = sqlx::query_as::<_, Session>(
        "SELECT s.id, s.user_id, s.csrf_token, s.ip, s.user_agent, s.created_at, s.last_seen_at,
                s.expires_at
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.expires_at > $2 AND s.last_seen_at > $3 AND NOT u.disabled",
    )
    .bind(hash.as_slice())
    .bind(now)
    .bind(now - policy.idle)
    .fetch_optional(pool)
    .await?;
    let Some(mut session) = session else {
        return Ok(None);
    };
    let user = crate::accounts::get(pool, session.user_id).await?;
    if now - session.last_seen_at > Duration::minutes(1) {
        sqlx::query("UPDATE sessions SET last_seen_at = $2 WHERE id = $1")
            .bind(session.id)
            .bind(now)
            .execute(pool)
            .await?;
        session.last_seen_at = now;
    }
    Ok(Some((session, user)))
}

/// Renouvelle le jeton et le jeton CSRF d'une session (changement de mot de passe,
/// activation ou désactivation de la double authentification) : un jeton dérobé
/// auparavant ne sert plus. Retourne le nouveau jeton à confier au navigateur.
pub async fn rotate(pool: &PgPool, id: Uuid) -> Result<String> {
    let token = random_token();
    sqlx::query("UPDATE sessions SET token_hash = $2, csrf_token = $3 WHERE id = $1")
        .bind(id)
        .bind(sha256(token.as_bytes()).as_slice())
        .bind(random_token())
        .execute(pool)
        .await?;
    Ok(token)
}

/// Supprime la session désignée par un jeton (reconnexion depuis le même navigateur).
pub async fn delete_by_token(pool: &PgPool, token: &str) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
        .bind(sha256(token.as_bytes()).as_slice())
        .execute(pool)
        .await?;
    Ok(())
}

/// Mots de passe actuels faux tolérés par session (changement de mot de passe,
/// double authentification) avant sa fermeture (issue #69).
pub const MAX_PASSWORD_FAILURES: i32 = 5;

/// Compte un mot de passe actuel faux pour la session ; à
/// [`MAX_PASSWORD_FAILURES`], la ferme et retourne `true`.
pub async fn password_failure(pool: &PgPool, id: Uuid) -> Result<bool> {
    let failures: Option<i32> = sqlx::query_scalar(
        "UPDATE sessions SET password_failures = password_failures + 1 WHERE id = $1
         RETURNING password_failures",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    if failures.is_some_and(|n| n >= MAX_PASSWORD_FAILURES) {
        delete(pool, id).await?;
        return Ok(true);
    }
    Ok(false)
}

pub async fn delete(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Supprime une session si elle appartient à `user_id`. Retourne `false` sinon.
pub async fn delete_owned(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<bool> {
    Ok(
        sqlx::query("DELETE FROM sessions WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .execute(pool)
            .await?
            .rows_affected()
            == 1,
    )
}

/// Ferme toutes les sessions d'un compte, sauf éventuellement `except`.
pub async fn delete_for_user<'e>(
    db: impl sqlx::PgExecutor<'e>,
    user_id: Uuid,
    except: Option<Uuid>,
) -> Result<u64> {
    Ok(
        sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id IS DISTINCT FROM $2")
            .bind(user_id)
            .bind(except)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// Sessions encore utilisables (ni expirées, ni inactives trop longtemps).
pub async fn list_for_user(
    pool: &PgPool,
    user_id: Uuid,
    policy: SessionPolicy,
) -> Result<Vec<Session>> {
    let now = Utc::now();
    Ok(sqlx::query_as::<_, Session>(
        "SELECT id, user_id, csrf_token, ip, user_agent, created_at, last_seen_at, expires_at
         FROM sessions WHERE user_id = $1 AND expires_at > $2 AND last_seen_at > $3
         ORDER BY last_seen_at DESC",
    )
    .bind(user_id)
    .bind(now)
    .bind(now - policy.idle)
    .fetch_all(pool)
    .await?)
}

/// Supprime les sessions expirées (tâche périodique).
pub async fn purge_expired(pool: &PgPool, policy: SessionPolicy) -> Result<u64> {
    let now = Utc::now();
    Ok(
        sqlx::query("DELETE FROM sessions WHERE expires_at <= $1 OR last_seen_at <= $2")
            .bind(now)
            .bind(now - policy.idle)
            .execute(pool)
            .await?
            .rows_affected(),
    )
}
