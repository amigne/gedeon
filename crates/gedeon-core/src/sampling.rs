//! Échantillon « à contrôler » et garde-fou de l'auto-confirmation (F-64).
//!
//! Parmi les documents qui auraient été auto-confirmés, un tirage au hasard en fait
//! passer certains `à contrôler` (paliers repris à chaque activation : tous les
//! premiers, puis une part, puis une part plus faible). À leur validation, chaque
//! valeur que l'auto-confirmation aurait retenue est comparée à la valeur confirmée :
//! sans changement, succès ; corrigée, erreur ; laissée vide puis remplie, manquante
//! (comptée à part). Trop d'erreurs sur un champ décisif (catégorie, correspondant,
//! date) parmi les contrôles depuis la dernière relance suspend l'auto-confirmation,
//! jusqu'à sa reprise par un administrateur (issue #95).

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

/// Contrôles d'un champ nécessaires avant que le garde-fou puisse suspendre.
pub const GUARD_MIN: i64 = 20;

/// Champs dont les erreurs peuvent suspendre l'auto-confirmation. Les étiquettes et les
/// champs personnalisés sont mesurés et affichés, sans suspendre.
pub const DECISIVE: [&str; 3] = ["category", "correspondent", "date"];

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

/// Contrôles validés nécessaires depuis la dernière relance avant toute
/// auto-confirmation hors échantillon : le minimum du garde-fou, au plus le premier
/// palier (issue #85).
pub fn needed(s: &Settings) -> i64 {
    GUARD_MIN.min(i64::from(s.sample_full))
}

/// Contrôles validés depuis la dernière relance (activation ou reprise).
async fn checked_since(db: &mut PgConnection, s: &Settings) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM sample_controls WHERE checked_at IS NOT NULL AND checked_at >= $1",
    )
    .bind(s.sampling_since)
    .fetch_one(&mut *db)
    .await?)
}

/// Auto-confirmation retenue (issue #85) : tant que le premier palier n'est pas assez
/// contrôlé, un document qui serait auto-confirmé sans être tiré reste non confirmé.
/// Il est réévalué quand le nombre de contrôles requis est atteint.
pub async fn held(db: &mut PgConnection, s: &Settings) -> Result<bool> {
    Ok(checked_since(db, s).await? < needed(s))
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

/// Valeurs automatiques recalculées pour un document déjà à contrôler : la mesure suit la
/// valeur affichée. Un champ fixé depuis par un humain n'est plus dans `snap` : il garde la
/// valeur qui a été corrigée (issue #154).
pub async fn refresh(db: &mut PgConnection, id: Uuid, snap: &Snapshot) -> Result<()> {
    for ((field, field_id), m) in &snap.0 {
        sqlx::query(
            "UPDATE sample_fields f SET auto_value = $4, ai_level = $5, sources = $6
             FROM sample_controls c
             WHERE c.id = f.control_id AND c.document_id = $1 AND c.checked_at IS NULL
               AND f.field = $2 AND f.field_id IS NOT DISTINCT FROM $3
               AND f.auto_value <> $4",
        )
        .bind(id)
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

/// Fusion de correspondants : contrôles ouverts mis à jour (issue #154).
pub async fn replace_correspondent(db: &mut PgConnection, from: Uuid, to: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE sample_fields f SET auto_value = $2 FROM sample_controls c
         WHERE c.id = f.control_id AND c.checked_at IS NULL
           AND f.field = 'correspondent' AND f.auto_value = $1",
    )
    .bind(json!(from))
    .bind(json!(to))
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Fusion d'étiquettes : contrôles ouverts mis à jour (issue #154).
pub async fn replace_tag(db: &mut PgConnection, from: Uuid, to: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE sample_fields f SET auto_value =
                (SELECT jsonb_agg(DISTINCT CASE WHEN t = $1 THEN $2 ELSE t END)
                 FROM jsonb_array_elements_text(f.auto_value) t)
         FROM sample_controls c
         WHERE c.id = f.control_id AND c.checked_at IS NULL
           AND f.field = 'tags' AND f.auto_value ? $1",
    )
    .bind(from.to_string())
    .bind(to.to_string())
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Un champ décisif du contrôle ouvert a-t-il été fixé par un humain depuis le tirage ?
pub async fn corrected(db: &mut PgConnection, id: Uuid, snap: &Snapshot) -> Result<bool> {
    let human: Vec<&str> = DECISIVE
        .into_iter()
        .filter(|f| !snap.0.contains_key(&(*f, None)))
        .collect();
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sample_controls c JOIN sample_fields f ON f.control_id = c.id
                        WHERE c.document_id = $1 AND c.checked_at IS NULL AND f.field = ANY($2))",
    )
    .bind(id)
    .bind(human)
    .fetch_one(&mut *db)
    .await?)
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
    // Étiquettes mesurées : ni technique (provenance d'un import), ni supprimée du
    // catalogue depuis le tirage.
    let measured_tags: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM tags WHERE NOT technical")
        .fetch_all(pool)
        .await?;
    let tag_set = |v: &[Uuid]| {
        let mut t: Vec<Uuid> = v
            .iter()
            .copied()
            .filter(|id| measured_tags.contains(id))
            .collect();
        t.sort();
        t.dedup();
        t
    };
    let mut error = false;
    let mut tx = pool.begin().await?;
    for (field, field_id, auto) in rows {
        let (auto, fin) = match (field.as_str(), field_id) {
            ("category", _) => (auto, json!(finals.category)),
            ("correspondent", _) => (auto, json!(finals.correspondent)),
            ("date", _) => (auto, json!(finals.date)),
            ("tags", _) => {
                let before: Vec<Uuid> = serde_json::from_value(auto).unwrap_or_default();
                (json!(tag_set(&before)), json!(tag_set(&finals.tags)))
            }
            ("custom", Some(f)) => (auto, finals.fields.get(&f).cloned().unwrap_or(Value::Null)),
            _ => continue,
        };
        let (ok, missing) = compare(&auto, &fin);
        error |= !ok && !missing && DECISIVE.contains(&field.as_str());
        sqlx::query(
            "UPDATE sample_fields SET final_value = $3, ok = $4, missing = $6
             WHERE control_id = $1 AND field = $2 AND field_id IS NOT DISTINCT FROM $5",
        )
        .bind(control)
        .bind(&field)
        .bind(&fin)
        .bind(ok)
        .bind(field_id)
        .bind(missing)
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
    guard(pool).await?;
    release(pool).await
}

/// Premier palier assez contrôlé (exactement le nombre requis, pour ne le faire
/// qu'une fois) : les documents retenus sont réévalués (issue #85).
async fn release(pool: &PgPool) -> Result<()> {
    let s = crate::candidates::settings(pool).await?;
    if !s.auto_active() || needed(&s) == 0 {
        return Ok(());
    }
    let mut conn = pool.acquire().await?;
    if checked_since(&mut conn, &s).await? == needed(&s) {
        drop(conn);
        crate::candidates::enqueue_recompute(pool, "NOT d.returned AND d.status = 'unconfirmed'")
            .await?;
    }
    Ok(())
}

/// Compare la valeur retenue automatiquement à la valeur confirmée :
/// `(inchangée, manquante)`. Manquante : laissée vide (ou, pour les étiquettes, sans
/// aucune retirée) puis complétée par l'humain ; ni succès ni erreur.
fn compare(auto: &Value, fin: &Value) -> (bool, bool) {
    if auto == fin {
        return (true, false);
    }
    let missing = match (auto, fin) {
        (Value::Null, _) => true,
        (Value::Array(a), Value::Array(f)) => a.iter().all(|x| f.contains(x)),
        _ => false,
    };
    (false, missing)
}

/// Contrôles et erreurs d'un champ dans la fenêtre du garde-fou.
#[derive(Debug, Clone, FromRow)]
struct FieldCount {
    field: String,
    checks: i64,
    errors: i64,
}

/// Fenêtre du garde-fou : les 100 derniers contrôles validés depuis la dernière relance
/// (activation ou reprise, `sampling_since`) ; les plus anciens restent dans
/// l'historique sans compter (issue #87).
const WINDOW: &str = "SELECT id, error FROM sample_controls
     WHERE checked_at IS NOT NULL AND checked_at >= $1
     ORDER BY checked_at DESC LIMIT $2";

/// Garde-fou : sur un champ décisif, plus de `guard_errors` % d'erreurs parmi au moins
/// 20 contrôles de la fenêtre suspend l'auto-confirmation. Suspension douce : les
/// documents auto-confirmés non vérifiés redescendent à `non confirmé`, ceux à
/// contrôler restent en place (ils servent à mesurer).
pub async fn guard(pool: &PgPool) -> Result<()> {
    let s = crate::candidates::settings(pool).await?;
    if s.suspended_at.is_some() || !s.auto_confirm {
        return Ok(());
    }
    let counts: Vec<FieldCount> = sqlx::query_as(&format!(
        "SELECT f.field, count(*) AS checks,
                count(*) FILTER (WHERE NOT f.ok AND NOT f.missing) AS errors
         FROM sample_fields f JOIN ({WINDOW}) w ON w.id = f.control_id
         WHERE f.field = ANY($3) AND f.ok IS NOT NULL
         GROUP BY f.field ORDER BY f.field"
    ))
    .bind(s.sampling_since)
    .bind(GUARD_WINDOW)
    .bind(&DECISIVE[..])
    .fetch_all(pool)
    .await?;
    let Some(over) = counts
        .iter()
        .filter(|c| c.checks >= GUARD_MIN && c.errors * 100 > i64::from(s.guard_errors) * c.checks)
        .max_by(|a, b| (a.errors * b.checks).cmp(&(b.errors * a.checks)))
    else {
        return Ok(());
    };
    let reason = json!({
        "field": over.field,
        "checks": over.checks,
        "errors": over.errors,
        "threshold": s.guard_errors,
    });
    sqlx::query("UPDATE classification_settings SET suspended_at = now(), suspended_reason = $1")
        .bind(&reason)
        .execute(pool)
        .await?;
    sqlx::query("UPDATE documents SET status = 'unconfirmed' WHERE status = 'auto'")
        .execute(pool)
        .await?;
    audit::record(
        pool,
        &Actor::default(),
        "classification.auto_confirm_suspended",
        None,
        reason,
    )
    .await?;
    tracing::warn!(
        champ = %over.field,
        controles = over.checks,
        erreurs = over.errors,
        "auto-confirmation suspendue par le garde-fou (trop d'erreurs à l'échantillon)"
    );
    Ok(())
}

/// Reprise manuelle après une suspension : les paliers et la fenêtre du garde-fou
/// repartent du début.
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
    /// Valeurs laissées vides puis remplies (hors erreurs).
    pub missing: i64,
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
    /// Garde-fou : contrôles et erreurs parmi les 100 derniers depuis la dernière
    /// relance.
    pub recent_checks: i64,
    pub recent_errors: i64,
    /// Fenêtre du garde-fou, par champ.
    pub recent_by_field: Vec<Rate>,
    /// Auto-confirmation retenue jusqu'à `needed` contrôles validés depuis la dernière
    /// relance (`checked_since`).
    pub held: bool,
    pub needed: i64,
    pub checked_since: i64,
    /// Champs décisifs et nombre minimal de contrôles avant suspension.
    pub decisive: [&'static str; 3],
    pub guard_min: i64,
    pub by_field: Vec<Rate>,
    pub by_level: Vec<Rate>,
    /// Documents à contrôler en attente de validation.
    pub pending: i64,
    pub sampling_since: DateTime<Utc>,
    pub suspended_at: Option<DateTime<Utc>>,
    /// Champ et taux en cause dans la dernière suspension.
    pub suspended_reason: Option<Value>,
}

pub async fn stats(pool: &PgPool) -> Result<Stats> {
    let s = crate::candidates::settings(pool).await?;
    let mut conn = pool.acquire().await?;
    let drawn = drawn(&mut conn, &s).await?;
    let checked_since = checked_since(&mut conn, &s).await?;
    let (checks, errors): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE error) FROM sample_controls
         WHERE checked_at IS NOT NULL",
    )
    .fetch_one(&mut *conn)
    .await?;
    let (recent_checks, recent_errors): (i64, i64) = sqlx::query_as(&format!(
        "SELECT count(*), count(*) FILTER (WHERE error) FROM ({WINDOW}) t"
    ))
    .bind(s.sampling_since)
    .bind(GUARD_WINDOW)
    .fetch_one(&mut *conn)
    .await?;
    let recent_by_field: Vec<Rate> = sqlx::query_as(&format!(
        "SELECT f.field AS key, f.field_id, count(*) AS checks,
                count(*) FILTER (WHERE NOT f.ok AND NOT f.missing) AS errors,
                count(*) FILTER (WHERE f.missing) AS missing
         FROM sample_fields f JOIN ({WINDOW}) w ON w.id = f.control_id
         WHERE f.ok IS NOT NULL
         GROUP BY f.field, f.field_id ORDER BY f.field, f.field_id"
    ))
    .bind(s.sampling_since)
    .bind(GUARD_WINDOW)
    .fetch_all(&mut *conn)
    .await?;
    let by_field: Vec<Rate> = sqlx::query_as(
        "SELECT f.field AS key, f.field_id, count(*) AS checks,
                count(*) FILTER (WHERE NOT f.ok AND NOT f.missing) AS errors,
                count(*) FILTER (WHERE f.missing) AS missing
         FROM sample_fields f JOIN sample_controls c ON c.id = f.control_id
         WHERE c.checked_at IS NOT NULL
         GROUP BY f.field, f.field_id ORDER BY f.field, f.field_id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let by_level: Vec<Rate> = sqlx::query_as(
        "SELECT f.ai_level AS key, NULL::uuid AS field_id, count(*) AS checks,
                count(*) FILTER (WHERE NOT f.ok AND NOT f.missing) AS errors,
                count(*) FILTER (WHERE f.missing) AS missing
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
    let suspended_reason: Option<Value> = if s.suspended_at.is_some() {
        sqlx::query_scalar("SELECT suspended_reason FROM classification_settings")
            .fetch_optional(&mut *conn)
            .await?
            .flatten()
    } else {
        None
    };
    Ok(Stats {
        rate: rate(&s, drawn),
        drawn,
        checks,
        errors,
        recent_checks,
        recent_errors,
        recent_by_field,
        held: s.auto_active() && checked_since < needed(&s),
        needed: needed(&s),
        checked_since,
        decisive: DECISIVE,
        guard_min: GUARD_MIN,
        by_field,
        by_level,
        pending,
        sampling_since: s.sampling_since,
        suspended_at: s.suspended_at,
        suspended_reason,
    })
}
