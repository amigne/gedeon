//! Comptes utilisateurs, rôles, authentification et double authentification.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::crypto::SecretBox;
use crate::{Error, Result, password, totp};

/// Échecs consécutifs tolérés avant verrouillage temporaire.
pub const MAX_FAILED_LOGINS: i32 = 5;
/// Durée maximale d'un verrouillage, en minutes.
const MAX_LOCK_MINUTES: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize, Deserialize)]
#[sqlx(type_name = "user_role", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Editor,
    Reader,
}

impl Role {
    pub fn can_write(self) -> bool {
        matches!(self, Role::Admin | Role::Editor)
    }

    pub fn is_admin(self) -> bool {
        self == Role::Admin
    }
}

/// Compte tel que stocké. Ne jamais sérialiser directement : utiliser [`UserView`].
#[derive(Debug, Clone, FromRow)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: Role,
    pub password_hash: String,
    pub totp_secret: Option<Vec<u8>>,
    pub totp_pending: Option<Vec<u8>>,
    pub totp_last_step: Option<i64>,
    pub disabled: bool,
    pub failed_logins: i32,
    pub locked_until: Option<DateTime<Utc>>,
    pub password_changed_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Vue publique d'un compte, sans aucun secret.
#[derive(Debug, Clone, Serialize)]
pub struct UserView {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: Role,
    pub totp_enabled: bool,
    pub disabled: bool,
    pub locked: bool,
    pub created_at: DateTime<Utc>,
}

impl From<&User> for UserView {
    fn from(u: &User) -> Self {
        Self {
            id: u.id,
            username: u.username.clone(),
            display_name: u.display_name.clone(),
            email: u.email.clone(),
            role: u.role,
            totp_enabled: u.totp_secret.is_some(),
            disabled: u.disabled,
            locked: u.locked_until.is_some_and(|t| t > Utc::now()),
            created_at: u.created_at,
        }
    }
}

/// Normalise et valide un identifiant de connexion.
pub fn normalize_username(raw: &str) -> Result<String> {
    let u = raw.trim().to_lowercase();
    let ok = (2..=64).contains(&u.len())
        && u.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
    if ok {
        Ok(u)
    } else {
        Err(Error::Validation(
            "identifiant : 2 à 64 caractères parmi a-z, 0-9, « . », « _ » et « - »".into(),
        ))
    }
}

fn validate_display_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 128 {
        return Err(Error::Validation("nom affiché : 1 à 128 caractères".into()));
    }
    Ok(n.to_owned())
}

fn validate_email(email: Option<&str>) -> Result<Option<String>> {
    match email.map(str::trim).filter(|e| !e.is_empty()) {
        None => Ok(None),
        Some(e) if e.len() <= 254 && e.contains('@') && !e.contains(char::is_whitespace) => {
            Ok(Some(e.to_owned()))
        }
        Some(_) => Err(Error::Validation("adresse e-mail invalide".into())),
    }
}

async fn hash_blocking(password: String) -> Result<String> {
    tokio::task::spawn_blocking(move || password::hash(&password)).await?
}

async fn verify_blocking(password: String, hash: Option<String>) -> Result<bool> {
    Ok(tokio::task::spawn_blocking(move || match hash {
        Some(h) => password::verify(&password, &h),
        None => {
            password::verify_dummy(&password);
            false
        }
    })
    .await?)
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: Role,
    pub password: String,
}

pub async fn create(pool: &PgPool, new: NewUser) -> Result<User> {
    let username = normalize_username(&new.username)?;
    let display_name = validate_display_name(&new.display_name)?;
    let email = validate_email(new.email.as_deref())?;
    password::validate(&new.password, &username)?;
    let hash = hash_blocking(new.password).await?;
    sqlx::query_as::<_, User>(
        "INSERT INTO users (id, username, display_name, email, role, password_hash)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
    )
    .bind(Uuid::now_v7())
    .bind(&username)
    .bind(display_name)
    .bind(email)
    .bind(new.role)
    .bind(hash)
    .fetch_one(pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            Error::Conflict(format!("l'identifiant « {username} » est déjà utilisé"))
        }
        _ => e.into(),
    })
}

pub async fn get(pool: &PgPool, id: Uuid) -> Result<User> {
    sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)
}

pub async fn find_by_username(pool: &PgPool, username: &str) -> Result<Option<User>> {
    let Ok(username) = normalize_username(username) else {
        return Ok(None);
    };
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE username = $1")
            .bind(username)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn list(pool: &PgPool) -> Result<Vec<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users ORDER BY username")
            .fetch_all(pool)
            .await?,
    )
}

pub async fn count(pool: &PgPool) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await?)
}

/// Modification d'un compte par un administrateur. Les champs absents sont inchangés.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UserUpdate {
    pub display_name: Option<String>,
    /// `Some(None)` efface l'adresse.
    #[serde(default, deserialize_with = "deserialize_some")]
    pub email: Option<Option<String>>,
    pub role: Option<Role>,
    pub disabled: Option<bool>,
}

fn deserialize_some<'de, D, T>(d: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

pub async fn update(pool: &PgPool, id: Uuid, upd: UserUpdate) -> Result<User> {
    let mut tx = pool.begin().await?;
    let current = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?;

    let display_name = match upd.display_name {
        Some(n) => validate_display_name(&n)?,
        None => current.display_name.clone(),
    };
    let email = match upd.email {
        Some(e) => validate_email(e.as_deref())?,
        None => current.email.clone(),
    };
    let role = upd.role.unwrap_or(current.role);
    let disabled = upd.disabled.unwrap_or(current.disabled);

    // Il doit toujours rester au moins un administrateur actif.
    let loses_admin =
        current.role.is_admin() && !current.disabled && (!role.is_admin() || disabled);
    if loses_admin {
        // Verrouille les administrateurs actifs pour éviter que deux retraits
        // simultanés ne suppriment le dernier.
        let others: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE role = 'admin' AND NOT disabled AND id <> $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        if others.is_empty() {
            return Err(Error::Conflict(
                "impossible : ce compte est le dernier administrateur actif".into(),
            ));
        }
    }

    let user = sqlx::query_as::<_, User>(
        "UPDATE users SET display_name = $2, email = $3, role = $4, disabled = $5, updated_at = now()
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(display_name)
    .bind(email)
    .bind(role)
    .bind(disabled)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(user)
}

/// Remplace le mot de passe et lève un éventuel verrouillage.
/// L'appelant doit ensuite fermer les sessions concernées.
pub async fn set_password(pool: &PgPool, id: Uuid, new_password: String) -> Result<()> {
    let user = get(pool, id).await?;
    password::validate(&new_password, &user.username)?;
    let hash = hash_blocking(new_password).await?;
    sqlx::query(
        "UPDATE users SET password_hash = $2, password_changed_at = now(), failed_logins = 0,
         locked_until = NULL, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(hash)
    .execute(pool)
    .await?;
    Ok(())
}

/// Vérifie le mot de passe actuel d'un compte (changement de mot de passe, désactivation 2FA…).
pub async fn check_password(user: &User, password: &str) -> Result<bool> {
    verify_blocking(password.to_owned(), Some(user.password_hash.clone())).await
}

/// Issue d'une tentative de connexion.
#[derive(Debug)]
pub enum Login {
    Success(Box<User>),
    /// Mot de passe correct, code de double authentification requis.
    TotpRequired,
    /// Identifiant inconnu, mot de passe ou code faux, compte désactivé ou verrouillé.
    /// Volontairement indifférencié.
    Failed,
}

pub async fn authenticate(
    pool: &PgPool,
    secrets: &SecretBox,
    username: &str,
    password: &str,
    totp_code: Option<&str>,
) -> Result<Login> {
    let user = find_by_username(pool, username).await?;
    // Le mot de passe est toujours vérifié (y compris pour un compte inconnu,
    // désactivé ou verrouillé) afin que la durée de réponse soit identique.
    let password_ok = verify_blocking(
        password.to_owned(),
        user.as_ref().map(|u| u.password_hash.clone()),
    )
    .await?;
    let Some(user) = user else {
        return Ok(Login::Failed);
    };
    let now = Utc::now();
    if user.disabled || user.locked_until.is_some_and(|t| t > now) {
        return Ok(Login::Failed);
    }
    if !password_ok {
        register_failure(pool, user.id).await?;
        return Ok(Login::Failed);
    }

    if let Some(sealed) = &user.totp_secret {
        let Some(code) = totp_code.filter(|c| !c.trim().is_empty()) else {
            return Ok(Login::TotpRequired);
        };
        let accepted = consume_totp(pool, secrets, &user, sealed, code, now).await?;
        if !accepted {
            register_failure(pool, user.id).await?;
            return Ok(Login::Failed);
        }
    }

    sqlx::query("UPDATE users SET failed_logins = 0, locked_until = NULL WHERE id = $1")
        .bind(user.id)
        .execute(pool)
        .await?;
    Ok(Login::Success(Box::new(user)))
}

/// Vérifie un code TOTP et le consomme : un même code ne sert qu'une fois, même
/// pour deux requêtes simultanées.
async fn consume_totp(
    pool: &PgPool,
    secrets: &SecretBox,
    user: &User,
    sealed: &[u8],
    code: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let secret = secrets.open(sealed)?;
    let unix = u64::try_from(now.timestamp()).unwrap_or(0);
    let Some(step) = totp::verify(&secret, code, unix, user.totp_last_step) else {
        return Ok(false);
    };
    let updated = sqlx::query(
        "UPDATE users SET totp_last_step = $2
         WHERE id = $1 AND (totp_last_step IS NULL OR totp_last_step < $2)",
    )
    .bind(user.id)
    .bind(step)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(updated == 1)
}

/// Vérifie un code TOTP du compte connecté (désactivation de la double
/// authentification). Vrai si le compte n'a pas de double authentification.
pub async fn check_totp(
    pool: &PgPool,
    secrets: &SecretBox,
    user: &User,
    code: &str,
) -> Result<bool> {
    match &user.totp_secret {
        None => Ok(true),
        Some(sealed) => consume_totp(pool, secrets, user, sealed, code.trim(), Utc::now()).await,
    }
}

/// Compte un échec ; au-delà du seuil, verrouille pour une durée croissante
/// (1, 2, 4… minutes, au plus une heure).
async fn register_failure(pool: &PgPool, id: Uuid) -> Result<()> {
    let failures: i32 = sqlx::query_scalar(
        "UPDATE users SET failed_logins = failed_logins + 1 WHERE id = $1 RETURNING failed_logins",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    if failures >= MAX_FAILED_LOGINS {
        let exp = u32::try_from(failures - MAX_FAILED_LOGINS)
            .unwrap_or(u32::MAX)
            .min(6);
        let minutes = 2_i64.pow(exp).min(MAX_LOCK_MINUTES);
        sqlx::query("UPDATE users SET locked_until = $2 WHERE id = $1")
            .bind(id)
            .bind(Utc::now() + Duration::minutes(minutes))
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Lève le verrouillage d'un compte (administration).
pub async fn unlock(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE users SET failed_logins = 0, locked_until = NULL WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Données affichées pour configurer une application d'authentification.
#[derive(Debug, Serialize)]
pub struct TotpSetup {
    pub uri: String,
    pub secret: String,
}

/// Prépare l'activation de la double authentification (secret en attente de confirmation).
pub async fn begin_totp(
    pool: &PgPool,
    secrets: &SecretBox,
    user: &User,
    issuer: &str,
) -> Result<TotpSetup> {
    let secret = totp::generate_secret();
    let setup = TotpSetup {
        uri: totp::provisioning_uri(&secret, issuer, &user.username)?,
        secret: totp::secret_base32(&secret),
    };
    sqlx::query("UPDATE users SET totp_pending = $2 WHERE id = $1")
        .bind(user.id)
        .bind(secrets.seal(&secret)?)
        .execute(pool)
        .await?;
    Ok(setup)
}

/// Active la double authentification si `code` est valide pour le secret en attente.
pub async fn confirm_totp(
    pool: &PgPool,
    secrets: &SecretBox,
    user_id: Uuid,
    code: &str,
) -> Result<bool> {
    let user = get(pool, user_id).await?;
    let Some(pending) = user.totp_pending else {
        return Err(Error::Validation(
            "aucune activation de double authentification en cours".into(),
        ));
    };
    let secret = secrets.open(&pending)?;
    let unix = u64::try_from(Utc::now().timestamp()).unwrap_or(0);
    let Some(step) = totp::verify(&secret, code, unix, None) else {
        return Ok(false);
    };
    sqlx::query(
        "UPDATE users SET totp_secret = totp_pending, totp_pending = NULL, totp_last_step = $2,
         updated_at = now() WHERE id = $1",
    )
    .bind(user_id)
    .bind(step)
    .execute(pool)
    .await?;
    Ok(true)
}

pub async fn disable_totp(pool: &PgPool, user_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_last_step = NULL,
         updated_at = now() WHERE id = $1",
    )
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiants() {
        assert_eq!(normalize_username("  Alice.B ").unwrap(), "alice.b");
        assert!(normalize_username("a").is_err());
        assert!(normalize_username("alice b").is_err());
        assert!(normalize_username("élise").is_err());
    }

    #[test]
    fn droits_par_role() {
        assert!(Role::Admin.can_write() && Role::Admin.is_admin());
        assert!(Role::Editor.can_write() && !Role::Editor.is_admin());
        assert!(!Role::Reader.can_write());
    }
}
