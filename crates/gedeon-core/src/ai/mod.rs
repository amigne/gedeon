//! Classification assistée par IA (F-60).
//!
//! Après l'OCR, le texte tronqué d'un document (jamais le fichier) est envoyé au
//! fournisseur choisi, avec le catalogue (catégories, champs, correspondants,
//! étiquettes). La réponse, validée strictement, complète les suggestions des règles
//! (qui priment) et passe par l'écran de revue : rien n'est appliqué sans validation.
//!
//! - Réglages (administrateurs) : activation, fournisseur, modèle, clé chiffrée par
//!   la clé maîtresse (jamais renvoyée ni journalisée), plafond mensuel, texte
//!   envoyé au plus, consignes supplémentaires.
//! - Plafond : avant chaque appel, son coût maximal est réservé ; l'appel n'a lieu
//!   que si le total reste sous le plafond, qui n'est donc jamais dépassé. Une fois
//!   atteint, plus aucun appel jusqu'au mois suivant (ou un plafond relevé).
//! - Suivi : appels, tokens et coût estimé par mois ; chaque envoi est journalisé
//!   (document, fournisseur, modèle, tokens), sans le texte.
//!
//! Seul Anthropic est implémenté ; Mistral, OpenAI et les services compatibles
//! OpenAI sont prévus (même interface : [`Request`], [`Reply`]).

mod anthropic;
pub mod backfill;
pub mod crop;
mod prompt;
#[cfg(test)]
mod real_test;
pub mod reread;

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::audit::{self, Actor};
use crate::config::AiConfig;
use crate::crypto::SecretBox;
use crate::suggest::Suggestions;
use crate::{Error, Result, catalog, documents, jobs};

pub use prompt::{INSTRUCTIONS, Proposal};

/// Niveau d'effort demandé au modèle : une classification n'a pas besoin de longue
/// réflexion (le défaut de Claude Haiku 5.5 serait `medium`).
pub const EFFORT: &str = "low";
/// Tokens de sortie au plus (réflexion comprise).
pub const MAX_TOKENS: u32 = 4096;
/// Propositions manuelles au plus par compte et par heure.
pub const MANUAL_PER_HOUR: i64 = 60;
/// Durée de vie d'une réservation : plus longue que l'appel le plus long (relecture :
/// 10 minutes, nouveaux essais compris). Au-delà, le processus a été interrompu
/// pendant l'appel : la réservation est comptée comme dépensée (voir `settle_expired`).
const RESERVATION_TTL_MINUTES: i32 = 60;

// --- Fournisseurs et modèles -------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Anthropic,
    Mistral,
    Openai,
    OpenaiCompatible,
}

impl Provider {
    pub const ALL: [Provider; 4] = [
        Provider::Anthropic,
        Provider::Mistral,
        Provider::Openai,
        Provider::OpenaiCompatible,
    ];

    fn as_str(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::Mistral => "mistral",
            Provider::Openai => "openai",
            Provider::OpenaiCompatible => "openai_compatible",
        }
    }

    fn parse(s: &str) -> Provider {
        Provider::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .unwrap_or(Provider::Anthropic)
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Anthropic => "Anthropic (Claude)",
            Provider::Mistral => "Mistral",
            Provider::Openai => "OpenAI",
            Provider::OpenaiCompatible => "Service compatible OpenAI",
        }
    }

    /// Fournisseur utilisable dans cette version.
    pub fn available(self) -> bool {
        self == Provider::Anthropic
    }
}

/// Modèle proposé, avec ses tarifs en dollars par million de tokens.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub input: f64,
    pub output: f64,
    /// Prix de la lecture du cache, en fraction du prix d'entrée.
    pub cache_read: f64,
    /// Au-delà de ce nombre de tokens d'entrée, tarif « long » (0 : aucun).
    pub long_from: u64,
    pub long_input: f64,
    pub long_output: f64,
}

/// Écriture dans le cache (5 minutes) : 1,25 fois le prix d'entrée.
const CACHE_WRITE: f64 = 1.25;

pub const MODELS: [Model; 3] = [
    Model {
        id: "claude-haiku-5-5",
        label: "Claude Haiku 5.5 (recommandé)",
        input: 0.10,
        output: 0.50,
        cache_read: 0.1,
        long_from: 100_000,
        long_input: 0.50,
        long_output: 2.50,
    },
    Model {
        id: "claude-sonnet-5-5",
        label: "Claude Sonnet 5.5",
        input: 2.0,
        output: 10.0,
        cache_read: 0.05,
        long_from: 0,
        long_input: 2.0,
        long_output: 10.0,
    },
    Model {
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5",
        input: 4.0,
        output: 20.0,
        cache_read: 0.05,
        long_from: 0,
        long_input: 4.0,
        long_output: 20.0,
    },
];

pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";

fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// Tokens d'un appel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
}

impl Model {
    /// Coût en micro-dollars (arrondi au supérieur). Le prix en $ par million de
    /// tokens est aussi le prix en micro-dollars par token.
    pub fn cost_micros(&self, u: &Usage) -> i64 {
        let prompt = u.input_tokens + u.cache_write_tokens + u.cache_read_tokens;
        let long = self.long_from > 0 && prompt > self.long_from;
        let (pin, pout) = if long {
            (self.long_input, self.long_output)
        } else {
            (self.input, self.output)
        };
        #[allow(clippy::cast_precision_loss)]
        let cost = u.input_tokens as f64 * pin
            + u.cache_write_tokens as f64 * pin * CACHE_WRITE
            + u.cache_read_tokens as f64 * pin * self.cache_read
            + u.output_tokens as f64 * pout;
        #[allow(clippy::cast_possible_truncation)]
        let micros = cost.ceil() as i64;
        micros
    }

    /// Coût maximal d'un appel : entrée majorée (un token par octet UTF-8 du
    /// prompt : un token couvre toujours au moins un octet, même pour un texte OCR
    /// bruité, des chiffres ou une écriture non latine ; tout en écriture de cache)
    /// et sortie au plafond.
    pub fn max_cost_micros(&self, prompt_bytes: usize) -> i64 {
        let input = prompt_bytes as u64 + 50;
        self.cost_micros(&Usage {
            cache_write_tokens: input,
            output_tokens: u64::from(MAX_TOKENS),
            ..Default::default()
        })
    }
}

// --- Interface commune aux fournisseurs -------------------------------------------

/// Demande de classification, indépendante du fournisseur.
pub struct Request<'a> {
    pub model: &'a str,
    /// Consignes fixes.
    pub instructions: &'a str,
    /// Catalogue et consignes de l'administrateur (préfixe mis en cache).
    pub catalog: &'a str,
    /// Document : date du jour, titre, texte.
    pub document: &'a str,
    pub schema: &'a serde_json::Value,
    pub max_tokens: u32,
    pub effort: &'a str,
    /// Images de pages (relecture, F-63) ; vide pour une classification.
    pub images: &'a [PageImage],
}

/// Image d'une page envoyée au fournisseur (JPEG produit par Gedeon, sans
/// métadonnées de l'original).
pub struct PageImage {
    pub label: String,
    pub jpeg: Vec<u8>,
}

pub enum Outcome {
    /// Réponse JSON (à valider).
    Answer(String),
    /// Le modèle a refusé (catégorie éventuelle).
    Refusal(Option<String>),
    /// Réponse coupée par la limite de tokens.
    MaxTokens,
}

pub struct Reply {
    pub usage: Usage,
    pub outcome: Outcome,
}

/// Échec d'un appel.
#[derive(Debug)]
pub enum Failure {
    /// Clé refusée (401, 403).
    Auth(String),
    /// Requête refusée, inutile de réessayer.
    Rejected(String),
    /// Service indisponible après plusieurs essais : réessayer plus tard.
    Unavailable(String),
    /// Réponse illisible (tokens consommés s'ils sont connus).
    Malformed(Option<Usage>, String),
    /// Requête partie sans réponse (délai dépassé) : elle a pu être traitée et
    /// facturée. Pas de nouvel essai automatique ; le coût maximal est compté.
    Uncertain(String),
}

impl Failure {
    fn message(&self) -> &str {
        match self {
            Failure::Auth(m)
            | Failure::Rejected(m)
            | Failure::Unavailable(m)
            | Failure::Uncertain(m)
            | Failure::Malformed(_, m) => m,
        }
    }
}

// --- Réglages ------------------------------------------------------------------------

#[derive(FromRow)]
struct Row {
    enabled: bool,
    provider: String,
    model: String,
    secret: Option<Vec<u8>>,
    monthly_budget_cents: i32,
    max_chars: i32,
    instructions: String,
    updated_at: Option<DateTime<Utc>>,
    reread_enabled: bool,
    backfill_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderInfo {
    pub id: Provider,
    pub label: &'static str,
    pub available: bool,
}

/// Réglages présentés aux administrateurs (sans la clé).
#[derive(Debug, Clone, Serialize)]
pub struct Settings {
    pub enabled: bool,
    pub provider: Provider,
    pub model: String,
    pub has_key: bool,
    pub monthly_budget_cents: u32,
    pub max_chars: u32,
    pub instructions: String,
    pub updated_at: Option<DateTime<Utc>>,
    /// Relecture des pages par l'IA (F-63).
    pub reread_enabled: bool,
    /// Reprise du fonds migré par lots (F-62).
    pub backfill_enabled: bool,
    pub providers: Vec<ProviderInfo>,
    pub models: Vec<Model>,
    pub effort: &'static str,
    pub max_tokens: u32,
}

impl From<&Row> for Settings {
    fn from(r: &Row) -> Self {
        Self {
            enabled: r.enabled,
            provider: Provider::parse(&r.provider),
            model: r.model.clone(),
            has_key: r.secret.is_some(),
            monthly_budget_cents: u32::try_from(r.monthly_budget_cents).unwrap_or(0),
            max_chars: u32::try_from(r.max_chars).unwrap_or(12_000),
            instructions: r.instructions.clone(),
            updated_at: r.updated_at,
            reread_enabled: r.reread_enabled,
            backfill_enabled: r.backfill_enabled,
            providers: Provider::ALL
                .into_iter()
                .map(|p| ProviderInfo {
                    id: p,
                    label: p.label(),
                    available: p.available(),
                })
                .collect(),
            models: MODELS.to_vec(),
            effort: EFFORT,
            max_tokens: MAX_TOKENS,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsInput {
    pub enabled: bool,
    pub provider: Provider,
    pub model: String,
    /// Absente : inchangée.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Efface la clé enregistrée.
    #[serde(default)]
    pub clear_key: bool,
    pub monthly_budget_cents: u32,
    pub max_chars: u32,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub reread_enabled: bool,
    #[serde(default)]
    pub backfill_enabled: bool,
}

async fn row(pool: &PgPool) -> Result<Row> {
    Ok(sqlx::query_as::<_, Row>(
        "SELECT enabled, provider, model, secret, monthly_budget_cents, max_chars,
                instructions, updated_at, reread_enabled, backfill_enabled FROM ai_settings",
    )
    .fetch_one(pool)
    .await?)
}

pub async fn settings(pool: &PgPool) -> Result<Settings> {
    Ok(Settings::from(&row(pool).await?))
}

pub async fn save(pool: &PgPool, secrets: &SecretBox, input: &SettingsInput) -> Result<Settings> {
    let current = row(pool).await?;
    if !input.provider.available() {
        return Err(Error::Validation(format!(
            "le fournisseur « {} » n'est pas encore disponible",
            input.provider.label()
        )));
    }
    if model(&input.model).is_none() {
        return Err(Error::Validation(format!(
            "modèle inconnu : « {} »",
            input.model
        )));
    }
    if input.monthly_budget_cents > 1_000_000 {
        return Err(Error::Validation(
            "plafond mensuel : 10 000 $ au plus".into(),
        ));
    }
    if !(1000..=100_000).contains(&input.max_chars) {
        return Err(Error::Validation(
            "texte envoyé par document : de 1 000 à 100 000 caractères".into(),
        ));
    }
    let instructions = input.instructions.trim();
    if instructions.chars().count() > 500 {
        return Err(Error::Validation(
            "consignes supplémentaires : 500 caractères au plus".into(),
        ));
    }
    let secret = match (input.clear_key, input.api_key.as_deref()) {
        (true, _) => None,
        (false, Some(k)) => {
            let k = k.trim();
            if k.len() < 10
                || k.len() > 500
                || k.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(Error::Validation("clé d'API invalide".into()));
            }
            Some(secrets.seal(k.as_bytes())?)
        }
        (false, None) => current.secret,
    };
    if (input.enabled || input.reread_enabled || input.backfill_enabled) && secret.is_none() {
        return Err(Error::Validation(
            "indiquez la clé d'API pour activer les fonctions d'IA".into(),
        ));
    }
    let budget = i32::try_from(input.monthly_budget_cents).unwrap_or(0);
    sqlx::query(
        "UPDATE ai_settings SET
            enabled_at = CASE WHEN NOT $1 THEN NULL WHEN enabled THEN enabled_at ELSE now() END,
            enabled = $1, provider = $2, model = $3, secret = $4,
            monthly_budget_cents = $5, max_chars = $6, instructions = $7, updated_at = now(),
            reread_enabled = $8, backfill_enabled = $9",
    )
    .bind(input.enabled)
    .bind(input.provider.as_str())
    .bind(&input.model)
    .bind(secret)
    .bind(budget)
    .bind(i32::try_from(input.max_chars).unwrap_or(12_000))
    .bind(instructions)
    .bind(input.reread_enabled)
    .bind(input.backfill_enabled)
    .execute(pool)
    .await?;
    // Plafond relevé : la suspension du mois en cours est levée.
    if budget > current.monthly_budget_cents {
        sqlx::query("UPDATE ai_usage SET capped_at = NULL WHERE month = $1")
            .bind(current_month())
            .execute(pool)
            .await?;
    }
    settings(pool).await
}

// --- Consommation ----------------------------------------------------------------

/// Mois civil en cours dans le fuseau de l'instance (variable TZ), `AAAA-MM`.
pub fn current_month() -> String {
    chrono::Local::now().format("%Y-%m").to_string()
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct MonthUsage {
    pub month: String,
    pub calls: i32,
    pub failures: i32,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_write_tokens: i64,
    pub cache_read_tokens: i64,
    pub cost_micros: i64,
    pub capped_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageReport {
    pub month: String,
    pub budget_micros: i64,
    pub spent_micros: i64,
    pub capped: bool,
    /// Douze derniers mois ayant eu des appels, du plus récent au plus ancien.
    pub months: Vec<MonthUsage>,
}

pub async fn usage(pool: &PgPool) -> Result<UsageReport> {
    let months = sqlx::query_as::<_, MonthUsage>(
        "SELECT month, calls, failures, input_tokens, output_tokens, cache_write_tokens,
                cache_read_tokens, cost_micros, capped_at
         FROM ai_usage ORDER BY month DESC LIMIT 12",
    )
    .fetch_all(pool)
    .await?;
    let month = current_month();
    let cur = months.iter().find(|m| m.month == month);
    let s = row(pool).await?;
    Ok(UsageReport {
        budget_micros: i64::from(s.monthly_budget_cents) * 10_000,
        spent_micros: cur.map_or(0, |m| m.cost_micros),
        capped: cur.is_some_and(|m| m.capped_at.is_some()),
        month,
        months,
    })
}

/// Plafond atteint pour le mois en cours.
pub async fn capped(pool: &PgPool) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM ai_usage WHERE month = $1 AND capped_at IS NOT NULL)",
    )
    .bind(current_month())
    .fetch_one(pool)
    .await?)
}

/// Réservations expirées : le processus s'est arrêté pendant l'appel, qui a pu être
/// facturé. Leur coût maximal est compté comme dépensé (prudence) au lieu d'être
/// oublié. À appeler sous le verrou du budget.
pub(super) async fn settle_expired(tx: &mut sqlx::PgConnection) -> Result<()> {
    let expired: Vec<(String, i64)> = sqlx::query_as(
        "DELETE FROM ai_reservations WHERE created_at < now() - make_interval(mins => $1)
         RETURNING month, cost_micros",
    )
    .bind(RESERVATION_TTL_MINUTES)
    .fetch_all(&mut *tx)
    .await?;
    for (month, cost) in expired {
        tracing::warn!(
            mois = month,
            cout_micros = cost,
            "réservation de l'IA jamais régularisée (arrêt pendant un appel) : comptée comme dépensée"
        );
        sqlx::query(
            "INSERT INTO ai_usage (month, calls, failures, cost_micros) VALUES ($1, 1, 1, $2)
             ON CONFLICT (month) DO UPDATE SET calls = ai_usage.calls + 1,
                failures = ai_usage.failures + 1,
                cost_micros = ai_usage.cost_micros + EXCLUDED.cost_micros",
        )
        .bind(&month)
        .bind(cost)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Réserve le coût maximal d'un appel. `None` : plafond atteint (le mois est alors
/// marqué comme suspendu). Si seules les réservations en cours (appels, lots non
/// relevés) empêchent l'appel, erreur passagère sans suspendre le mois : elles
/// seront régularisées au coût réel, souvent bien plus bas.
async fn reserve(pool: &PgPool, month: &str, cost: i64, budget: i64) -> Result<Option<Uuid>> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('gedeon:ai_budget'))")
        .execute(&mut *tx)
        .await?;
    settle_expired(&mut tx).await?;
    let (spent, capped): (i64, bool) = sqlx::query_as(
        "SELECT coalesce(max(cost_micros), 0), bool_or(capped_at IS NOT NULL) IS TRUE
         FROM ai_usage WHERE month = $1",
    )
    .bind(month)
    .fetch_one(&mut *tx)
    .await?;
    let reserved: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(cost_micros), 0)::bigint FROM ai_reservations
         WHERE month = $1 AND created_at > now() - make_interval(mins => $2)",
    )
    .bind(month)
    .bind(RESERVATION_TTL_MINUTES)
    .fetch_one(&mut *tx)
    .await?;
    // Lots en cours (jusqu'à 24 h) : leur coût maximal reste réservé jusqu'au relevé
    // des résultats.
    let batches: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(reserved_micros), 0)::bigint FROM ai_batches
         WHERE month = $1 AND status <> 'collected'",
    )
    .bind(month)
    .fetch_one(&mut *tx)
    .await?;
    let reserved = reserved + batches;
    if !capped && spent + cost <= budget && spent + reserved + cost > budget {
        tx.commit().await?;
        return Err(Error::RateLimited(
            "budget de l'IA momentanément réservé par des appels ou des lots en cours : \
             réessayez plus tard"
                .into(),
        ));
    }
    if capped || spent + reserved + cost > budget {
        sqlx::query(
            "INSERT INTO ai_usage (month, capped_at) VALUES ($1, now())
             ON CONFLICT (month) DO UPDATE SET capped_at = coalesce(ai_usage.capped_at, now())",
        )
        .bind(month)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(None);
    }
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO ai_reservations (id, month, cost_micros) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(month)
        .bind(cost)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Libère la réservation et ajoute la consommation réelle.
async fn record(
    pool: &PgPool,
    month: &str,
    reservation: Uuid,
    usage: Option<&Usage>,
    cost: i64,
    failed: bool,
) -> Result<()> {
    let u = usage.copied().unwrap_or_default();
    let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM ai_reservations WHERE id = $1")
        .bind(reservation)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO ai_usage (month, calls, failures, input_tokens, output_tokens,
                               cache_write_tokens, cache_read_tokens, cost_micros)
         VALUES ($1, 1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (month) DO UPDATE SET
            calls = ai_usage.calls + 1,
            failures = ai_usage.failures + EXCLUDED.failures,
            input_tokens = ai_usage.input_tokens + EXCLUDED.input_tokens,
            output_tokens = ai_usage.output_tokens + EXCLUDED.output_tokens,
            cache_write_tokens = ai_usage.cache_write_tokens + EXCLUDED.cache_write_tokens,
            cache_read_tokens = ai_usage.cache_read_tokens + EXCLUDED.cache_read_tokens,
            cost_micros = ai_usage.cost_micros + EXCLUDED.cost_micros",
    )
    .bind(month)
    .bind(i32::from(failed))
    .bind(n(u.input_tokens))
    .bind(n(u.output_tokens))
    .bind(n(u.cache_write_tokens))
    .bind(n(u.cache_read_tokens))
    .bind(cost)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

// --- Classification -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Après l'OCR, par le worker.
    Auto,
    /// Action « Proposer un classement par l'IA » sur la fiche.
    Manual,
}

/// Résultat d'une proposition.
#[derive(Debug, Clone, Serialize)]
pub struct Classified {
    pub proposal: Proposal,
    pub usage: Usage,
    pub cost_micros: i64,
}

/// Client de classification (worker et serveur web).
#[derive(Clone)]
pub struct Ai {
    secrets: SecretBox,
    anthropic: anthropic::Anthropic,
}

/// Erreur d'une classification ; `transient` : un nouvel essai plus tard peut réussir.
struct Attempt {
    error: Error,
    transient: bool,
}

impl From<Error> for Attempt {
    fn from(error: Error) -> Self {
        Attempt {
            error,
            transient: true,
        }
    }
}

impl From<sqlx::Error> for Attempt {
    fn from(e: sqlx::Error) -> Self {
        Error::from(e).into()
    }
}

impl Ai {
    pub fn new(secrets: SecretBox, cfg: &AiConfig) -> Result<Self> {
        Ok(Self {
            secrets,
            anthropic: anthropic::Anthropic {
                http: crate::http::client(
                    Duration::from_secs(cfg.timeout_secs),
                    Some(Duration::from_secs(cfg.timeout_secs)),
                    crate::http::Redirects::None,
                )?,
                base_url: cfg.anthropic_url.clone(),
                retry_base: Duration::from_secs(2),
            },
        })
    }

    /// Délai initial entre deux essais (tests).
    pub fn with_retry_base(mut self, d: Duration) -> Self {
        self.anthropic.retry_base = d;
        self
    }

    fn key(&self, r: &Row) -> Result<String> {
        let sealed = r
            .secret
            .as_deref()
            .ok_or_else(|| Error::Validation("aucune clé d'API enregistrée".into()))?;
        String::from_utf8(self.secrets.open(sealed)?)
            .map_err(|_| Error::Crypto("clé d'API illisible".into()))
    }

    /// Test de connexion : la clé et le modèle sont-ils acceptés ? (sans coût)
    pub async fn test(&self, pool: &PgPool) -> Result<()> {
        let r = row(pool).await?;
        let key = self.key(&r)?;
        match Provider::parse(&r.provider) {
            Provider::Anthropic => self
                .anthropic
                .check(&key, &r.model)
                .await
                .map_err(|f| Error::Ai(f.message().to_owned())),
            p => Err(Error::Validation(format!(
                "le fournisseur « {} » n'est pas encore disponible",
                p.label()
            ))),
        }
    }

    /// Propose un classement pour un document et l'ajoute à ses suggestions.
    pub async fn classify(
        &self,
        pool: &PgPool,
        id: Uuid,
        trigger: Trigger,
        actor: &Actor,
    ) -> Result<Classified> {
        self.attempt(pool, id, trigger, actor)
            .await
            .map_err(|a| a.error)
    }

    /// Tâche du worker : erreurs définitives notées sur le document (pas de nouvel
    /// essai), erreurs passagères renvoyées (nouvel essai différé par la file).
    pub async fn run_job(&self, pool: &PgPool, id: Uuid) -> Result<()> {
        if !wants_auto(pool, id).await? {
            return Ok(());
        }
        let actor = Actor {
            user_id: None,
            username: None,
            ip: None,
        };
        match self.attempt(pool, id, Trigger::Auto, &actor).await {
            Ok(_) => Ok(()),
            Err(Attempt {
                error,
                transient: true,
            }) => Err(error),
            Err(Attempt { error, .. }) => {
                tracing::info!(document = %id, erreur = %error, "pas de proposition de l'IA");
                Ok(())
            }
        }
    }

    async fn attempt(
        &self,
        pool: &PgPool,
        id: Uuid,
        trigger: Trigger,
        actor: &Actor,
    ) -> Result<Classified, Attempt> {
        let permanent = |e: Error| Attempt {
            error: e,
            transient: false,
        };
        let s = row(pool).await?;
        if !s.enabled {
            return Err(permanent(Error::Validation(
                "la classification par l'IA est désactivée".into(),
            )));
        }
        let provider = Provider::parse(&s.provider);
        let m = model(&s.model).ok_or_else(|| {
            permanent(Error::Validation(format!(
                "modèle inconnu : « {} »",
                s.model
            )))
        })?;
        let key = self.key(&s).map_err(permanent)?;

        let doc = documents::get(pool, id).await?;
        if doc.summary.deleted_at.is_some() {
            return Err(permanent(Error::Validation(
                "le document est dans la corbeille".into(),
            )));
        }
        if doc.content.trim().is_empty() {
            return Err(permanent(Error::Validation(
                "le document n'a pas de texte : rien à proposer".into(),
            )));
        }
        let pages = split_pages(&doc);

        let catalog = prompt::Catalog::build(
            catalog::list_categories(pool).await?,
            catalog::list_fields(pool).await?,
            catalog::list_correspondents(pool).await?,
            catalog::list_tags(pool).await?,
            &s.instructions,
        );
        let today = chrono::Local::now().date_naive();
        let (document, sent_chars) = prompt::document_text(
            &doc.summary.title,
            &doc.content,
            pages.is_some(),
            usize::try_from(s.max_chars).unwrap_or(12_000),
            today,
        );
        let schema = prompt::schema();
        let request = Request {
            model: m.id,
            instructions: INSTRUCTIONS,
            catalog: &catalog.text,
            document: &document,
            schema: &schema,
            max_tokens: MAX_TOKENS,
            effort: EFFORT,
            images: &[],
        };

        let month = current_month();
        let prompt_bytes =
            INSTRUCTIONS.len() + catalog.text.len() + document.len() + schema.to_string().len();
        let budget = i64::from(s.monthly_budget_cents) * 10_000;
        let max_cost = m.max_cost_micros(prompt_bytes);
        let Some(reservation) = reserve(pool, &month, max_cost, budget).await? else {
            return Err(permanent(Error::RateLimited(
                "plafond mensuel de dépense de l'IA atteint : plus de proposition jusqu'au \
                 mois prochain (un administrateur peut relever le plafond dans Paramètres)"
                    .into(),
            )));
        };

        let result = match provider {
            Provider::Anthropic => self.anthropic.classify(&key, &request).await,
            p => Err(Failure::Rejected(format!(
                "le fournisseur « {} » n'est pas encore disponible",
                p.label()
            ))),
        };

        // Validation stricte de la réponse, avant d'en noter l'issue.
        let parsed = match &result {
            Ok(Reply {
                outcome: Outcome::Answer(a),
                ..
            }) => Some(prompt::parse(&catalog, a, pages, today)),
            _ => None,
        };
        // Consommation et journal, quelle que soit l'issue.
        let (usage, outcome_label) = match &result {
            Ok(r) => (
                Some(r.usage),
                match &r.outcome {
                    Outcome::Answer(_) if matches!(parsed, Some(Err(_))) => "malformed",
                    Outcome::Answer(_) => "answer",
                    Outcome::Refusal(_) => "refusal",
                    Outcome::MaxTokens => "max_tokens",
                },
            ),
            Err(Failure::Malformed(u, _)) => (*u, "malformed"),
            Err(Failure::Auth(_)) => (None, "auth_error"),
            Err(Failure::Rejected(_)) => (None, "rejected"),
            Err(Failure::Unavailable(_)) => (None, "unavailable"),
            Err(Failure::Uncertain(_)) => (None, "uncertain"),
        };
        // Issue incertaine : le coût maximal réservé est compté, par prudence.
        let cost = match &result {
            Err(Failure::Uncertain(_)) => max_cost,
            _ => usage.as_ref().map_or(0, |u| m.cost_micros(u)),
        };
        record(
            pool,
            &month,
            reservation,
            usage.as_ref(),
            cost,
            outcome_label != "answer",
        )
        .await?;
        let u = usage.unwrap_or_default();
        audit::record(
            pool,
            actor,
            "ai.request",
            Some(&id.to_string()),
            json!({
                "provider": provider.as_str(),
                "model": m.id,
                "trigger": match trigger { Trigger::Auto => "auto", Trigger::Manual => "manual" },
                "outcome": outcome_label,
                "sent_chars": sent_chars,
                "input_tokens": u.input_tokens,
                "output_tokens": u.output_tokens,
                "cache_write_tokens": u.cache_write_tokens,
                "cache_read_tokens": u.cache_read_tokens,
                "cost_usd": format!("{:.6}", cost as f64 / 1e6),
            }),
        )
        .await?;

        match result {
            Ok(Reply {
                outcome: Outcome::Answer(_),
                ..
            }) => {}
            Ok(Reply {
                outcome: Outcome::Refusal(cat),
                ..
            }) => {
                let msg = format!(
                    "le modèle a refusé de traiter ce document{}",
                    cat.map(|c| format!(" (motif : {c})")).unwrap_or_default()
                );
                return Err(permanent(note_failure(pool, id, msg, true).await?));
            }
            Ok(Reply {
                outcome: Outcome::MaxTokens,
                ..
            }) => {
                return Err(permanent(
                    note_failure(
                        pool,
                        id,
                        "réponse incomplète (limite de longueur)".into(),
                        true,
                    )
                    .await?,
                ));
            }
            Err(Failure::Unavailable(msg)) => {
                return Err(Attempt {
                    error: note_failure(pool, id, msg, false).await?,
                    transient: true,
                });
            }
            Err(Failure::Malformed(_, msg)) => {
                return Err(permanent(note_failure(pool, id, msg, true).await?));
            }
            Err(f @ (Failure::Auth(_) | Failure::Rejected(_) | Failure::Uncertain(_))) => {
                return Err(permanent(
                    note_failure(pool, id, f.message().to_owned(), false).await?,
                ));
            }
        };

        let proposal = match parsed {
            Some(Ok(p)) => p,
            None => unreachable!("réponse traitée ci-dessus"),
            Some(Err(msg)) => {
                tracing::warn!(document = %id, erreur = %msg, "réponse de l'IA non conforme");
                return Err(permanent(
                    note_failure(
                        pool,
                        id,
                        "réponse non conforme au format attendu".into(),
                        true,
                    )
                    .await?,
                ));
            }
        };
        sqlx::query(
            "UPDATE documents SET ai_suggestions = $2, ai_suggested_at = now(), ai_error = NULL
             WHERE id = $1",
        )
        .bind(id)
        .bind(serde_json::to_value(&proposal).unwrap_or_default())
        .execute(pool)
        .await?;
        apply_to_suggestions(pool, id).await?;
        Ok(Classified {
            proposal,
            usage: u,
            cost_micros: cost,
        })
    }
}

/// Découpage possible : un seul PDF de plusieurs pages (nombre de pages).
fn split_pages(doc: &documents::Detail) -> Option<u32> {
    match doc.files.as_slice() {
        [f] if f.mime_type == "application/pdf" => f
            .page_count
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n >= 2),
        _ => None,
    }
}

/// Note l'échec sur le document. `done` : le document ne sera plus proposé
/// automatiquement (réponse obtenue mais inexploitable).
async fn note_failure(pool: &PgPool, id: Uuid, msg: String, done: bool) -> Result<Error> {
    sqlx::query(
        "UPDATE documents SET ai_error = $2,
            ai_suggested_at = CASE WHEN $3 THEN now() ELSE ai_suggested_at END
         WHERE id = $1",
    )
    .bind(id)
    .bind(&msg)
    .bind(done)
    .execute(pool)
    .await?;
    Ok(Error::Ai(msg))
}

const WHY: &str = "proposition de l'IA";

/// Retire des suggestions ce qui venait d'une proposition précédente de l'IA.
fn strip(s: &mut Suggestions) {
    let from_ai: Vec<String> = s
        .reasons
        .iter()
        .filter(|(_, v)| v.as_str() == WHY)
        .map(|(k, _)| k.clone())
        .collect();
    for k in from_ai {
        s.reasons.remove(&k);
        match k.as_str() {
            "category_id" => s.category_id = None,
            "correspondent_id" => s.correspondent_id = None,
            "new_correspondent" => s.new_correspondent = None,
            "document_date" => s.document_date = None,
            "tag_ids" => s.tag_ids.clear(),
            "split_after" => s.split_after.clear(),
            f => {
                if let Some(id) = f.strip_prefix("field:").and_then(|i| i.parse().ok()) {
                    s.fields.remove(&id);
                }
            }
        }
    }
}

/// Complète les suggestions par la proposition de l'IA, sans rien remplacer :
/// règles, correspondants reconnus et documents semblables priment.
pub fn merge(s: &mut Suggestions, p: &Proposal) {
    strip(s);
    let why = |s: &mut Suggestions, k: &str| {
        s.reasons.entry(k.to_owned()).or_insert_with(|| WHY.into());
    };
    if s.category_id.is_none() && p.category_id.is_some() {
        s.category_id = p.category_id;
        why(s, "category_id");
    }
    if s.correspondent_id.is_none() {
        if p.correspondent_id.is_some() {
            s.correspondent_id = p.correspondent_id;
            s.new_correspondent = None;
            why(s, "correspondent_id");
        } else if s.new_correspondent.is_none() && p.new_correspondent.is_some() {
            s.new_correspondent.clone_from(&p.new_correspondent);
            why(s, "new_correspondent");
        }
    }
    if s.document_date.is_none() && p.document_date.is_some() {
        s.document_date = p.document_date;
        why(s, "document_date");
    }
    for (f, v) in &p.fields {
        if !s.fields.contains_key(f) {
            s.fields.insert(*f, v.clone());
            why(s, &format!("field:{f}"));
        }
    }
    let before = s.tag_ids.len();
    for t in &p.tag_ids {
        if !s.tag_ids.contains(t) {
            s.tag_ids.push(*t);
        }
    }
    if s.tag_ids.len() > before {
        why(s, "tag_ids");
    }
    if s.split_after.is_empty() && !p.split_after.is_empty() {
        s.split_after.clone_from(&p.split_after);
        why(s, "split_after");
    }
}

/// Fusionne la proposition enregistrée dans les suggestions du document (après la
/// proposition, ou après un retraitement qui a recalculé les suggestions).
pub async fn apply_to_suggestions(pool: &PgPool, id: Uuid) -> Result<()> {
    // Écriture conditionnelle (voir `documents::replace_suggestions`) : une mise à
    // jour concurrente (voisins de la recherche par le sens) n'est pas écrasée.
    for _ in 0..5 {
        let row: Option<(serde_json::Value, serde_json::Value)> = sqlx::query_as(
            "SELECT coalesce(suggestions, '{}'::jsonb), ai_suggestions FROM documents
             WHERE id = $1 AND ai_suggestions IS NOT NULL AND status <> 'filed'
               AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(pool)
        .await?;
        let Some((current, ai)) = row else {
            return Ok(());
        };
        let mut s: Suggestions = serde_json::from_value(current.clone()).unwrap_or_default();
        let Ok(p) = serde_json::from_value::<Proposal>(ai) else {
            return Ok(());
        };
        merge(&mut s, &p);
        if documents::replace_suggestions(pool, id, &current, &s).await? {
            return Ok(());
        }
    }
    Ok(())
}

/// Le document doit-il recevoir une proposition automatique ? Seulement s'il est
/// arrivé depuis l'activation, à classer, jamais proposé, pas issu de la migration,
/// si les règles n'ont pas déjà tout trouvé et si le plafond n'est pas atteint.
pub async fn wants_auto(pool: &PgPool, id: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
            SELECT 1 FROM documents d, ai_settings s
            WHERE d.id = $1 AND s.enabled AND s.secret IS NOT NULL
              AND s.enabled_at IS NOT NULL AND d.created_at >= s.enabled_at
              AND d.status = 'inbox' AND d.deleted_at IS NULL
              AND d.ai_suggested_at IS NULL AND btrim(d.content) <> ''
              AND NOT EXISTS (SELECT 1 FROM document_tags dt JOIN tags t ON t.id = dt.tag_id
                              WHERE dt.document_id = d.id AND t.name = 'from:mayan')
              AND (d.suggestions->>'category_id' IS NULL
                   OR d.suggestions->>'correspondent_id' IS NULL
                   OR d.suggestions->>'document_date' IS NULL)
              AND NOT EXISTS (SELECT 1 FROM ai_usage u
                              WHERE u.month = $2 AND u.capped_at IS NOT NULL))",
    )
    .bind(id)
    .bind(current_month())
    .fetch_one(pool)
    .await?)
}

/// Après le traitement d'un document : fusion d'une proposition existante et mise
/// en file d'une proposition automatique si besoin.
pub async fn after_processing(pool: &PgPool, id: Uuid) -> Result<()> {
    apply_to_suggestions(pool, id).await?;
    if wants_auto(pool, id).await? {
        jobs::enqueue(pool, jobs::AI_CLASSIFY, id, jobs::PRIORITY_BACKGROUND).await?;
    }
    Ok(())
}

/// Propositions manuelles du compte dans la dernière heure.
pub async fn manual_count(pool: &PgPool, user: Uuid) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE user_id = $1 AND action = 'ai.request'
         AND at > now() - interval '1 hour'",
    )
    .bind(user)
    .fetch_one(pool)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn couts() {
        let haiku = model(DEFAULT_MODEL).unwrap();
        let u = Usage {
            input_tokens: 1_000,
            output_tokens: 200,
            cache_write_tokens: 2_000,
            cache_read_tokens: 0,
        };
        // 1000 × 0,10 + 2000 × 0,125 + 200 × 0,50 = 450 micro-dollars.
        assert_eq!(haiku.cost_micros(&u), 450);
        let cached = Usage {
            cache_write_tokens: 0,
            cache_read_tokens: 2_000,
            ..u
        };
        // Lecture du cache : 2000 × 0,01 = 20.
        assert_eq!(haiku.cost_micros(&cached), 220);
        // Au-delà de 100 000 tokens d'entrée : tarif long.
        let long = Usage {
            input_tokens: 120_000,
            output_tokens: 0,
            cache_write_tokens: 0,
            cache_read_tokens: 0,
        };
        assert_eq!(haiku.cost_micros(&long), 60_000);
        // Coût maximal : toujours supérieur au coût réel d'un appel de même taille.
        assert!(haiku.max_cost_micros(12_000) > 6_000 * 125 / 1000 + 2048);
    }

    #[test]
    fn fusion_sans_ecraser_les_regles() {
        let rule_cat = Uuid::from_u128(1);
        let mut s = Suggestions {
            category_id: Some(rule_cat),
            tag_ids: vec![Uuid::from_u128(5)],
            ..Default::default()
        };
        s.reasons.insert("category_id".into(), "règle « X »".into());
        s.reasons.insert("tag_ids".into(), "règle « X »".into());
        let p = Proposal {
            category_id: Some(Uuid::from_u128(2)),
            new_correspondent: Some(crate::suggest::NewCorrespondent {
                name: "Nouveau".into(),
                aliases: vec![],
            }),
            document_date: chrono::NaiveDate::from_ymd_opt(2026, 1, 2),
            tag_ids: vec![Uuid::from_u128(5), Uuid::from_u128(6)],
            split_after: vec![1],
            ..Default::default()
        };
        merge(&mut s, &p);
        assert_eq!(s.category_id, Some(rule_cat));
        assert_eq!(s.reasons["category_id"], "règle « X »");
        assert_eq!(s.new_correspondent.as_ref().unwrap().name, "Nouveau");
        assert_eq!(s.reasons["document_date"], "proposition de l'IA");
        assert_eq!(s.tag_ids.len(), 2);
        assert_eq!(s.reasons["tag_ids"], "règle « X »");
        assert_eq!(s.split_after, vec![1]);

        // Nouvelle proposition : elle remplace la précédente, pas les règles.
        let p2 = Proposal {
            correspondent_id: Some(Uuid::from_u128(9)),
            ..Default::default()
        };
        merge(&mut s, &p2);
        assert_eq!(s.category_id, Some(rule_cat));
        assert_eq!(s.correspondent_id, Some(Uuid::from_u128(9)));
        assert!(s.new_correspondent.is_none() && s.document_date.is_none());
        assert!(s.split_after.is_empty() && !s.reasons.contains_key("split_after"));
    }
}
