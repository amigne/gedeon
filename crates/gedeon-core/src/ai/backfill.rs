//! Reprise du fonds migré par l'API Message Batches (F-62).
//!
//! - Lancée par un administrateur, avec aperçu (nombre de documents, coût estimé) et
//!   filtres, sur les documents marqués `from:mayan` ayant du texte.
//! - Lots de 100 requêtes au plus, un seul lot en cours : le coût maximal du lot est
//!   réservé (au tarif des lots, moitié prix) jusqu'au relevé des résultats ; si le
//!   plafond ne le permet pas, le lot est réduit, ou la reprise se met en pause.
//! - Identifiants des lots et des requêtes enregistrés en base : le worker reprend le
//!   suivi après un redémarrage.
//! - Résultats lus par `custom_id` (identifiant du document), dans un ordre
//!   quelconque. Les documents migrés sont déjà classés : la proposition est
//!   enregistrée et un écart avec le classement existant marque le document « écart
//!   IA » ; rien n'est appliqué sans action de l'utilisateur.
//! - Requête expirée (24 h), annulée ou en erreur passagère : renvoyée une fois dans un
//!   lot suivant.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use super::anthropic::{BatchInfo, BatchResult};
use super::{
    EFFORT, Failure, INSTRUCTIONS, MAX_TOKENS, Outcome, Provider, Request, Usage, current_month,
    model, prompt, row,
};
use crate::audit::{self, Actor};
use crate::{Error, Result, catalog, documents};

/// Requêtes au plus par lot.
pub const BATCH_SIZE: usize = 100;
/// Envois au plus d'une même requête (premier envoi compris).
const MAX_ATTEMPTS: i16 = 2;
/// Intervalle minimal entre deux interrogations d'un lot, en secondes.
const POLL_SECS: i64 = 60;
/// Lot préparé mais jamais confirmé (arrêt du worker pendant l'envoi) : abandonné
/// après ce délai, ses documents sont renvoyés.
const STALE_PREPARING_MINUTES: i32 = 30;

const MIGRATED_TAG: &str = "from:mayan";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Filters {
    /// Seulement les documents sans catégorie.
    #[serde(default)]
    pub without_category: bool,
    /// Seulement les documents sans correspondant.
    #[serde(default)]
    pub without_correspondent: bool,
    /// Période sur la date du document (ou d'ajout, à défaut), incluse.
    #[serde(default)]
    pub date_from: Option<NaiveDate>,
    #[serde(default)]
    pub date_to: Option<NaiveDate>,
    /// Reprendre aussi les documents qui ont déjà une proposition de l'IA.
    #[serde(default)]
    pub include_proposed: bool,
}

fn push_selection(qb: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>, f: &Filters) {
    qb.push(
        " FROM documents d WHERE d.deleted_at IS NULL AND btrim(d.content) <> ''
          AND EXISTS (SELECT 1 FROM document_tags dt JOIN tags t ON t.id = dt.tag_id
                      WHERE dt.document_id = d.id AND t.name = ",
    )
    .push_bind(MIGRATED_TAG)
    .push(")");
    if f.without_category {
        qb.push(" AND d.category_id IS NULL");
    }
    if f.without_correspondent {
        qb.push(" AND d.correspondent_id IS NULL");
    }
    if let Some(v) = f.date_from {
        qb.push(" AND coalesce(d.document_date, d.created_at::date) >= ")
            .push_bind(v);
    }
    if let Some(v) = f.date_to {
        qb.push(" AND coalesce(d.document_date, d.created_at::date) <= ")
            .push_bind(v);
    }
    if !f.include_proposed {
        qb.push(" AND d.ai_suggested_at IS NULL");
    }
}

/// Aperçu avant lancement.
#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub documents: i64,
    /// Coût probable, en micro-dollars (tarif des lots).
    pub estimated_cost_micros: i64,
    /// Coût maximal (tout le texte en écriture de cache, réponses au plafond).
    pub max_cost_micros: i64,
    /// Lots de `BATCH_SIZE` requêtes.
    pub batches: i64,
    pub provider: &'static str,
    pub model: String,
}

/// Coût d'un appel en lot (moitié prix sur tous les tokens), arrondi au supérieur.
pub(super) fn batch_cost(m: &super::Model, u: &Usage) -> i64 {
    (m.cost_micros(u) + 1) / 2
}

pub async fn preview(pool: &PgPool, filters: &Filters) -> Result<Preview> {
    let s = row(pool).await?;
    let m = model(&s.model).ok_or_else(|| Error::Validation("modèle inconnu".into()))?;
    let mut qb = sqlx::QueryBuilder::new("SELECT char_length(d.content)::bigint");
    push_selection(&mut qb, filters);
    let lengths: Vec<i64> = qb.build_query_scalar().fetch_all(pool).await?;
    let max_chars = i64::from(s.max_chars);
    // Consignes et catalogue : écrits en cache une fois par lot, lus ensuite.
    let prefix = INSTRUCTIONS.chars().count() as u64 + 8_000;
    let (mut likely, mut max) = (0i64, 0i64);
    for len in &lengths {
        let text = u64::try_from((*len).min(max_chars)).unwrap_or(0) + 300;
        likely += batch_cost(
            m,
            &Usage {
                input_tokens: text.div_ceil(4),
                cache_read_tokens: prefix.div_ceil(4),
                output_tokens: 400,
                ..Default::default()
            },
        );
        max += batch_cost(
            m,
            &Usage {
                // Majorant : un token par octet, jusqu'à 4 octets par caractère.
                cache_write_tokens: (text + prefix) * 4 + 2_000,
                output_tokens: u64::from(MAX_TOKENS),
                ..Default::default()
            },
        );
    }
    let n = i64::try_from(lengths.len()).unwrap_or(i64::MAX);
    Ok(Preview {
        documents: n,
        estimated_cost_micros: likely,
        max_cost_micros: max,
        batches: (n + BATCH_SIZE as i64 - 1) / BATCH_SIZE as i64,
        provider: Provider::parse(&s.provider).label(),
        model: s.model,
    })
}

/// Campagne de reprise et son avancement.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Backfill {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub status: String,
    pub message: Option<String>,
    pub total: i32,
    pub finished_at: Option<DateTime<Utc>>,
    #[sqlx(json)]
    pub filters: Filters,
    #[sqlx(skip)]
    pub progress: BTreeMap<String, i64>,
    #[sqlx(skip)]
    pub cost_micros: i64,
    #[sqlx(skip)]
    pub gaps: i64,
    #[sqlx(skip)]
    pub batches: Vec<BatchRow>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct BatchRow {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub status: String,
    pub requests: i32,
    pub counts: Option<Value>,
    pub cost_micros: i64,
    pub ended_at: Option<DateTime<Utc>>,
}

/// Dernière campagne (en cours ou terminée), avec son avancement.
pub async fn current(pool: &PgPool) -> Result<Option<Backfill>> {
    let b: Option<Backfill> = sqlx::query_as(
        "SELECT id, created_at, status, message, total, finished_at, filters
         FROM ai_backfills ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    let Some(mut b) = b else { return Ok(None) };
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT state, count(*) FROM ai_backfill_items WHERE backfill_id = $1 GROUP BY state",
    )
    .bind(b.id)
    .fetch_all(pool)
    .await?;
    b.progress = rows.into_iter().collect();
    b.batches = sqlx::query_as(
        "SELECT id, created_at, status, requests, counts, cost_micros, ended_at FROM ai_batches
         WHERE backfill_id = $1 ORDER BY created_at DESC LIMIT 50",
    )
    .bind(b.id)
    .fetch_all(pool)
    .await?;
    b.cost_micros = sqlx::query_scalar(
        "SELECT coalesce(sum(cost_micros), 0)::bigint FROM ai_batches WHERE backfill_id = $1",
    )
    .bind(b.id)
    .fetch_one(pool)
    .await?;
    b.gaps = sqlx::query_scalar(
        "SELECT count(*) FROM ai_backfill_items i JOIN documents d ON d.id = i.document_id
         WHERE i.backfill_id = $1 AND d.ai_gap",
    )
    .bind(b.id)
    .fetch_one(pool)
    .await?;
    Ok(Some(b))
}

/// Lance une campagne. Une seule à la fois.
pub async fn start(pool: &PgPool, filters: &Filters, actor: &Actor) -> Result<Uuid> {
    let s = row(pool).await?;
    if !s.backfill_enabled {
        return Err(Error::Validation(
            "la reprise du fonds migré par l'IA est désactivée".into(),
        ));
    }
    if s.secret.is_none() {
        return Err(Error::Validation("aucune clé d'API enregistrée".into()));
    }
    if super::capped(pool).await? {
        return Err(Error::RateLimited(
            "plafond mensuel de dépense de l'IA atteint".into(),
        ));
    }
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ai_backfills WHERE status IN ('running', 'paused', 'canceling'))",
    )
    .fetch_one(&mut *tx)
    .await?;
    if active {
        return Err(Error::Conflict("une reprise est déjà en cours".into()));
    }
    sqlx::query("INSERT INTO ai_backfills (id, created_by, filters, total) VALUES ($1, $2, $3, 0)")
        .bind(id)
        .bind(actor.user_id)
        .bind(serde_json::to_value(filters).unwrap_or_default())
        .execute(&mut *tx)
        .await?;
    let mut qb =
        sqlx::QueryBuilder::new("INSERT INTO ai_backfill_items (backfill_id, document_id) SELECT ");
    qb.push_bind(id).push(", d.id");
    push_selection(&mut qb, filters);
    let n = qb.build().execute(&mut *tx).await?.rows_affected();
    if n == 0 {
        return Err(Error::Validation(
            "aucun document à reprendre avec ces filtres".into(),
        ));
    }
    sqlx::query("UPDATE ai_backfills SET total = $2 WHERE id = $1")
        .bind(id)
        .bind(i32::try_from(n).unwrap_or(i32::MAX))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit::record(
        pool,
        actor,
        "ai.backfill_started",
        Some(&id.to_string()),
        json!({ "documents": n, "filters": filters }),
    )
    .await?;
    Ok(id)
}

/// Annule la campagne : les lots en cours sont annulés chez le fournisseur par le
/// worker ; les résultats déjà obtenus restent.
pub async fn cancel(pool: &PgPool, actor: &Actor) -> Result<()> {
    let n = sqlx::query(
        "UPDATE ai_backfills SET status = 'canceling', message = NULL
         WHERE status IN ('running', 'paused')",
    )
    .execute(pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(Error::Validation("aucune reprise en cours".into()));
    }
    audit::record(pool, actor, "ai.backfill_canceled", None, json!({})).await?;
    Ok(())
}

/// Reprend une campagne en pause (plafond relevé, clé corrigée…).
pub async fn resume(pool: &PgPool, actor: &Actor) -> Result<()> {
    let n = sqlx::query(
        "UPDATE ai_backfills SET status = 'running', message = NULL WHERE status = 'paused'",
    )
    .execute(pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(Error::Validation("aucune reprise en pause".into()));
    }
    audit::record(pool, actor, "ai.backfill_resumed", None, json!({})).await?;
    Ok(())
}

fn sha(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn pause(pool: &PgPool, id: Uuid, msg: &str) -> Result<()> {
    tracing::warn!(reprise = %id, motif = msg, "reprise du fonds migré en pause");
    sqlx::query("UPDATE ai_backfills SET status = 'paused', message = $2 WHERE id = $1 AND status = 'running'")
        .bind(id)
        .bind(msg)
        .execute(pool)
        .await?;
    Ok(())
}

/// Écart entre une proposition et le classement existant.
fn has_gap(doc: &documents::Detail, p: &super::Proposal) -> bool {
    let s = &doc.summary;
    let current: HashMap<Uuid, &Value> =
        doc.fields.iter().map(|f| (f.field_id, &f.value)).collect();
    p.category_id.is_some_and(|c| s.category_id != Some(c))
        || p.correspondent_id
            .is_some_and(|c| s.correspondent_id != Some(c))
        || (p.new_correspondent.is_some() && s.correspondent_id.is_none())
        || p.document_date.is_some_and(|d| s.document_date != Some(d))
        || p.fields.iter().any(|(f, v)| current.get(f) != Some(&v))
        || p.tag_ids.iter().any(|t| !s.tag_ids.contains(t))
}

/// Réserve le coût maximal d'un lot (verrou commun avec les appels directs). Renvoie
/// le nombre de requêtes que le plafond permet (0 : aucune).
#[allow(clippy::too_many_arguments)]
async fn reserve_batch(
    pool: &PgPool,
    batch: Uuid,
    backfill: Uuid,
    month: &str,
    model_id: &str,
    catalog_sha: &str,
    refs: &prompt::Refs,
    costs: &[i64],
    budget: i64,
) -> Result<usize> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('gedeon:ai_budget'))")
        .execute(&mut *tx)
        .await?;
    super::settle_expired(&mut tx).await?;
    // Annulation ou pause demandée pendant ce passage du worker : pas de nouveau lot
    // (la ligne reste verrouillée jusqu'à l'enregistrement du lot).
    let running: bool =
        sqlx::query_scalar("SELECT status = 'running' FROM ai_backfills WHERE id = $1 FOR UPDATE")
            .bind(backfill)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(false);
    if !running {
        tx.commit().await?;
        return Ok(0);
    }
    let (spent, capped): (i64, bool) = sqlx::query_as(
        "SELECT coalesce(max(cost_micros - reset_micros), 0), bool_or(capped_at IS NOT NULL) IS TRUE
         FROM ai_usage WHERE month = $1",
    )
    .bind(month)
    .fetch_one(&mut *tx)
    .await?;
    let reserved: i64 = sqlx::query_scalar(
        "SELECT ((SELECT coalesce(sum(cost_micros), 0) FROM ai_reservations
                  WHERE month = $1 AND created_at > now() - make_interval(mins => $2))
               + (SELECT coalesce(sum(reserved_micros), 0) FROM ai_batches
                  WHERE month = $1 AND status <> 'collected'))::bigint",
    )
    .bind(month)
    .bind(super::RESERVATION_TTL_MINUTES)
    .fetch_one(&mut *tx)
    .await?;
    if capped {
        tx.commit().await?;
        return Ok(0);
    }
    let mut room = budget - spent - reserved;
    let mut n = 0;
    let mut total = 0;
    for c in costs {
        if *c > room {
            break;
        }
        room -= c;
        total += c;
        n += 1;
    }
    if n == 0 {
        tx.commit().await?;
        // Place prise seulement par des appels ou des lots en cours : nouvel essai
        // au passage suivant, sans mettre la reprise en pause.
        if costs.first().is_some_and(|c| spent + c <= budget) {
            return Err(Error::RateLimited(
                "budget de l'IA momentanément réservé par des appels en cours".into(),
            ));
        }
        return Ok(0);
    }
    sqlx::query(
        "INSERT INTO ai_batches (id, backfill_id, month, model, catalog_sha, catalog_refs,
                                 reserved_micros, requests)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(batch)
    .bind(backfill)
    .bind(month)
    .bind(model_id)
    .bind(catalog_sha)
    .bind(sqlx::types::Json(refs))
    .bind(total)
    .bind(i32::try_from(n).unwrap_or(i32::MAX))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(n)
}

/// Lot jamais créé chez le fournisseur : réservation libérée, documents remis en
/// attente (sans compter cet envoi comme un essai).
async fn abandon_batch(pool: &PgPool, batch: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE ai_backfill_items SET state = 'pending', batch_id = NULL,
            attempts = greatest(attempts - 1, 0)
         WHERE batch_id = $1 AND state = 'submitted'",
    )
    .bind(batch)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM ai_batches WHERE id = $1 AND status = 'preparing'")
        .bind(batch)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Consommation de plusieurs appels d'un coup (lot relevé).
async fn record_batch(
    pool: &PgPool,
    month: &str,
    batch: Uuid,
    usage: &Usage,
    cost: i64,
    calls: i32,
    failures: i32,
) -> Result<()> {
    let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE ai_batches SET status = 'collected', cost_micros = $2 WHERE id = $1")
        .bind(batch)
        .bind(cost)
        .execute(&mut *tx)
        .await?;
    if calls > 0 || cost > 0 {
        sqlx::query(
            "INSERT INTO ai_usage (month, calls, failures, input_tokens, output_tokens,
                                   cache_write_tokens, cache_read_tokens, cost_micros)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (month) DO UPDATE SET
                calls = ai_usage.calls + EXCLUDED.calls,
                failures = ai_usage.failures + EXCLUDED.failures,
                input_tokens = ai_usage.input_tokens + EXCLUDED.input_tokens,
                output_tokens = ai_usage.output_tokens + EXCLUDED.output_tokens,
                cache_write_tokens = ai_usage.cache_write_tokens + EXCLUDED.cache_write_tokens,
                cache_read_tokens = ai_usage.cache_read_tokens + EXCLUDED.cache_read_tokens,
                cost_micros = ai_usage.cost_micros + EXCLUDED.cost_micros",
        )
        .bind(month)
        .bind(calls)
        .bind(failures)
        .bind(n(usage.input_tokens))
        .bind(n(usage.output_tokens))
        .bind(n(usage.cache_write_tokens))
        .bind(n(usage.cache_read_tokens))
        .bind(cost)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn catalog_now(pool: &PgPool, instructions: &str) -> Result<prompt::Catalog> {
    Ok(prompt::Catalog::build(
        catalog::list_categories(pool).await?,
        catalog::list_fields(pool).await?,
        catalog::list_correspondents(pool).await?,
        catalog::list_tags(pool).await?,
        instructions,
    ))
}

#[derive(sqlx::FromRow)]
struct OpenBatch {
    id: Uuid,
    backfill_id: Uuid,
    provider_batch_id: Option<String>,
    status: String,
    month: String,
    model: String,
    catalog_sha: String,
    catalog_refs: Option<sqlx::types::Json<prompt::Refs>>,
    checked_at: Option<DateTime<Utc>>,
    cancel_sent_at: Option<DateTime<Utc>>,
}

/// Bilan d'un passage du worker (journal et tests).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub submitted: usize,
    pub collected: usize,
}

impl super::Ai {
    /// Un passage du worker : suivi des lots ouverts, relevé des résultats, envoi du
    /// lot suivant. Sans effet s'il n'y a pas de campagne en cours.
    pub async fn backfill_tick(&self, pool: &PgPool) -> Result<Tick> {
        let mut tick = Tick::default();
        let active: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT id, status FROM ai_backfills WHERE status IN ('running', 'paused', 'canceling')",
        )
        .fetch_optional(pool)
        .await?;
        let Some((bid, status)) = active else {
            return Ok(tick);
        };
        let s = row(pool).await?;
        let key = match self.key(&s) {
            Ok(k) => k,
            Err(e) => {
                pause(pool, bid, &e.to_string()).await?;
                return Ok(tick);
            }
        };

        // Lot dont la création n'a pas été confirmée (arrêt ou délai dépassé pendant
        // l'envoi) : retrouvé chez le fournisseur, ou abandonné s'il n'existe pas.
        self.recover_preparing(pool, &key, bid).await?;

        let open: Vec<OpenBatch> = sqlx::query_as(
            "SELECT id, backfill_id, provider_batch_id, status, month, model, catalog_sha,
                    catalog_refs, checked_at, cancel_sent_at
             FROM ai_batches WHERE backfill_id = $1 AND status IN ('submitted', 'ended')
             ORDER BY created_at",
        )
        .bind(bid)
        .fetch_all(pool)
        .await?;
        for b in &open {
            let Some(pid) = b.provider_batch_id.as_deref() else {
                continue;
            };
            if status == "canceling" && b.cancel_sent_at.is_none() && b.status == "submitted" {
                match self.anthropic.batch_cancel(&key, pid).await {
                    Ok(_) | Err(Failure::Rejected(_)) => {
                        sqlx::query("UPDATE ai_batches SET cancel_sent_at = now() WHERE id = $1")
                            .bind(b.id)
                            .execute(pool)
                            .await?;
                    }
                    Err(f) => {
                        tracing::warn!(lot = pid, erreur = f.message(), "annulation d'un lot")
                    }
                }
            }
            let due = b
                .checked_at
                .is_none_or(|t| (Utc::now() - t).num_seconds() >= POLL_SECS);
            if !due {
                continue;
            }
            if b.status == "submitted" {
                let info = match self.anthropic.batch_get(&key, pid).await {
                    Ok(i) => i,
                    Err(Failure::Rejected(msg)) => {
                        // Lot inconnu du fournisseur (supprimé) : abandonné.
                        if let Err(e) = self.give_up(pool, b, &msg).await {
                            tracing::warn!(lot = pid, erreur = %e, "abandon d'un lot");
                        }
                        continue;
                    }
                    Err(f) => {
                        tracing::warn!(lot = pid, erreur = f.message(), "suivi d'un lot");
                        if matches!(f, Failure::Auth(_)) {
                            pause(pool, bid, f.message()).await?;
                        }
                        sqlx::query("UPDATE ai_batches SET checked_at = now() WHERE id = $1")
                            .bind(b.id)
                            .execute(pool)
                            .await?;
                        continue;
                    }
                };
                self.note_counts(pool, b.id, &info).await?;
                if info.processing_status != "ended" {
                    continue;
                }
            }
            match self.collect(pool, &key, &s, b).await {
                Ok(()) => tick.collected += 1,
                Err(e) => {
                    tracing::warn!(lot = pid, erreur = %e, "relevé des résultats d'un lot");
                    // Nouvel essai au rythme du suivi, pas à chaque passage.
                    sqlx::query("UPDATE ai_batches SET checked_at = now() WHERE id = $1")
                        .bind(b.id)
                        .execute(pool)
                        .await?;
                }
            }
        }

        let open_left: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM ai_batches WHERE backfill_id = $1 AND status <> 'collected'",
        )
        .bind(bid)
        .fetch_one(pool)
        .await?;
        let pending: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM ai_backfill_items WHERE backfill_id = $1 AND state = 'pending'",
        )
        .bind(bid)
        .fetch_one(pool)
        .await?;
        match status.as_str() {
            "canceling" if open_left == 0 => {
                sqlx::query(
                    "UPDATE ai_backfills SET status = 'canceled', finished_at = now() WHERE id = $1",
                )
                .bind(bid)
                .execute(pool)
                .await?;
            }
            "running" if open_left == 0 && pending == 0 => {
                sqlx::query(
                    "UPDATE ai_backfills SET status = 'done', finished_at = now() WHERE id = $1",
                )
                .bind(bid)
                .execute(pool)
                .await?;
            }
            "running" if open_left == 0 => {
                if !s.backfill_enabled {
                    pause(pool, bid, "reprise désactivée dans les réglages").await?;
                } else if self.submit(pool, &key, &s, bid).await? {
                    tick.submitted += 1;
                }
            }
            _ => {}
        }
        Ok(tick)
    }

    async fn note_counts(&self, pool: &PgPool, batch: Uuid, info: &BatchInfo) -> Result<()> {
        let c = &info.request_counts;
        sqlx::query(
            "UPDATE ai_batches SET checked_at = now(), counts = $2,
                status = CASE WHEN $3 THEN 'ended' ELSE status END,
                ended_at = CASE WHEN $3 THEN now() ELSE ended_at END
             WHERE id = $1",
        )
        .bind(batch)
        .bind(json!({
            "processing": c.processing, "succeeded": c.succeeded, "errored": c.errored,
            "canceled": c.canceled, "expired": c.expired,
        }))
        .bind(info.processing_status == "ended")
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Lots `preparing` de plus de 2 minutes : leur création n'a pas été confirmée.
    /// Un lot du fournisseur créé au même moment, avec le même nombre de requêtes et
    /// encore inconnu, leur est rattaché ; sans lot correspondant après
    /// `STALE_PREPARING_MINUTES`, le lot est abandonné et ses documents renvoyés.
    async fn recover_preparing(&self, pool: &PgPool, key: &str, bid: Uuid) -> Result<()> {
        let rows: Vec<(Uuid, DateTime<Utc>, i32)> = sqlx::query_as(
            "SELECT id, created_at, requests FROM ai_batches
             WHERE backfill_id = $1 AND status = 'preparing'
               AND created_at < now() - interval '2 minutes'
             ORDER BY created_at",
        )
        .bind(bid)
        .fetch_all(pool)
        .await?;
        if rows.is_empty() {
            return Ok(());
        }
        let list = match self.anthropic.batch_list(key).await {
            Ok(l) => l,
            Err(f) => {
                tracing::warn!(
                    erreur = f.message(),
                    "liste des lots : nouvel essai plus tard"
                );
                return Ok(());
            }
        };
        let mut known: Vec<String> = sqlx::query_scalar(
            "SELECT provider_batch_id FROM ai_batches WHERE provider_batch_id IS NOT NULL",
        )
        .fetch_all(pool)
        .await?;
        for (id, created, requests) in rows {
            let found = list.iter().find(|b| {
                !known.contains(&b.id)
                    && b.request_counts.total() == u64::try_from(requests).unwrap_or(0)
                    && b.created_at.is_some_and(|t| {
                        t >= created - chrono::Duration::minutes(2)
                            && t <= created
                                + chrono::Duration::minutes(STALE_PREPARING_MINUTES.into())
                    })
            });
            if let Some(b) = found {
                sqlx::query(
                    "UPDATE ai_batches SET provider_batch_id = $2, status = 'submitted' WHERE id = $1",
                )
                .bind(id)
                .bind(&b.id)
                .execute(pool)
                .await?;
                tracing::info!(lot = %b.id, "lot non confirmé retrouvé chez le fournisseur");
                known.push(b.id.clone());
            } else if created
                < Utc::now() - chrono::Duration::minutes(STALE_PREPARING_MINUTES.into())
            {
                abandon_batch(pool, id).await?;
                tracing::info!(
                    "lot non confirmé introuvable chez le fournisseur : documents renvoyés"
                );
            }
        }
        Ok(())
    }

    /// Prépare et envoie le lot suivant. `false` : rien envoyé.
    async fn submit(&self, pool: &PgPool, key: &str, s: &super::Row, bid: Uuid) -> Result<bool> {
        let Some(m) = model(&s.model) else {
            pause(pool, bid, "modèle inconnu").await?;
            return Ok(false);
        };
        if Provider::parse(&s.provider) != Provider::Anthropic {
            pause(pool, bid, "fournisseur sans traitement par lots").await?;
            return Ok(false);
        }
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT document_id FROM ai_backfill_items WHERE backfill_id = $1 AND state = 'pending'
             ORDER BY document_id LIMIT $2",
        )
        .bind(bid)
        .bind(BATCH_SIZE as i64)
        .fetch_all(pool)
        .await?;
        let catalog = catalog_now(pool, &s.instructions).await?;
        let catalog_sha = sha(&catalog.text);
        let schema = prompt::schema();
        let today = chrono::Local::now().date_naive();
        let mut requests = Vec::new();
        let mut costs = Vec::new();
        for id in ids {
            let doc = documents::get(pool, id)
                .await
                .ok()
                .filter(|d| d.summary.deleted_at.is_none() && !d.content.trim().is_empty());
            let Some(doc) = doc else {
                sqlx::query(
                    "UPDATE ai_backfill_items SET state = 'skipped' WHERE backfill_id = $1 AND document_id = $2",
                )
                .bind(bid)
                .bind(id)
                .execute(pool)
                .await?;
                continue;
            };
            let (document, _) = prompt::document_text(
                &doc.summary.title,
                &doc.content,
                super::split_pages(&doc).is_some(),
                usize::try_from(s.max_chars).unwrap_or(12_000),
                today,
            );
            let req = Request {
                model: m.id,
                instructions: INSTRUCTIONS,
                catalog: &catalog.text,
                document: &document,
                schema: &schema,
                max_tokens: MAX_TOKENS,
                effort: EFFORT,
                images: &[],
            };
            let chars =
                INSTRUCTIONS.len() + catalog.text.len() + document.len() + schema.to_string().len();
            costs.push((m.max_cost_micros(chars) + 1) / 2);
            requests.push((id.to_string(), super::anthropic::body(&req)));
        }
        if requests.is_empty() {
            return Ok(false);
        }
        let batch = Uuid::now_v7();
        let month = current_month();
        let budget = i64::from(s.monthly_budget_cents) * 10_000;
        let refs = catalog.refs();
        let n = reserve_batch(
            pool,
            batch,
            bid,
            &month,
            m.id,
            &catalog_sha,
            &refs,
            &costs,
            budget,
        )
        .await?;
        if n == 0 {
            pause(
                pool,
                bid,
                "plafond mensuel de dépense de l'IA atteint : reprise en pause (relevez le \
                 plafond ou attendez le mois prochain, puis reprenez)",
            )
            .await?;
            return Ok(false);
        }
        requests.truncate(n);
        let doc_ids: Vec<Uuid> = requests
            .iter()
            .filter_map(|(id, _)| id.parse().ok())
            .collect();
        // Documents rattachés au lot avant l'envoi : si la réponse se perd (arrêt,
        // délai dépassé), ils ne repartent pas dans un second lot facturé.
        sqlx::query(
            "UPDATE ai_backfill_items SET state = 'submitted', batch_id = $3, attempts = attempts + 1
             WHERE backfill_id = $1 AND document_id = ANY($2)",
        )
        .bind(bid)
        .bind(&doc_ids)
        .bind(batch)
        .execute(pool)
        .await?;
        let created = self.anthropic.batch_create(key, &requests).await;
        let info = match created {
            Ok(i) => i,
            // Lot peut-être créé : retrouvé ou abandonné par `recover_preparing`.
            Err(Failure::Uncertain(msg)) => {
                tracing::warn!(
                    erreur = msg,
                    "envoi d'un lot sans confirmation : vérification plus tard"
                );
                return Ok(false);
            }
            // Refus ou service indisponible : aucun lot n'a été créé.
            Err(f) => {
                abandon_batch(pool, batch).await?;
                match f {
                    Failure::Unavailable(msg) => {
                        tracing::warn!(erreur = msg, "envoi d'un lot : nouvel essai plus tard");
                    }
                    f => pause(pool, bid, f.message()).await?,
                }
                return Ok(false);
            }
        };
        sqlx::query(
            "UPDATE ai_batches SET provider_batch_id = $2, status = 'submitted', checked_at = now()
             WHERE id = $1",
        )
        .bind(batch)
        .bind(&info.id)
        .execute(pool)
        .await?;
        audit::record(
            pool,
            &Actor {
                user_id: None,
                username: None,
                ip: None,
            },
            "ai.batch_submitted",
            Some(&bid.to_string()),
            json!({
                "provider": "anthropic",
                "model": m.id,
                "batch": info.id,
                "documents": doc_ids,
            }),
        )
        .await?;
        tracing::info!(lot = %info.id, requetes = doc_ids.len(), "lot envoyé");
        Ok(true)
    }

    /// Relève les résultats d'un lot terminé.
    #[allow(clippy::too_many_lines)]
    async fn collect(&self, pool: &PgPool, key: &str, s: &super::Row, b: &OpenBatch) -> Result<()> {
        let pid = b.provider_batch_id.as_deref().unwrap_or_default();
        let results = match self.anthropic.batch_results(key, pid).await {
            Ok(r) => r,
            // Résultats introuvables (lot supprimé, résultats expirés après 29 jours) :
            // le lot est abandonné au lieu de bloquer la reprise et sa réservation.
            Err(Failure::Rejected(msg)) => {
                return self.give_up(pool, b, &msg).await;
            }
            Err(f) => return Err(Error::Ai(f.message().to_owned())),
        };
        let canceling: bool =
            sqlx::query_scalar("SELECT status = 'canceling' FROM ai_backfills WHERE id = $1")
                .bind(b.backfill_id)
                .fetch_optional(pool)
                .await?
                .unwrap_or(false);
        let m = model(&b.model).or_else(|| model(&s.model));
        let catalog = catalog_now(pool, &s.instructions).await?;
        // Références figées à l'envoi : réponses toujours lisibles, même si le
        // catalogue a changé (élément supprimé depuis : écarté). Lot d'une version
        // antérieure, sans références : lisible seulement avec le même catalogue.
        let (catalog, same_catalog) = match &b.catalog_refs {
            Some(refs) => (catalog.with_refs(refs), true),
            None => {
                let same = sha(&catalog.text) == b.catalog_sha;
                (catalog, same)
            }
        };
        let today = chrono::Local::now().date_naive();
        let items: Vec<(Uuid, i16)> = sqlx::query_as(
            "SELECT document_id, attempts FROM ai_backfill_items WHERE batch_id = $1 AND state = 'submitted'",
        )
        .bind(b.id)
        .fetch_all(pool)
        .await?;
        let attempts: HashMap<Uuid, i16> = items.iter().copied().collect();
        let mut usage = Usage::default();
        let (mut cost, mut calls, mut failures) = (0i64, 0i32, 0i32);
        let (mut ok, mut failed, mut retried) = (0u32, 0u32, 0u32);
        let mut seen = Vec::new();
        for (cid, result) in results {
            let Ok(id) = cid.parse::<Uuid>() else {
                continue;
            };
            let Some(&tries) = attempts.get(&id) else {
                // Document purgé depuis l'envoi, ou résultat déjà traité lors d'un
                // relevé interrompu : la réponse est facturée, elle est comptée.
                if let BatchResult::Succeeded(r) = &result {
                    calls += 1;
                    let u = match r {
                        Ok(r) => Some(r.usage),
                        Err(Failure::Malformed(u, _)) => *u,
                        Err(_) => None,
                    };
                    if let Some(u) = u {
                        add(&mut usage, &u);
                        cost += m.map_or(0, |m| batch_cost(m, &u));
                    }
                }
                continue;
            };
            seen.push(id);
            let (state, error): (&str, Option<String>) = match result {
                BatchResult::Succeeded(reply) => {
                    calls += 1;
                    let reply = match reply {
                        Ok(r) => r,
                        Err(f) => {
                            failures += 1;
                            if let Failure::Malformed(Some(u), _) = &f {
                                add(&mut usage, u);
                                cost += m.map_or(0, |m| batch_cost(m, u));
                            }
                            failed += 1;
                            self.set_item(pool, b.backfill_id, id, "failed", Some(f.message()))
                                .await?;
                            continue;
                        }
                    };
                    add(&mut usage, &reply.usage);
                    cost += m.map_or(0, |m| batch_cost(m, &reply.usage));
                    match reply.outcome {
                        Outcome::Answer(a) if same_catalog => {
                            match prompt::parse(&catalog, &a, None, today) {
                                Ok(p) => {
                                    self.store(pool, id, &p).await?;
                                    ok += 1;
                                    ("done", None)
                                }
                                Err(e) => {
                                    failures += 1;
                                    failed += 1;
                                    ("failed", Some(format!("réponse non conforme ({e})")))
                                }
                            }
                        }
                        // Lot sans références figées (version antérieure) et catalogue
                        // modifié entre l'envoi et le relevé : la requête est renvoyée.
                        Outcome::Answer(_) if tries < MAX_ATTEMPTS => {
                            retried += 1;
                            ("pending", None)
                        }
                        Outcome::Answer(_) => {
                            failures += 1;
                            failed += 1;
                            (
                                "failed",
                                Some("catalogue modifié pendant le traitement".into()),
                            )
                        }
                        Outcome::Refusal(c) => {
                            failures += 1;
                            failed += 1;
                            (
                                "failed",
                                Some(format!(
                                    "refusé par le filtre de sécurité du fournisseur{}",
                                    c.map(|c| format!(" (catégorie : {c})")).unwrap_or_default()
                                )),
                            )
                        }
                        Outcome::MaxTokens => {
                            failures += 1;
                            failed += 1;
                            // Souvent une réponse qui boucle : de quoi ajuster la consigne.
                            tracing::warn!(
                                document = %id,
                                output_tokens = reply.usage.output_tokens,
                                input_tokens = reply.usage.input_tokens,
                                "reprise : réponse de l'IA interrompue à la limite de longueur"
                            );
                            ("failed", Some("réponse trop longue, interrompue".into()))
                        }
                    }
                }
                BatchResult::Errored { kind, message } => {
                    if kind != "invalid_request_error" && tries < MAX_ATTEMPTS {
                        retried += 1;
                        ("pending", None)
                    } else {
                        failed += 1;
                        ("failed", Some(format!("{kind} : {message}")))
                    }
                }
                BatchResult::Expired | BatchResult::Canceled if tries < MAX_ATTEMPTS => {
                    retried += 1;
                    ("pending", None)
                }
                BatchResult::Expired => {
                    failed += 1;
                    ("failed", Some("délai de 24 h dépassé".into()))
                }
                // Annulé par Gedeon : la campagne s'arrête, les documents restent à
                // traiter. Annulé ailleurs (console du fournisseur) : pas de renvoi
                // sans fin.
                BatchResult::Canceled if canceling => ("pending", None),
                BatchResult::Canceled => {
                    failed += 1;
                    ("failed", Some("lot annulé chez le fournisseur".into()))
                }
            };
            self.set_item(pool, b.backfill_id, id, state, error.as_deref())
                .await?;
        }
        // Requêtes sans résultat : renvoyées, ou en échec après trop d'essais.
        let given_up: Vec<Uuid> = sqlx::query_scalar::<_, Option<Uuid>>(
            "UPDATE ai_backfill_items SET state = CASE WHEN attempts < $3 THEN 'pending' ELSE 'failed' END,
                    error = CASE WHEN attempts < $3 THEN NULL ELSE 'sans résultat' END
             WHERE batch_id = $1 AND state = 'submitted' AND NOT (document_id = ANY($2))
             RETURNING CASE WHEN state = 'failed' THEN document_id END",
        )
        .bind(b.id)
        .bind(&seen)
        .bind(MAX_ATTEMPTS)
        .fetch_all(pool)
        .await?
        .into_iter()
        .flatten()
        .collect();
        for id in given_up {
            note_failure(pool, id, "sans résultat").await?;
        }
        record_batch(pool, &b.month, b.id, &usage, cost, calls, failures).await?;
        audit::record(
            pool,
            &Actor {
                user_id: None,
                username: None,
                ip: None,
            },
            "ai.batch_collected",
            Some(&b.backfill_id.to_string()),
            json!({
                "provider": "anthropic",
                "model": b.model,
                "batch": pid,
                "proposals": ok,
                "failed": failed,
                "resent": retried,
                "input_tokens": usage.input_tokens,
                "output_tokens": usage.output_tokens,
                "cache_write_tokens": usage.cache_write_tokens,
                "cache_read_tokens": usage.cache_read_tokens,
                "cost_usd": format!("{:.6}", cost as f64 / 1e6),
            }),
        )
        .await?;
        tracing::info!(
            lot = pid,
            propositions = ok,
            echecs = failed,
            renvoyees = retried,
            "résultats d'un lot relevés"
        );
        Ok(())
    }

    /// Lot dont les résultats ne peuvent pas être relevés : compté au coût réservé
    /// (prudence : il a pu être traité), documents renvoyés ou en échec selon leurs
    /// essais.
    async fn give_up(&self, pool: &PgPool, b: &OpenBatch, msg: &str) -> Result<()> {
        tracing::warn!(lot = ?b.provider_batch_id, erreur = msg, "lot abandonné : résultats introuvables");
        let reserved: i64 =
            sqlx::query_scalar("SELECT reserved_micros FROM ai_batches WHERE id = $1")
                .bind(b.id)
                .fetch_one(pool)
                .await?;
        sqlx::query(
            "UPDATE ai_backfill_items
             SET state = CASE WHEN attempts < $2 THEN 'pending' ELSE 'failed' END,
                 error = CASE WHEN attempts < $2 THEN NULL ELSE 'résultats du lot introuvables' END,
                 batch_id = NULL
             WHERE batch_id = $1 AND state = 'submitted'",
        )
        .bind(b.id)
        .bind(MAX_ATTEMPTS)
        .execute(pool)
        .await?;
        record_batch(pool, &b.month, b.id, &Usage::default(), reserved, 0, 0).await?;
        audit::record(
            pool,
            &Actor {
                user_id: None,
                username: None,
                ip: None,
            },
            "ai.batch_abandoned",
            Some(&b.backfill_id.to_string()),
            json!({ "batch": b.provider_batch_id, "error": msg, "cost_usd": format!("{:.6}", reserved as f64 / 1e6) }),
        )
        .await?;
        Ok(())
    }

    async fn set_item(
        &self,
        pool: &PgPool,
        backfill: Uuid,
        id: Uuid,
        state: &str,
        error: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE ai_backfill_items SET state = $3, error = $4,
                    batch_id = CASE WHEN $3 = 'pending' THEN NULL ELSE batch_id END
             WHERE backfill_id = $1 AND document_id = $2",
        )
        .bind(backfill)
        .bind(id)
        .bind(state)
        .bind(error)
        .execute(pool)
        .await?;
        if state == "failed" {
            note_failure(pool, id, error.unwrap_or("erreur inconnue")).await?;
        }
        Ok(())
    }

    /// Enregistre la proposition ; marque l'écart avec le classement existant.
    async fn store(&self, pool: &PgPool, id: Uuid, p: &super::Proposal) -> Result<()> {
        let Ok(doc) = documents::get(pool, id).await else {
            return Ok(());
        };
        sqlx::query("UPDATE documents SET ai_gap = $2 WHERE id = $1")
            .bind(id)
            .bind(has_gap(&doc, p))
            .execute(pool)
            .await?;
        // La proposition devient des candidats de l'IA (sauf document confirmé) ;
        // l'état est recalculé par le worker.
        super::store_proposal(pool, id, p).await?;
        crate::jobs::enqueue(
            pool,
            crate::jobs::RECOMPUTE,
            id,
            crate::jobs::PRIORITY_BACKGROUND,
        )
        .await
    }
}

fn add(total: &mut Usage, u: &Usage) {
    total.input_tokens += u.input_tokens;
    total.output_tokens += u.output_tokens;
    total.cache_write_tokens += u.cache_write_tokens;
    total.cache_read_tokens += u.cache_read_tokens;
}

/// Échec définitif de la reprise : noté sur le document (fiche, filtre « Échec de
/// l'IA ») pour un classement à la main ; effacé par la prochaine proposition réussie.
async fn note_failure(pool: &PgPool, id: Uuid, reason: &str) -> Result<()> {
    sqlx::query("UPDATE documents SET ai_error = $2 WHERE id = $1")
        .bind(id)
        .bind(format!("reprise du fonds : {reason}"))
        .execute(pool)
        .await?;
    Ok(())
}

/// Écart examiné : le document quitte la liste « écart IA ».
pub async fn clear_gap(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE documents SET ai_gap = false WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cout_en_lot() {
        let haiku = model(super::super::DEFAULT_MODEL).unwrap();
        let u = Usage {
            input_tokens: 1_000,
            output_tokens: 200,
            cache_write_tokens: 2_000,
            cache_read_tokens: 0,
        };
        assert_eq!(batch_cost(haiku, &u), 225);
        assert_eq!(sha("a").len(), 64);
    }
}
