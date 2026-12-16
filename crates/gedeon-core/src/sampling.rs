//! Échantillon « à contrôler » et garde-fou de l'auto-confirmation (F-64).
//!
//! Parmi les documents qui auraient été auto-confirmés, un tirage au hasard en fait
//! passer certains `à contrôler` (paliers repris à chaque activation : tous les
//! premiers, puis une part, puis une part plus faible). À leur validation, chaque
//! valeur que l'auto-confirmation aurait retenue est comparée à la valeur confirmée :
//! sans changement, succès ; corrigée, erreur. Trop d'erreurs sur les derniers
//! contrôles suspend l'auto-confirmation, jusqu'à sa reprise par un administrateur.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use crate::Result;
use crate::ai::Level;
use crate::audit::{self, Actor};
use crate::candidates::{Candidate, Evaluation, Key, Settings, Source, Val};

/// Nombre de contrôles sur lesquels porte le garde-fou.
pub const GUARD_WINDOW: i64 = 100;

/// Part (de 0 à 1) des documents tirés au sort après `drawn` contrôles depuis
/// l'activation.
pub fn rate(s: &Settings, drawn: i64) -> f64 {
    if drawn < i64::from(s.sample_full) {
        1.0
    } else if drawn < i64::from(s.sample_mid_until) {
        f64::from(s.sample_mid_rate) / 100.0
    } else {
        f64::from(s.sample_rate) / 100.0
    }
}

/// Contrôles tirés depuis le début des paliers en cours.
async fn drawn(db: &mut PgConnection, s: &Settings) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM sample_controls WHERE drawn_at >= $1")
            .bind(s.sampling_since)
            .fetch_one(&mut *db)
            .await?,
    )
}

/// Tirage pour un document qui serait auto-confirmé : `true`, il passe à contrôler.
pub async fn draw(db: &mut PgConnection, s: &Settings) -> Result<bool> {
    let p = rate(s, drawn(db, s).await?);
    Ok(p >= 1.0 || (p > 0.0 && rand::random::<f64>() < p))
}

/// Valeur d'un champ mesuré.
#[derive(Debug, Clone, PartialEq)]
struct Measured {
    value: Value,
    ai_level: Option<Level>,
    sources: Vec<Source>,
}

/// Champs mesurés : catégorie, correspondant, date, étiquettes (ensemble), champs de la
/// catégorie retenue. Clé : (`field`, identifiant de champ).
pub struct Snapshot(BTreeMap<(&'static str, Option<Uuid>), Measured>);

impl Snapshot {
    /// Au moins une valeur retenue vient d'une autre source qu'un humain : il y a
    /// quelque chose à contrôler.
    pub fn measurable(&self) -> bool {
        self.0.values().any(|m| !m.sources.is_empty())
    }
}

fn json_of(v: &Val) -> Value {
    match v {
        Val::None => Value::Null,
        Val::Id(u) => json!(u),
        Val::New(n) => json!({ "new": n.name }),
        Val::Date(d) => json!(d),
        Val::Tag(b) => json!(b),
        Val::Json(v) => v.clone(),
    }
}

/// Valeurs retenues automatiquement. Un champ déjà fixé par un humain n'est pas mesuré.
pub fn measure(cands: &[Candidate], s: &Settings, category_fields: &[Uuid]) -> Snapshot {
    let e = Evaluation::new(cands, s);
    let level = |key: Key, v: &Val| {
        cands
            .iter()
            .filter(|c| {
                c.key == key && c.source == Source::Ai && c.value == *v && c.stale_at.is_none()
            })
            .find_map(|c| Level::from_method(&c.method))
    };
    let mut out = BTreeMap::new();
    let mut one = |name: &'static str, id: Option<Uuid>, key: Key| {
        let f = e.fields.get(&key);
        if f.is_some_and(|f| f.human) {
            return;
        }
        let (value, sources, lvl) = match f.and_then(|f| f.retained.as_ref()) {
            Some(r) => (json_of(&r.value), r.sources.clone(), level(key, &r.value)),
            None => (Value::Null, Vec::new(), None),
        };
        out.insert(
            (name, id),
            Measured {
                value,
                ai_level: lvl,
                sources,
            },
        );
    };
    one("category", None, Key::Category);
    one("correspondent", None, Key::Correspondent);
    one("date", None, Key::Date);
    for f in category_fields {
        one("custom", Some(*f), Key::Custom(*f));
    }
    if !e
        .fields
        .values()
        .any(|f| matches!(f.key, Key::Tag(_)) && f.human)
    {
        let mut tags: Vec<Uuid> = e.tags();
        tags.sort();
        let mut sources: Vec<Source> = Vec::new();
        for f in e.fields.values().filter(|f| matches!(f.key, Key::Tag(_))) {
            for s in f.retained.iter().flat_map(|r| &r.sources) {
                if !sources.contains(s) {
                    sources.push(*s);
                }
            }
        }
        out.insert(
            ("tags", None),
            Measured {
                value: json!(tags),
                ai_level: None,
                sources,
            },
        );
    }
    Snapshot(out)
}

/// Ouvre le contrôle d'un document tiré au sort : valeurs retenues automatiquement.
pub async fn snapshot(db: &mut PgConnection, id: Uuid, snap: &Snapshot) -> Result<()> {
    let control: Uuid = match sqlx::query_scalar(
        "SELECT id FROM sample_controls WHERE document_id = $1 AND checked_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?
    {
        Some(c) => c,
        None => {
            let c = Uuid::now_v7();
            sqlx::query("INSERT INTO sample_controls (id, document_id) VALUES ($1, $2)")
                .bind(c)
                .bind(id)
                .execute(&mut *db)
                .await?;
            c
        }
    };
    sqlx::query("DELETE FROM sample_fields WHERE control_id = $1")
        .bind(control)
        .execute(&mut *db)
        .await?;
    for ((field, field_id), m) in &snap.0 {
        sqlx::query(
            "INSERT INTO sample_fields (control_id, field, field_id, auto_value, ai_level, sources)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(control)
        .bind(*field)
        .bind(*field_id)
        .bind(&m.value)
        .bind(m.ai_level.map(Level::method))
        .bind(
            m.sources
                .iter()
                .map(|s| s.origin().to_owned())
                .collect::<Vec<_>>(),
        )
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Le document n'est plus à contrôler (il ne serait plus auto-confirmé) : contrôle
/// ouvert abandonné.
pub async fn drop_open(db: &mut PgConnection, id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM sample_controls WHERE document_id = $1 AND checked_at IS NULL")
        .bind(id)
        .execute(&mut *db)
        .await?;
    Ok(())
}

/// Valeurs confirmées d'un document, dans la forme des valeurs mesurées.
pub struct Finals {
    pub category: Option<Uuid>,
    pub correspondent: Option<Uuid>,
    pub date: Option<chrono::NaiveDate>,
    pub tags: Vec<Uuid>,
    pub fields: BTreeMap<Uuid, Value>,
}

/// Validation d'un document `à contrôler` : mesure champ par champ, puis garde-fou.
pub async fn checked(pool: &PgPool, id: Uuid, finals: &Finals, actor: &Actor) -> Result<()> {
    let control: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM sample_controls WHERE document_id = $1 AND checked_at IS NULL",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let Some(control) = control else {
        return Ok(());
    };
    let rows: Vec<(String, Option<Uuid>, Value)> = sqlx::query_as(
        "SELECT field, field_id, auto_value FROM sample_fields WHERE control_id = $1",
    )
    .bind(control)
    .fetch_all(pool)
    .await?;
    let mut tags = finals.tags.clone();
    tags.sort();
    let mut error = false;
    let mut tx = pool.begin().await?;
    for (field, field_id, auto) in rows {
        let fin = match (field.as_str(), field_id) {
            ("category", _) => json!(finals.category),
            ("correspondent", _) => json!(finals.correspondent),
            ("date", _) => json!(finals.date),
            ("tags", _) => json!(tags),
            ("custom", Some(f)) => finals.fields.get(&f).cloned().unwrap_or(Value::Null),
            _ => continue,
        };
        let ok = fin == auto;
        error |= !ok;
        sqlx::query(
            "UPDATE sample_fields SET final_value = $3, ok = $4
             WHERE control_id = $1 AND field = $2 AND field_id IS NOT DISTINCT FROM $5",
        )
        .bind(control)
        .bind(&field)
        .bind(&fin)
        .bind(ok)
        .bind(field_id)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE sample_controls SET checked_at = now(), user_id = $2, error = $3 WHERE id = $1",
    )
    .bind(control)
    .bind(actor.user_id)
    .bind(error)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    guard(pool).await
}

/// Garde-fou : plus de `guard_errors` % d'erreurs sur les 100 derniers contrôles
/// suspend l'auto-confirmation (tout redescend à l'humain).
pub async fn guard(pool: &PgPool) -> Result<()> {
    let s = crate::candidates::settings(pool).await?;
    if s.suspended_at.is_some() || !s.auto_confirm {
        return Ok(());
    }
    let errors: i64 = sqlx::query_scalar(
        "SELECT count(*) FILTER (WHERE error) FROM (
             SELECT error FROM sample_controls WHERE checked_at IS NOT NULL
             ORDER BY checked_at DESC LIMIT $1) t",
    )
    .bind(GUARD_WINDOW)
    .fetch_one(pool)
    .await?;
    if errors * 100 <= i64::from(s.guard_errors) * GUARD_WINDOW {
        return Ok(());
    }
    sqlx::query("UPDATE classification_settings SET suspended_at = now()")
        .execute(pool)
        .await?;
    sqlx::query("UPDATE documents SET status = 'unconfirmed' WHERE status IN ('auto', 'sample')")
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM sample_controls WHERE checked_at IS NULL")
        .execute(pool)
        .await?;
    audit::record(
        pool,
        &Actor::default(),
        "classification.auto_confirm_suspended",
        None,
        json!({ "errors": errors, "window": GUARD_WINDOW, "threshold": s.guard_errors }),
    )
    .await?;
    tracing::warn!(
        erreurs = errors,
        "auto-confirmation suspendue par le garde-fou (trop d'erreurs à l'échantillon)"
    );
    Ok(())
}

/// Reprise manuelle après une suspension : les paliers repartent du début.
pub async fn resume(pool: &PgPool, actor: &Actor) -> Result<()> {
    let n = sqlx::query(
        "UPDATE classification_settings SET suspended_at = NULL, sampling_since = now()
         WHERE suspended_at IS NOT NULL",
    )
    .execute(pool)
    .await?
    .rows_affected();
    if n > 0 {
        audit::record(
            pool,
            actor,
            "classification.auto_confirm_resumed",
            None,
            json!({}),
        )
        .await?;
        crate::candidates::enqueue_recompute(pool, "NOT d.returned").await?;
    }
    Ok(())
}

// --- Mesures -------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Rate {
    /// Champ (`category`, `custom`…), niveau de l'IA ou `total`.
    pub key: String,
    pub field_id: Option<Uuid>,
    pub checks: i64,
    pub errors: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stats {
    /// Contrôles tirés depuis le début des paliers en cours.
    pub drawn: i64,
    /// Part tirée au sort pour le prochain document (0 à 1).
    pub rate: f64,
    /// Contrôles validés (depuis toujours).
    pub checks: i64,
    pub errors: i64,
    /// Garde-fou : contrôles et erreurs parmi les 100 derniers.
    pub recent_checks: i64,
    pub recent_errors: i64,
    pub by_field: Vec<Rate>,
    pub by_level: Vec<Rate>,
    /// Documents à contrôler en attente de validation.
    pub pending: i64,
    pub sampling_since: DateTime<Utc>,
    pub suspended_at: Option<DateTime<Utc>>,
}

pub async fn stats(pool: &PgPool) -> Result<Stats> {
    let s = crate::candidates::settings(pool).await?;
    let mut conn = pool.acquire().await?;
    let drawn = drawn(&mut conn, &s).await?;
    let (checks, errors): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE error) FROM sample_controls
         WHERE checked_at IS NOT NULL",
    )
    .fetch_one(&mut *conn)
    .await?;
    let (recent_checks, recent_errors): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE error) FROM (
             SELECT error FROM sample_controls WHERE checked_at IS NOT NULL
             ORDER BY checked_at DESC LIMIT $1) t",
    )
    .bind(GUARD_WINDOW)
    .fetch_one(&mut *conn)
    .await?;
    let by_field: Vec<Rate> = sqlx::query_as(
        "SELECT f.field AS key, f.field_id, count(*) AS checks,
                count(*) FILTER (WHERE NOT f.ok) AS errors
         FROM sample_fields f JOIN sample_controls c ON c.id = f.control_id
         WHERE c.checked_at IS NOT NULL
         GROUP BY f.field, f.field_id ORDER BY f.field, f.field_id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let by_level: Vec<Rate> = sqlx::query_as(
        "SELECT f.ai_level AS key, NULL::uuid AS field_id, count(*) AS checks,
                count(*) FILTER (WHERE NOT f.ok) AS errors
         FROM sample_fields f JOIN sample_controls c ON c.id = f.control_id
         WHERE c.checked_at IS NOT NULL AND f.ai_level IS NOT NULL
         GROUP BY f.ai_level ORDER BY f.ai_level",
    )
    .fetch_all(&mut *conn)
    .await?;
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM documents WHERE status = 'sample' AND deleted_at IS NULL",
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(Stats {
        rate: rate(&s, drawn),
        drawn,
        checks,
        errors,
        recent_checks,
        recent_errors,
        by_field,
        by_level,
        pending,
        sampling_since: s.sampling_since,
        suspended_at: s.suspended_at,
    })
}
