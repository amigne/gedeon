//! Comptes utilisateurs, rôles, authentification et double authentification.

use std::net::IpAddr;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use tokio::sync::{Semaphore, SemaphorePermit};
use uuid::Uuid;

use crate::audit::{self, Actor};
use crate::crypto::{Redacted, SecretBox, Slot, random_token, sha256};
use crate::{Error, Result, password, totp};

/// Échecs consécutifs tolérés avant verrouillage temporaire.
pub const MAX_FAILED_LOGINS: i32 = 5;
/// Durée maximale d'un verrouillage, en minutes.
const MAX_LOCK_MINUTES: i64 = 60;
/// Les échecs sont oubliés quand le dernier date de plus de 24 h.
const FAILURES_FORGOTTEN_AFTER_HOURS: i64 = 24;
/// Un appareil connu inutilisé depuis un an est oublié.
pub const KNOWN_DEVICE_DAYS: i64 = 365;
/// Durée de validité d'une activation de double authentification en attente.
const TOTP_PENDING_MINUTES: i64 = 10;
/// Codes faux tolérés avant abandon d'une activation en attente.
const TOTP_PENDING_MAX_FAILURES: i32 = 5;

/// Hachages et vérifications Argon2id simultanés (19 Mio de mémoire chacun) : sans
/// plafond, des centaines de connexions parallèles épuiseraient la mémoire.
static ARGON2_SLOTS: Semaphore = Semaphore::const_new(4);
/// Attente maximale d'une place pour une tentative de connexion (non authentifiée).
const ARGON2_LOGIN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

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
#[derive(Clone, FromRow)]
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
    // Colonnes ajoutées par une migration ultérieure : absentes d'une base en cours de
    // migration (tests de migration).
    #[sqlx(default)]
    pub last_failed_login_at: Option<DateTime<Utc>>,
    #[sqlx(default)]
    pub totp_pending_at: Option<DateTime<Utc>>,
    #[sqlx(default)]
    pub totp_pending_failures: i32,
    /// Langue de l'interface ; `None` : celle du navigateur.
    #[sqlx(default)]
    pub language: Option<String>,
    /// Period of the upcoming deadlines on the home page; `None`: never chosen.
    #[sqlx(default)]
    pub deadline_days: Option<i16>,
    pub password_changed_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// Écrit à la main : ni le haché du mot de passe ni les secrets TOTP (chiffrés)
// n'apparaissent dans une trace.
impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("User")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("role", &self.role)
            .field("password_hash", &Redacted(&self.password_hash))
            .field("totp_secret", &Redacted(&self.totp_secret))
            .field("totp_pending", &Redacted(&self.totp_pending))
            .field("totp_last_step", &self.totp_last_step)
            .field("disabled", &self.disabled)
            .field("failed_logins", &self.failed_logins)
            .field("locked_until", &self.locked_until)
            .field("password_changed_at", &self.password_changed_at)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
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
    pub language: Option<String>,
    pub deadline_days: Option<i16>,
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
            language: u.language.clone(),
            deadline_days: u.deadline_days,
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

/// Place pour un calcul Argon2. `wait` : attente maximale, au-delà de laquelle la
/// demande est refusée (« serveur occupé ») ; `None` : attente sans limite.
async fn argon2_slot(wait: Option<std::time::Duration>) -> Result<SemaphorePermit<'static>> {
    let busy = || Error::RateLimited("serveur occupé, réessayez dans quelques secondes".into());
    match wait {
        None => ARGON2_SLOTS.acquire().await.map_err(|_| busy()),
        Some(w) => match tokio::time::timeout(w, ARGON2_SLOTS.acquire()).await {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(busy()),
        },
    }
}

async fn hash_blocking(password: String) -> Result<String> {
    let _slot = argon2_slot(None).await?;
    tokio::task::spawn_blocking(move || password::hash(&password)).await?
}

async fn verify_blocking(
    password: String,
    hash: Option<String>,
    wait: Option<std::time::Duration>,
) -> Result<bool> {
    let _slot = argon2_slot(wait).await?;
    Ok(tokio::task::spawn_blocking(move || match hash {
        Some(h) => password::verify(&password, &h),
        None => {
            password::verify_dummy(&password);
            false
        }
    })
    .await?)
}

#[derive(Clone, Deserialize)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: Role,
    pub password: String,
}

// Écrit à la main : le mot de passe n'apparaît jamais dans une trace.
impl std::fmt::Debug for NewUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewUser")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("role", &self.role)
            .field("password", &Redacted(&self.password))
            .finish()
    }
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

/// Langue de l'interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Fr,
    En,
}

impl Language {
    fn as_str(self) -> &'static str {
        match self {
            Language::Fr => "fr",
            Language::En => "en",
        }
    }
}

/// Enregistre la langue de l'interface ; `None` revient à celle du navigateur.
pub async fn set_language(pool: &PgPool, id: Uuid, language: Option<Language>) -> Result<()> {
    sqlx::query("UPDATE users SET language = $2 WHERE id = $1")
        .bind(id)
        .bind(language.map(Language::as_str))
        .execute(pool)
        .await?;
    Ok(())
}

/// Periods offered for the upcoming deadlines, in days (same list in the database and in the
/// interface).
const DEADLINE_PERIODS: [i16; 4] = [7, 30, 90, 365];

/// Saves the period of the upcoming deadlines (issue #366).
pub async fn set_deadline_days(pool: &PgPool, id: Uuid, days: i16) -> Result<()> {
    if !DEADLINE_PERIODS.contains(&days) {
        return Err(Error::Validation(
            "période des échéances : 7, 30, 90 ou 365 jours".into(),
        ));
    }
    sqlx::query("UPDATE users SET deadline_days = $2 WHERE id = $1")
        .bind(id)
        .bind(days)
        .execute(pool)
        .await?;
    Ok(())
}

/// Remplace le mot de passe, lève un éventuel verrouillage et ferme les sessions du
/// compte, sauf `keep` (celle qui change le mot de passe) : tout ou rien (issue #165).
pub async fn set_password(
    pool: &PgPool,
    id: Uuid,
    new_password: String,
    keep: Option<Uuid>,
) -> Result<()> {
    let user = get(pool, id).await?;
    password::validate(&new_password, &user.username)?;
    let hash = hash_blocking(new_password).await?;
    let mut tx = pool.begin().await?;
    // Première requête : verrouille le compte. Une connexion en cours avec l'ancien mot de
    // passe a déjà créé sa session, fermée ci-dessous, ou sera refusée (voir
    // `sessions::create`).
    sqlx::query(
        "UPDATE users SET password_hash = $2, password_changed_at = now(), failed_logins = 0,
         locked_until = NULL, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    // Appareils connus et échecs oubliés, comme les sessions (issue #60).
    sqlx::query("DELETE FROM known_devices WHERE user_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM login_failures WHERE user_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    crate::sessions::delete_for_user(&mut *tx, id, keep).await?;
    tx.commit().await?;
    Ok(())
}

/// Vérifie le mot de passe actuel d'un compte (changement de mot de passe, désactivation 2FA…).
pub async fn check_password(user: &User, password: &str) -> Result<bool> {
    verify_blocking(password.to_owned(), Some(user.password_hash.clone()), None).await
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

/// Contexte d'une tentative de connexion.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoginContext<'a> {
    /// Jeton du cookie « appareil connu » présenté par le navigateur.
    pub device: Option<&'a str>,
    /// Adresse du client (journal d'audit).
    pub ip: Option<IpAddr>,
}

/// Verrou propre à un appareil connu.
#[derive(Debug, FromRow)]
struct DeviceState {
    locked_until: Option<DateTime<Utc>>,
}

/// Origine d'un essai pour le compteur d'échecs hors appareil connu : adresse IPv4,
/// préfixe /64 d'une adresse IPv6 (un hôte peut changer d'adresse dans son /64), ou
/// « - » sans adresse connue.
fn failure_source(ip: Option<IpAddr>) -> String {
    match ip {
        None => "-".into(),
        Some(IpAddr::V4(v4)) => v4.to_string(),
        Some(IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => format!(
                "{}/64",
                std::net::Ipv6Addr::from_bits(v6.to_bits() & !((1u128 << 64) - 1))
            ),
        },
    }
}

/// Le navigateur présente-t-il un jeton d'appareil connu du compte `username` ?
/// (Dispense de la limitation par adresse, voir le serveur web.)
pub async fn is_known_device(pool: &PgPool, username: &str, token: Option<&str>) -> Result<bool> {
    let Some(h) = device_hash(token) else {
        return Ok(false);
    };
    let Ok(username) = normalize_username(username) else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM known_devices k JOIN users u ON u.id = k.user_id
                        WHERE k.token_hash = $1 AND u.username = $2 AND NOT u.disabled)",
    )
    .bind(h.as_slice())
    .bind(username)
    .fetch_one(pool)
    .await?)
}

/// Empreinte d'un jeton d'appareil plausible (les autres valeurs sont ignorées).
fn device_hash(token: Option<&str>) -> Option<[u8; 32]> {
    token
        .filter(|t| (16..=128).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_graphic()))
        .map(|t| sha256(t.as_bytes()))
}

pub async fn authenticate(
    pool: &PgPool,
    secrets: &SecretBox,
    username: &str,
    password: &str,
    totp_code: Option<&str>,
    ctx: LoginContext<'_>,
) -> Result<Login> {
    let user = find_by_username(pool, username).await?;
    // Le mot de passe est toujours vérifié (y compris pour un compte inconnu,
    // désactivé ou verrouillé) afin que la durée de réponse soit identique.
    let password_ok = verify_blocking(
        password.to_owned(),
        user.as_ref().map(|u| u.password_hash.clone()),
        Some(ARGON2_LOGIN_WAIT),
    )
    .await?;
    let Some(user) = user else {
        return Ok(Login::Failed);
    };
    // Appareil déjà connecté avec succès à ce compte : seul son propre verrou compte,
    // si bien que des essais venus d'ailleurs ne bloquent pas l'utilisateur.
    let device = match device_hash(ctx.device) {
        Some(h) => sqlx::query_as::<_, DeviceState>(
            "SELECT locked_until FROM known_devices WHERE token_hash = $1 AND user_id = $2",
        )
        .bind(h.as_slice())
        .bind(user.id)
        .fetch_optional(pool)
        .await?
        .map(|d| (h, d)),
        None => None,
    };
    let now = Utc::now();
    // Hors appareil connu : verrou propre à l'adresse d'origine (issue #60), et non à
    // tout le compte. Un inconnu qui multiplie les essais ne bloque que lui-même.
    let source = failure_source(ctx.ip);
    let locked_until = match &device {
        Some((_, d)) => d.locked_until,
        None => sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
            "SELECT locked_until FROM login_failures WHERE user_id = $1 AND source = $2",
        )
        .bind(user.id)
        .bind(&source)
        .fetch_optional(pool)
        .await?
        .flatten(),
    };
    if user.disabled || locked_until.is_some_and(|t| t > now) {
        return Ok(Login::Failed);
    }
    let device_hash = device.as_ref().map(|(h, _)| *h);
    if !password_ok {
        register_failure(pool, &user, device_hash, ctx.ip).await?;
        return Ok(Login::Failed);
    }

    if let Some(sealed) = &user.totp_secret {
        let Some(code) = totp_code.filter(|c| !c.trim().is_empty()) else {
            return Ok(Login::TotpRequired);
        };
        let accepted = consume_totp(pool, secrets, &user, sealed, code, now).await?;
        if !accepted {
            register_failure(pool, &user, device_hash, ctx.ip).await?;
            return Ok(Login::Failed);
        }
    }

    sqlx::query(
        "UPDATE users SET failed_logins = 0, locked_until = NULL, last_failed_login_at = NULL
         WHERE id = $1",
    )
    .bind(user.id)
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM login_failures WHERE user_id = $1 AND source = $2")
        .bind(user.id)
        .bind(&source)
        .execute(pool)
        .await?;
    if let Some(h) = device_hash {
        sqlx::query(
            "UPDATE known_devices SET failed_logins = 0, locked_until = NULL,
             last_failed_at = NULL WHERE token_hash = $1 AND user_id = $2",
        )
        .bind(h.as_slice())
        .bind(user.id)
        .execute(pool)
        .await?;
    }
    Ok(Login::Success(Box::new(user)))
}

/// Enregistre ce navigateur comme appareil connu du compte, après une connexion
/// réussie. Retourne le jeton à (re)placer dans le cookie : celui présenté s'il est
/// valide, sinon un nouveau.
pub async fn remember_device(pool: &PgPool, user_id: Uuid, token: Option<&str>) -> Result<String> {
    // Jeton repris seulement s'il est déjà connu pour ce compte : un jeton choisi par
    // un tiers (cookie posé chez la victime) n'est jamais adopté (issue #60).
    let known = match device_hash(token) {
        Some(h) => sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM known_devices WHERE token_hash = $1 AND user_id = $2)",
        )
        .bind(h.as_slice())
        .bind(user_id)
        .fetch_one(pool)
        .await?,
        None => false,
    };
    let token = match token.filter(|_| known) {
        Some(t) => t.to_owned(),
        None => random_token(),
    };
    sqlx::query(
        "INSERT INTO known_devices (token_hash, user_id) VALUES ($1, $2)
         ON CONFLICT (token_hash, user_id) DO UPDATE SET last_used_at = now()",
    )
    .bind(sha256(token.as_bytes()).as_slice())
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(token)
}

/// Oublie les appareils inutilisés depuis plus d'un an (tâche périodique).
pub async fn purge_known_devices(pool: &PgPool) -> Result<u64> {
    // Échecs par adresse oubliés 24 h après le dernier, verrou levé.
    sqlx::query(
        "DELETE FROM login_failures WHERE last_failed_at < $1
           AND (locked_until IS NULL OR locked_until < now())",
    )
    .bind(Utc::now() - Duration::hours(FAILURES_FORGOTTEN_AFTER_HOURS))
    .execute(pool)
    .await?;
    Ok(
        sqlx::query("DELETE FROM known_devices WHERE last_used_at < $1")
            .bind(Utc::now() - Duration::days(KNOWN_DEVICE_DAYS))
            .execute(pool)
            .await?
            .rows_affected(),
    )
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
    let secret = secrets.open(sealed, Slot::TotpSecret(user.id))?;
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

/// Durée du verrouillage après `failures` échecs : aucun sous le seuil, puis 1, 2,
/// 4… minutes, au plus une heure.
fn lock_minutes(failures: i32) -> Option<i64> {
    if failures < MAX_FAILED_LOGINS {
        return None;
    }
    let exp = u32::try_from(failures - MAX_FAILED_LOGINS)
        .unwrap_or(u32::MAX)
        .min(6);
    Some(2_i64.pow(exp).min(MAX_LOCK_MINUTES))
}

/// Compte un échec, pour l'appareil connu s'il y en a un, sinon pour le couple (compte,
/// adresse d'origine). Les échecs sont oubliés 24 h après le dernier. Au-delà du
/// seuil, verrouille (l'appareil, ou le compte pour cette adresse) pour une durée
/// croissante et l'inscrit au journal d'audit.
async fn register_failure(
    pool: &PgPool,
    user: &User,
    device: Option<[u8; 32]>,
    ip: Option<IpAddr>,
) -> Result<()> {
    let forget = Utc::now() - Duration::hours(FAILURES_FORGOTTEN_AFTER_HOURS);
    let failures: i32 = match device {
        Some(h) => {
            sqlx::query_scalar(
                "UPDATE known_devices SET last_failed_at = now(),
                   failed_logins = CASE WHEN last_failed_at < $3 THEN 1 ELSE failed_logins + 1 END
                 WHERE token_hash = $1 AND user_id = $2 RETURNING failed_logins",
            )
            .bind(h.as_slice())
            .bind(user.id)
            .bind(forget)
            .fetch_one(pool)
            .await?
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO login_failures (user_id, source, failed_logins) VALUES ($1, $2, 1)
                 ON CONFLICT (user_id, source) DO UPDATE SET last_failed_at = now(),
                   failed_logins = CASE WHEN login_failures.last_failed_at < $3 THEN 1
                                        ELSE login_failures.failed_logins + 1 END
                 RETURNING failed_logins",
            )
            .bind(user.id)
            .bind(failure_source(ip))
            .bind(forget)
            .fetch_one(pool)
            .await?
        }
    };
    let Some(minutes) = lock_minutes(failures) else {
        return Ok(());
    };
    let until = Utc::now() + Duration::minutes(minutes);
    match device {
        Some(h) => {
            sqlx::query(
                "UPDATE known_devices SET locked_until = $3 WHERE token_hash = $1 AND user_id = $2",
            )
            .bind(h.as_slice())
            .bind(user.id)
            .bind(until)
            .execute(pool)
            .await?;
        }
        None => {
            sqlx::query(
                "UPDATE login_failures SET locked_until = $3 WHERE user_id = $1 AND source = $2",
            )
            .bind(user.id)
            .bind(failure_source(ip))
            .bind(until)
            .execute(pool)
            .await?;
            // Affichage seulement (« verrouillé » dans l'administration) : le verrou
            // ne porte que sur l'adresse d'origine.
            sqlx::query(
                "UPDATE users SET locked_until = $2, failed_logins = $3,
                 last_failed_login_at = now() WHERE id = $1",
            )
            .bind(user.id)
            .bind(until)
            .bind(failures)
            .execute(pool)
            .await?;
        }
    }
    let actor = Actor {
        ip,
        ..Actor::default()
    };
    audit::record(
        pool,
        &actor,
        if device.is_some() {
            "auth.device_locked"
        } else {
            "auth.account_locked"
        },
        Some(&user.username),
        json!({ "failures": failures, "minutes": minutes, "source": failure_source(ip) }),
    )
    .await?;
    Ok(())
}

/// Lève le verrouillage d'un compte (administration).
pub async fn unlock(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE users SET failed_logins = 0, locked_until = NULL, last_failed_login_at = NULL
         WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    sqlx::query(
        "UPDATE known_devices SET failed_logins = 0, locked_until = NULL, last_failed_at = NULL
         WHERE user_id = $1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM login_failures WHERE user_id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Données affichées pour configurer une application d'authentification.
#[derive(Serialize)]
pub struct TotpSetup {
    pub uri: String,
    pub secret: String,
}

// Écrit à la main : le secret (aussi présent dans l'URI) n'apparaît jamais dans une trace.
impl std::fmt::Debug for TotpSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TotpSetup")
            .field("uri", &Redacted(&self.uri))
            .field("secret", &Redacted(&self.secret))
            .finish()
    }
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
    sqlx::query(
        "UPDATE users SET totp_pending = $2, totp_pending_at = now(), totp_pending_failures = 0
         WHERE id = $1",
    )
    .bind(user.id)
    .bind(secrets.seal(&secret, Slot::TotpPending(user.id))?)
    .execute(pool)
    .await?;
    Ok(setup)
}

/// Active la double authentification si `code` est valide pour le secret en attente.
/// L'activation en attente expire au bout de 10 minutes et est abandonnée après
/// 5 codes faux : il faut alors la recommencer (mot de passe redemandé).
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
    let expired = user
        .totp_pending_at
        .is_none_or(|t| Utc::now() - t > Duration::minutes(TOTP_PENDING_MINUTES));
    if expired {
        abandon_totp(pool, user_id).await?;
        return Err(Error::Validation(
            "activation de la double authentification expirée : recommencez".into(),
        ));
    }
    let secret = secrets.open(&pending, Slot::TotpPending(user_id))?;
    let unix = u64::try_from(Utc::now().timestamp()).unwrap_or(0);
    let Some(step) = totp::verify(&secret, code, unix, None) else {
        let failures: i32 = sqlx::query_scalar(
            "UPDATE users SET totp_pending_failures = totp_pending_failures + 1
             WHERE id = $1 RETURNING totp_pending_failures",
        )
        .bind(user_id)
        .fetch_one(pool)
        .await?;
        if failures >= TOTP_PENDING_MAX_FAILURES {
            abandon_totp(pool, user_id).await?;
            return Err(Error::Validation(
                "trop de codes faux : activation de la double authentification annulée, \
                 recommencez"
                    .into(),
            ));
        }
        return Ok(false);
    };
    // Rechiffré pour sa nouvelle colonne : le chiffré est lié à son emplacement.
    sqlx::query(
        "UPDATE users SET totp_secret = $3, totp_pending = NULL, totp_last_step = $2,
         totp_pending_at = NULL, totp_pending_failures = 0, updated_at = now() WHERE id = $1",
    )
    .bind(user_id)
    .bind(step)
    .bind(secrets.seal(&secret, Slot::TotpSecret(user_id))?)
    .execute(pool)
    .await?;
    Ok(true)
}

/// Abandonne une activation de double authentification en attente.
async fn abandon_totp(pool: &PgPool, user_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE users SET totp_pending = NULL, totp_pending_at = NULL, totp_pending_failures = 0
         WHERE id = $1",
    )
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Retire la double authentification, à la demande de l'utilisateur lui-même.
pub async fn disable_totp(db: impl sqlx::PgExecutor<'_>, user_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_last_step = NULL,
         updated_at = now() WHERE id = $1",
    )
    .bind(user_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Retire la double authentification d'un compte et ferme toutes ses sessions, par un
/// administrateur (interface ou ligne de commande, issue #162).
pub async fn reset_totp(pool: &PgPool, user_id: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    disable_totp(&mut *tx, user_id).await?;
    crate::sessions::delete_for_user(&mut *tx, user_id, None).await?;
    tx.commit().await?;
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

    #[test]
    fn duree_du_verrouillage() {
        assert_eq!(lock_minutes(MAX_FAILED_LOGINS - 1), None);
        assert_eq!(lock_minutes(MAX_FAILED_LOGINS), Some(1));
        assert_eq!(lock_minutes(MAX_FAILED_LOGINS + 3), Some(8));
        assert_eq!(
            lock_minutes(MAX_FAILED_LOGINS + 100),
            Some(MAX_LOCK_MINUTES)
        );
    }

    #[test]
    fn jeton_d_appareil() {
        assert!(device_hash(None).is_none());
        assert!(device_hash(Some("court")).is_none());
        assert!(device_hash(Some(&"x".repeat(200))).is_none());
        assert!(device_hash(Some("jeton avec espace....")).is_none());
        assert!(device_hash(Some(&random_token())).is_some());
    }
}
