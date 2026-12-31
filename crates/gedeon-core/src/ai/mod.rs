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
pub(crate) mod prompt;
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
use crate::crypto::{Redacted, SecretBox, Slot};
use crate::{Error, Result, catalog, documents, jobs};

pub use prompt::{INSTRUCTIONS, Level, Proposal};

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

#[derive(Clone, Deserialize)]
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

// Écrit à la main : la clé d'API n'apparaît jamais dans une trace.
impl std::fmt::Debug for SettingsInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsInput")
            .field("enabled", &self.enabled)
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("api_key", &Redacted(&self.api_key))
            .field("clear_key", &self.clear_key)
            .field("monthly_budget_cents", &self.monthly_budget_cents)
            .field("max_chars", &self.max_chars)
            .field("instructions", &self.instructions)
            .field("reread_enabled", &self.reread_enabled)
            .field("backfill_enabled", &self.backfill_enabled)
            .finish()
    }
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
            Some(secrets.seal(k.as_bytes(), Slot::AiApiKey)?)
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
    // Documents en attente de l'IA : rattrapés, ou calculés sans elle si elle est
    // désactivée.
    catch_up(pool).await?;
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
    /// Dépense déjà comptée lors de la dernière remise à zéro du compteur.
    pub reset_micros: i64,
    pub reset_at: Option<DateTime<Utc>>,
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
                cache_read_tokens, cost_micros, capped_at, reset_micros, reset_at
         FROM ai_usage ORDER BY month DESC LIMIT 12",
    )
    .fetch_all(pool)
    .await?;
    let month = current_month();
    let cur = months.iter().find(|m| m.month == month);
    let s = row(pool).await?;
    Ok(UsageReport {
        budget_micros: i64::from(s.monthly_budget_cents) * 10_000,
        spent_micros: cur.map_or(0, |m| m.cost_micros - m.reset_micros),
        capped: cur.is_some_and(|m| m.capped_at.is_some()),
        month,
        months,
    })
}

/// Texte supposé d'un document pas encore lu (une page environ), en caractères :
/// base du coût probable avant un import.
pub const TYPICAL_CHARS: u64 = 2_500;

/// Estimation du coût des propositions directes pour de nouveaux documents (F-64 :
/// avant un import complet).
#[derive(Debug, Clone, Serialize)]
pub struct Estimate {
    /// Propositions automatiques actives (fonction activée, clé enregistrée).
    pub enabled: bool,
    pub documents: u64,
    pub model: String,
    /// Coût probable (texte d'environ une page, catalogue lu en cache).
    pub likely_micros: i64,
    /// Coût maximal (texte au plafond réglé, tout en écriture de cache, réponses au
    /// plafond).
    pub max_micros: i64,
    pub budget_micros: i64,
    pub spent_micros: i64,
}

/// Coûts probable et maximal d'une proposition pour un texte de `chars` caractères
/// (tronqué à `max_chars`).
pub(crate) fn call_costs(m: &Model, chars: u64, max_chars: u64) -> (i64, i64) {
    // Consignes et catalogue : écrits en cache une fois, lus ensuite.
    let prefix = INSTRUCTIONS.chars().count() as u64 + 8_000;
    let text = chars.min(max_chars) + 300;
    let likely = m.cost_micros(&Usage {
        input_tokens: text.div_ceil(4),
        cache_read_tokens: prefix.div_ceil(4),
        output_tokens: 400,
        ..Default::default()
    });
    let max = m.cost_micros(&Usage {
        // Majorant : un token par octet, jusqu'à 4 octets par caractère.
        cache_write_tokens: (max_chars + 300 + prefix) * 4 + 2_000,
        output_tokens: u64::from(MAX_TOKENS),
        ..Default::default()
    });
    (likely, max)
}

/// Estimation pour des documents dont on connaît (ou suppose) la longueur du texte,
/// en caractères.
pub async fn estimate(pool: &PgPool, lengths: &[u64]) -> Result<Estimate> {
    let s = row(pool).await?;
    let u = usage(pool).await?;
    let enabled = s.enabled && s.secret.is_some();
    let max_chars = u64::try_from(s.max_chars).unwrap_or(0);
    let (mut likely, mut max) = (0i64, 0i64);
    if let Some(m) = model(&s.model) {
        for len in lengths {
            let (l, x) = call_costs(m, *len, max_chars);
            likely = likely.saturating_add(l);
            max = max.saturating_add(x);
        }
    }
    Ok(Estimate {
        enabled,
        documents: lengths.len() as u64,
        model: s.model,
        likely_micros: likely,
        max_micros: max,
        budget_micros: u.budget_micros,
        spent_micros: u.spent_micros,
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

/// Remise à zéro manuelle du compteur du mois (administrateur) : la dépense réelle
/// reste dans l'historique, le plafond repart de zéro et les documents en attente de
/// l'IA sont rattrapés.
pub async fn reset_month(pool: &PgPool, actor: &Actor) -> Result<()> {
    let month = current_month();
    let spent: Option<i64> = sqlx::query_scalar(
        "UPDATE ai_usage SET reset_micros = cost_micros, reset_at = now(), capped_at = NULL
         WHERE month = $1 RETURNING cost_micros",
    )
    .bind(&month)
    .fetch_optional(pool)
    .await?;
    audit::record(
        pool,
        actor,
        "ai.budget_reset",
        None,
        json!({
            "month": month,
            "cost_usd": format!("{:.6}", spent.unwrap_or(0) as f64 / 1e6),
        }),
    )
    .await?;
    catch_up(pool).await?;
    Ok(())
}

/// Catches up the documents waiting for the AI, in order of arrival, as soon as the budget
/// allows it (next month, cap raised, reset, batch collected). With the AI off, their status
/// is calculated without it. Returns the number of documents queued.
pub async fn catch_up(pool: &PgPool) -> Result<u64> {
    let enabled: bool =
        sqlx::query_scalar("SELECT enabled AND secret IS NOT NULL FROM ai_settings")
            .fetch_optional(pool)
            .await?
            .unwrap_or(false);
    if !enabled {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "UPDATE documents SET ai_pending = false WHERE ai_pending RETURNING id",
        )
        .fetch_all(pool)
        .await?;
        for id in &ids {
            jobs::enqueue(pool, jobs::RECOMPUTE, *id, jobs::PRIORITY_FOLLOW_UP).await?;
        }
        return Ok(0);
    }
    // Document confirmé ou supprimé entre-temps : plus rien à attendre.
    sqlx::query(
        "UPDATE documents SET ai_pending = false
         WHERE ai_pending AND (status = 'confirmed' OR deleted_at IS NOT NULL)",
    )
    .execute(pool)
    .await?;
    if capped(pool).await? || budget_is_busy(pool).await? {
        return Ok(0);
    }
    Ok(sqlx::query(
        "INSERT INTO jobs (kind, document_id, priority)
         SELECT $1, d.id, $2 FROM documents d
         WHERE d.ai_pending AND NOT EXISTS (
             SELECT 1 FROM jobs j WHERE j.document_id = d.id AND j.kind = $1
               AND j.status IN ('queued', 'running'))
         ORDER BY d.created_at, d.id
         LIMIT 200
         ON CONFLICT (kind, document_id) WHERE status = 'queued' DO NOTHING",
    )
    .bind(jobs::AI_CLASSIFY)
    .bind(jobs::PRIORITY_FOLLOW_UP)
    .execute(pool)
    .await?
    .rows_affected())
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

/// What to do with the month when a call does not fit under the cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverBudget {
    /// The cap is reached: the month is marked as suspended.
    Suspend,
    /// Only this call is refused: it costs more than the others, which may still fit
    /// (re-read of many pages, issue #339).
    Refuse,
}

/// Answer to a request for budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reservation {
    Granted(Uuid),
    /// The call does not fit under the cap (see [`OverBudget`]).
    Refused,
    /// Only the current reservations (calls, batches not collected yet) prevent the call. The
    /// month is not suspended: they will be settled at their actual cost, often much lower.
    Busy,
}

/// Message for [`Reservation::Busy`].
fn budget_busy() -> Error {
    Error::RateLimited(
        "budget de l'IA momentanément réservé par des appels ou des lots en cours : \
         réessayez plus tard"
            .into(),
    )
}

/// Budget held by the calls in progress and by the batches (up to 24 h): their maximum cost
/// stays reserved until their results are collected.
async fn reserved(conn: &mut sqlx::PgConnection, month: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT ((SELECT coalesce(sum(cost_micros), 0) FROM ai_reservations
                  WHERE month = $1 AND created_at > now() - make_interval(mins => $2))
               + (SELECT coalesce(sum(reserved_micros), 0) FROM ai_batches
                  WHERE month = $1 AND status <> 'collected'))::bigint",
    )
    .bind(month)
    .bind(RESERVATION_TTL_MINUTES)
    .fetch_one(conn)
    .await?)
}

/// Is the room for a suggestion taken by the current reservations? The documents waiting for
/// the AI are then left alone: they would all be refused, at each pass of the worker.
async fn budget_is_busy(pool: &PgPool) -> Result<bool> {
    let s = row(pool).await?;
    let Some(m) = model(&s.model) else {
        return Ok(false);
    };
    let month = current_month();
    let reserved = reserved(&mut *pool.acquire().await?, &month).await?;
    let spent: i64 = sqlx::query_scalar(
        "SELECT coalesce(max(cost_micros - reset_micros), 0) FROM ai_usage WHERE month = $1",
    )
    .bind(&month)
    .fetch_one(pool)
    .await?;
    let budget = i64::from(s.monthly_budget_cents) * 10_000;
    let max_chars = u64::try_from(s.max_chars).unwrap_or(0);
    let (_, cost) = call_costs(m, max_chars, max_chars);
    Ok(reserved > 0 && spent + reserved + cost > budget)
}

/// Reserves the maximum cost of a call.
async fn reserve(
    pool: &PgPool,
    month: &str,
    cost: i64,
    budget: i64,
    over: OverBudget,
) -> Result<Reservation> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('gedeon:ai_budget'))")
        .execute(&mut *tx)
        .await?;
    settle_expired(&mut tx).await?;
    let (spent, capped): (i64, bool) = sqlx::query_as(
        "SELECT coalesce(max(cost_micros - reset_micros), 0), bool_or(capped_at IS NOT NULL) IS TRUE
         FROM ai_usage WHERE month = $1",
    )
    .bind(month)
    .fetch_one(&mut *tx)
    .await?;
    let reserved = reserved(&mut tx, month).await?;
    if !capped && spent + cost <= budget && spent + reserved + cost > budget {
        tx.commit().await?;
        return Ok(Reservation::Busy);
    }
    if capped || spent + reserved + cost > budget {
        if over == OverBudget::Suspend {
            sqlx::query(
                "INSERT INTO ai_usage (month, capped_at) VALUES ($1, now())
                 ON CONFLICT (month) DO UPDATE SET capped_at = coalesce(ai_usage.capped_at, now())",
            )
            .bind(month)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        return Ok(Reservation::Refused);
    }
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO ai_reservations (id, month, cost_micros) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(month)
        .bind(cost)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Reservation::Granted(id))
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

/// Error of a classification.
struct Attempt {
    error: Error,
    /// Another try later may succeed.
    transient: bool,
    /// Budget reserved for the moment: the document waits for the AI, without using up the
    /// tries of its job, since a batch can last for hours (issue #336).
    busy: bool,
}

impl From<Error> for Attempt {
    fn from(error: Error) -> Self {
        Attempt {
            error,
            transient: true,
            busy: false,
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
        String::from_utf8(self.secrets.open(sealed, Slot::AiApiKey)?)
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
            settle(pool, id).await?;
            return Ok(());
        }
        let actor = Actor {
            user_id: None,
            username: None,
            ip: None,
        };
        match self.attempt(pool, id, Trigger::Auto, &actor).await {
            Ok(_) => Ok(()),
            // The document stays "waiting for the AI": `catch_up` takes it again.
            Err(Attempt { busy: true, .. }) => {
                sqlx::query("UPDATE documents SET ai_pending = true WHERE id = $1")
                    .bind(id)
                    .execute(pool)
                    .await?;
                Ok(())
            }
            Err(Attempt {
                error,
                transient: true,
                ..
            }) => Err(error),
            Err(Attempt { error, .. }) => {
                tracing::info!(document = %id, erreur = %error, "pas de proposition de l'IA");
                // Plafond atteint : le document reste « en attente de l'IA » et sera
                // rattrapé ; tout autre échec est définitif, l'état se calcule sans l'IA.
                if !capped(pool).await? {
                    settle(pool, id).await?;
                }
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
            busy: false,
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
        let reservation = match reserve(pool, &month, max_cost, budget, OverBudget::Suspend).await?
        {
            Reservation::Granted(id) => id,
            Reservation::Busy => {
                return Err(Attempt {
                    error: budget_busy(),
                    transient: true,
                    busy: true,
                });
            }
            Reservation::Refused => {
                return Err(permanent(Error::RateLimited(
                    "plafond mensuel de dépense de l'IA atteint : plus de proposition \
                         jusqu'au mois prochain (un administrateur peut relever le plafond \
                         dans Paramètres)"
                        .into(),
                )));
            }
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
                    busy: false,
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
        store_proposal(pool, id, &proposal).await?;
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

/// Plus de proposition attendue pour ce document : son état se calcule sans l'IA.
async fn settle(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE documents SET ai_pending = false WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Candidats tirés d'une proposition de l'IA (F-64) : confiance selon le niveau de
/// chaque valeur (`élevé`, `moyen`, `faible`), d'après les réglages.
pub fn to_candidates(p: &Proposal, s: &crate::candidates::Settings) -> Vec<crate::candidates::New> {
    use crate::candidates::{Key, New, Source, Val};
    let new = |key: Key, value: Val, k: &str| {
        let level = p.level(k);
        New::new(
            key,
            value,
            Source::Ai,
            level.method(),
            s.ai_confidence(level),
        )
        .because(format!("proposition de l'IA (niveau {})", level.label()))
    };
    let mut out = Vec::new();
    if let Some(c) = p.category_id {
        out.push(new(Key::Category, Val::Id(c), "category"));
    }
    if let Some(c) = p.correspondent_id {
        out.push(new(Key::Correspondent, Val::Id(c), "correspondent"));
    } else if let Some(n) = &p.new_correspondent {
        out.push(new(
            Key::Correspondent,
            Val::New(n.clone()),
            "correspondent",
        ));
    } else if p.no_correspondent {
        out.push(new(Key::Correspondent, Val::None, "correspondent"));
    }
    if let Some(d) = p.document_date {
        out.push(new(Key::Date, Val::Date(d), "document_date"));
    }
    for (f, v) in &p.fields {
        if !v.is_null() {
            out.push(new(
                Key::Custom(*f),
                Val::Json(v.clone()),
                &format!("field:{f}"),
            ));
        }
    }
    for t in &p.tag_ids {
        out.push(new(Key::Tag(*t), Val::Tag(true), &format!("tag:{t}")));
    }
    out
}

/// Enregistre une proposition de l'IA : ses candidats remplacent ceux de la
/// proposition précédente (sauf pour un document confirmé, exclu de tout recalcul).
/// L'appelant recalcule ensuite l'état (`candidates::recompute`).
pub async fn store_proposal(pool: &PgPool, id: Uuid, p: &Proposal) -> Result<()> {
    let settings = crate::candidates::settings(pool).await?;
    let new = to_candidates(p, &settings);
    let mut tx = pool.begin().await?;
    let confirmed: Option<bool> = sqlx::query_scalar(
        "UPDATE documents SET ai_suggested_at = now(), ai_error = NULL, ai_pending = false,
             ai_split_after = CASE WHEN status = 'confirmed' THEN ai_split_after ELSE $2 END
         WHERE id = $1 RETURNING status = 'confirmed'",
    )
    .bind(id)
    .bind(
        p.split_after
            .iter()
            .filter_map(|n| i32::try_from(*n).ok())
            .collect::<Vec<_>>(),
    )
    .fetch_optional(&mut *tx)
    .await?;
    match confirmed {
        Some(false) => {
            crate::candidates::replace(
                &mut tx,
                id,
                crate::candidates::Source::Ai,
                crate::candidates::Scope::All,
                &new,
            )
            .await?;
        }
        // Document confirmé : la proposition est gardée dans l'historique (candidats
        // caducs d'emblée), sans effet sur ses valeurs.
        Some(true) => {
            crate::candidates::add(&mut tx, id, &new).await?;
            sqlx::query(
                "UPDATE document_candidates SET stale_at = now()
                 WHERE document_id = $1 AND source = 'ai' AND stale_at IS NULL",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        None => {}
    }
    tx.commit().await?;
    Ok(())
}

/// Le document doit-il recevoir une proposition automatique ? Tout nouveau document
/// arrivé depuis l'activation, quelle que soit sa source (migration comprise), non
/// confirmé, jamais proposé et avec du texte, sauf si tous les champs du minimum
/// sont déjà à 100 %.
pub async fn wants_auto(pool: &PgPool, id: Uuid) -> Result<bool> {
    let candidate: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM documents d, ai_settings s
            WHERE d.id = $1 AND s.enabled AND s.secret IS NOT NULL
              -- Arrivée : date d'import pour un document migré (sa date de création
              -- est celle du logiciel d'origine).
              AND s.enabled_at IS NOT NULL
              AND coalesce((SELECT min(r.imported_at) FROM document_external_refs r
                            WHERE r.document_id = d.id), d.created_at) >= s.enabled_at
              AND d.status <> 'confirmed' AND d.deleted_at IS NULL
              AND d.ai_suggested_at IS NULL AND btrim(d.content) <> '')",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    Ok(candidate && !crate::candidates::minimum_certain(pool, id).await?)
}

/// Après le traitement d'un document : proposition automatique attendue si besoin
/// (l'état n'est calculé qu'après la réponse) ; mise en file avec la priorité du
/// traitement, au plus celle d'une suite (issue #90), sauf plafond atteint (« en attente
/// de l'IA », rattrapé plus tard).
pub async fn after_processing(pool: &PgPool, id: Uuid, priority: i16) -> Result<()> {
    if wants_auto(pool, id).await? {
        sqlx::query("UPDATE documents SET ai_pending = true WHERE id = $1")
            .bind(id)
            .execute(pool)
            .await?;
        if !capped(pool).await? {
            jobs::enqueue(pool, jobs::AI_CLASSIFY, id, jobs::follow_up(priority)).await?;
        }
    } else {
        settle(pool, id).await?;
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
    fn proposition_en_candidats() {
        use crate::candidates::{Key, Source, Val};
        let p = Proposal {
            category_id: Some(Uuid::from_u128(2)),
            new_correspondent: Some(crate::suggest::NewCorrespondent {
                name: "Nouveau".into(),
                aliases: vec![],
            }),
            document_date: chrono::NaiveDate::from_ymd_opt(2026, 1, 2),
            tag_ids: vec![Uuid::from_u128(5), Uuid::from_u128(6)],
            split_after: vec![1],
            levels: [
                ("category".to_owned(), Level::High),
                (format!("tag:{}", Uuid::from_u128(6)), Level::Low),
            ]
            .into(),
            ..Default::default()
        };
        let c = to_candidates(&p, &crate::candidates::Settings::default());
        assert_eq!(c.len(), 5);
        assert!(c.iter().all(|c| c.source == Source::Ai));
        assert!(
            c.iter()
                .any(|c| c.key == Key::Correspondent && matches!(c.value, Val::New(_)))
        );
        let get = |k: Key| c.iter().find(|c| c.key == k).unwrap();
        assert_eq!(get(Key::Category).method, "high");
        assert!((get(Key::Category).confidence - 0.75).abs() < 1e-6);
        assert_eq!(
            get(Key::Category).reason,
            "proposition de l'IA (niveau élevé)"
        );
        // Niveau absent : moyen.
        assert!((get(Key::Date).confidence - 0.5).abs() < 1e-6);
        assert!((get(Key::Tag(Uuid::from_u128(6))).confidence - 0.25).abs() < 1e-6);
        // « Aucun correspondant » affirmé : candidat « aucune valeur ».
        let none = to_candidates(
            &Proposal {
                no_correspondent: true,
                ..Default::default()
            },
            &crate::candidates::Settings::default(),
        );
        assert_eq!(none.len(), 1);
        assert_eq!(none[0].value, Val::None);
    }
}
