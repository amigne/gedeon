//! Valeurs candidates et auto-confirmation (F-64).
//!
//! Chaque champ d'un document reçoit des **candidats** : une valeur, sa source
//! (humain, import, Gedeon, IA), sa méthode et sa confiance. Les candidats d'une même
//! valeur se combinent (1 − ∏(1 − p), le meilleur score par source ; au sein de
//! Gedeon, le meilleur score des méthodes, sans les combiner). La **valeur retenue**
//! (meilleur score ; étiquette à partir de 50 %) est écrite dans les colonnes du
//! document, si bien que la recherche, les filtres et les échéances l'utilisent
//! telle quelle.
//!
//! L'**état** est calculé : `auto` si chaque champ du minimum (catégorie, date,
//! correspondant, champs obligatoires de la catégorie retenue) est auto-confirmable
//! (85 % au moins et 30 points d'avance sur le deuxième, ou un candidat à 100 %),
//! sinon `unconfirmed`. Seul un humain confirme (`confirmed`) ; un document confirmé
//! est exclu de tout recalcul.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use crate::audit::{self, Actor};
use crate::documents::Status;
use crate::storage::Storage;
use crate::suggest::NewCorrespondent;
use crate::text::fold;
use crate::{Error, Result, catalog, jobs};

/// Score minimal d'une étiquette pour être retenue.
pub const TAG_MIN: f32 = 0.5;
/// Tolérance de comparaison des scores (stockés en `real`).
const EPS: f32 = 1e-4;

// --- Types -------------------------------------------------------------------------

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, sqlx::Type, Serialize, Deserialize,
)]
#[sqlx(type_name = "candidate_source", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Human,
    Import,
    Gedeon,
    Ai,
}

impl Source {
    /// Nom écrit dans `metadata.json` (§6 du périmètre).
    pub fn origin(self) -> &'static str {
        match self {
            Source::Human => "humain",
            Source::Import => "import",
            Source::Gedeon => "gedeon",
            Source::Ai => "ia",
        }
    }

    pub fn from_origin(s: &str) -> Option<Self> {
        match s {
            "humain" | "human" => Some(Source::Human),
            "import" => Some(Source::Import),
            "gedeon" => Some(Source::Gedeon),
            "ia" | "ai" => Some(Source::Ai),
            _ => None,
        }
    }
}

/// Champ d'un document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Category,
    Correspondent,
    Date,
    Tag(Uuid),
    Custom(Uuid),
}

impl Key {
    pub fn field(self) -> &'static str {
        match self {
            Key::Category => "category",
            Key::Correspondent => "correspondent",
            Key::Date => "date",
            Key::Tag(_) => "tag",
            Key::Custom(_) => "custom",
        }
    }

    fn tag_id(self) -> Option<Uuid> {
        match self {
            Key::Tag(t) => Some(t),
            _ => None,
        }
    }

    fn field_id(self) -> Option<Uuid> {
        match self {
            Key::Custom(f) => Some(f),
            _ => None,
        }
    }
}

/// Valeur proposée. `None` : la source affirme qu'il n'y a pas de valeur.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    None,
    /// Catégorie ou correspondant du catalogue.
    Id(Uuid),
    /// Correspondant absent du catalogue.
    New(NewCorrespondent),
    Date(NaiveDate),
    /// Étiquette présente (`true`) ou retirée par un humain (`false`).
    Tag(bool),
    /// Valeur d'un champ personnalisé (validée).
    Json(Value),
}

impl Val {
    /// Clé de regroupement : deux candidats de même clé proposent la même valeur.
    fn group_key(&self) -> String {
        match self {
            Val::None => "∅".into(),
            Val::Id(u) => u.to_string(),
            Val::New(n) => format!("new:{}", fold(n.name.trim())),
            Val::Date(d) => d.to_string(),
            Val::Tag(b) => b.to_string(),
            Val::Json(v) => v.to_string(),
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Val::None) || matches!(self, Val::Json(Value::Null))
    }
}

/// Candidat enregistré.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: Uuid,
    pub key: Key,
    pub value: Val,
    pub source: Source,
    pub method: String,
    pub reason: String,
    pub confidence: f32,
    pub user_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub stale_at: Option<DateTime<Utc>>,
}

/// Candidat à enregistrer.
#[derive(Debug, Clone, PartialEq)]
pub struct New {
    pub key: Key,
    pub value: Val,
    pub source: Source,
    pub method: String,
    pub reason: String,
    pub confidence: f32,
}

impl New {
    #[allow(clippy::self_named_constructors)]
    pub fn new(key: Key, value: Val, source: Source, method: &str, confidence: f32) -> Self {
        Self {
            key,
            value,
            source,
            method: method.to_owned(),
            reason: String::new(),
            confidence: confidence.clamp(0.0, 1.0),
        }
    }

    pub fn because(mut self, reason: impl Into<String>) -> Self {
        self.reason = reason.into();
        self
    }

    fn same_as(&self, c: &Candidate) -> bool {
        self.key == c.key
            && self.value.group_key() == c.value.group_key()
            && self.source == c.source
            && self.method == c.method
            && self.reason == c.reason
            && (self.confidence - c.confidence).abs() < EPS
    }
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    field: String,
    category_id: Option<Uuid>,
    correspondent_id: Option<Uuid>,
    new_correspondent: Option<Value>,
    date_value: Option<NaiveDate>,
    tag_id: Option<Uuid>,
    field_id: Option<Uuid>,
    value: Option<Value>,
    source: Source,
    method: String,
    reason: String,
    confidence: f32,
    user_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    stale_at: Option<DateTime<Utc>>,
}

impl Row {
    fn into_candidate(self) -> Option<Candidate> {
        let (key, value) = match self.field.as_str() {
            "category" => (Key::Category, self.category_id.map_or(Val::None, Val::Id)),
            "correspondent" => (
                Key::Correspondent,
                match (self.correspondent_id, self.new_correspondent) {
                    (Some(id), _) => Val::Id(id),
                    (None, Some(n)) => serde_json::from_value(n).map_or(Val::None, Val::New),
                    (None, None) => Val::None,
                },
            ),
            "date" => (Key::Date, self.date_value.map_or(Val::None, Val::Date)),
            "tag" => (
                Key::Tag(self.tag_id?),
                Val::Tag(self.value.as_ref().and_then(Value::as_bool).unwrap_or(true)),
            ),
            "custom" => (
                Key::Custom(self.field_id?),
                match self.value {
                    None | Some(Value::Null) => Val::None,
                    Some(v) => Val::Json(v),
                },
            ),
            _ => return None,
        };
        Some(Candidate {
            id: self.id,
            key,
            value,
            source: self.source,
            method: self.method,
            reason: self.reason,
            confidence: self.confidence,
            user_id: self.user_id,
            created_at: self.created_at,
            stale_at: self.stale_at,
        })
    }
}

const COLUMNS: &str = "id, field, category_id, correspondent_id, new_correspondent, date_value,
     tag_id, field_id, value, source, method, reason, confidence, user_id, created_at, stale_at";

/// Candidats actifs (non caducs) d'un document.
pub async fn active(db: &mut PgConnection, id: Uuid) -> Result<Vec<Candidate>> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM document_candidates
         WHERE document_id = $1 AND stale_at IS NULL ORDER BY created_at, id"
    ))
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows.into_iter().filter_map(Row::into_candidate).collect())
}

/// Tous les candidats d'un document, caducs compris (historique).
pub async fn all(pool: &PgPool, id: Uuid) -> Result<Vec<Candidate>> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM document_candidates WHERE document_id = $1
         ORDER BY created_at, id"
    ))
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().filter_map(Row::into_candidate).collect())
}

async fn insert(db: &mut PgConnection, id: Uuid, c: &New, user: Option<Uuid>) -> Result<()> {
    let (category, correspondent, newc, date, value) = match &c.value {
        Val::None => (None, None, None, None, None),
        Val::Id(u) => match c.key {
            Key::Category => (Some(*u), None, None, None, None),
            _ => (None, Some(*u), None, None, None),
        },
        Val::New(n) => (None, None, serde_json::to_value(n).ok(), None, None),
        Val::Date(d) => (None, None, None, Some(*d), None),
        Val::Tag(b) => (None, None, None, None, Some(json!(b))),
        Val::Json(v) => (None, None, None, None, Some(v.clone())),
    };
    sqlx::query(
        "INSERT INTO document_candidates (id, document_id, field, category_id, correspondent_id,
             new_correspondent, date_value, tag_id, field_id, value, source, method, reason,
             confidence, user_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(c.key.field())
    .bind(category)
    .bind(correspondent)
    .bind(newc)
    .bind(date)
    .bind(c.key.tag_id())
    .bind(c.key.field_id())
    .bind(value)
    .bind(c.source)
    .bind(&c.method)
    .bind(c.reason.chars().take(300).collect::<String>())
    .bind(c.confidence)
    .bind(user)
    .execute(&mut *db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            Error::Validation("valeur inconnue du catalogue".into())
        }
        _ => e.into(),
    })?;
    Ok(())
}

async fn mark_stale(db: &mut PgConnection, ids: &[Uuid]) -> Result<()> {
    if !ids.is_empty() {
        sqlx::query("UPDATE document_candidates SET stale_at = now() WHERE id = ANY($1)")
            .bind(ids)
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

/// Périmètre d'un remplacement : candidats d'une source, éventuellement limités à
/// certaines méthodes (ou à toutes sauf certaines).
#[derive(Debug, Clone, Copy)]
pub enum Scope<'a> {
    All,
    Only(&'a [&'a str]),
    Except(&'a [&'a str]),
}

impl Scope<'_> {
    fn contains(&self, method: &str) -> bool {
        match self {
            Scope::All => true,
            Scope::Only(m) => m.contains(&method),
            Scope::Except(m) => !m.contains(&method),
        }
    }
}

/// Remplace les candidats actifs d'une source (dans le périmètre donné) par `new` :
/// un candidat identique est gardé, les autres deviennent caducs (jamais supprimés).
/// Retourne `true` si quelque chose a changé.
pub async fn replace(
    db: &mut PgConnection,
    id: Uuid,
    source: Source,
    scope: Scope<'_>,
    new: &[New],
) -> Result<bool> {
    let current: Vec<Candidate> = active(db, id)
        .await?
        .into_iter()
        .filter(|c| c.source == source && scope.contains(&c.method))
        .collect();
    let mut kept = vec![false; new.len()];
    let mut stale = Vec::new();
    for c in &current {
        match new
            .iter()
            .enumerate()
            .find(|(i, n)| !kept[*i] && n.same_as(c))
        {
            Some((i, _)) => kept[i] = true,
            None => stale.push(c.id),
        }
    }
    mark_stale(db, &stale).await?;
    let mut changed = !stale.is_empty();
    for (n, k) in new.iter().zip(kept) {
        if !k && n.source == source {
            insert(db, id, n, None).await?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Ajoute des candidats (sans toucher aux autres).
pub async fn add(db: &mut PgConnection, id: Uuid, new: &[New]) -> Result<()> {
    for n in new {
        insert(db, id, n, None).await?;
    }
    Ok(())
}

/// Valeurs saisies ou choisies par un humain : finales (100 %). Les valeurs humaines
/// précédentes des mêmes champs deviennent caduques.
pub async fn add_human(
    db: &mut PgConnection,
    id: Uuid,
    values: &[(Key, Val)],
    user: Option<Uuid>,
    method: &str,
) -> Result<()> {
    for (key, value) in values {
        sqlx::query(
            "UPDATE document_candidates SET stale_at = now()
             WHERE document_id = $1 AND stale_at IS NULL AND source = 'human' AND field = $2
               AND tag_id IS NOT DISTINCT FROM $3 AND field_id IS NOT DISTINCT FROM $4",
        )
        .bind(id)
        .bind(key.field())
        .bind(key.tag_id())
        .bind(key.field_id())
        .execute(&mut *db)
        .await?;
        let n = New::new(*key, value.clone(), Source::Human, method, 1.0);
        insert(db, id, &n, user).await?;
    }
    Ok(())
}

// --- Calcul ------------------------------------------------------------------------

/// Réglages du classement.
#[derive(Debug, Clone, Copy, Serialize, FromRow)]
pub struct Settings {
    pub auto_confirm: bool,
    pub auto_confirm_changed_at: Option<DateTime<Utc>>,
    /// Seuil (en %) du meilleur candidat d'un champ auto-confirmable.
    pub threshold: i16,
    /// Avance minimale (en points) sur le deuxième candidat.
    pub gap: i16,
    /// Confiance (en %) des niveaux « élevé », « moyen » et « faible » de l'IA.
    pub ai_high: i16,
    pub ai_medium: i16,
    pub ai_low: i16,
    /// Paliers de l'échantillon « à contrôler » : tous les documents jusqu'à
    /// `sample_full` contrôles, puis `sample_mid_rate` % jusqu'à `sample_mid_until`,
    /// puis `sample_rate` %.
    pub sample_full: i32,
    pub sample_mid_until: i32,
    pub sample_mid_rate: i16,
    pub sample_rate: i16,
    /// Garde-fou : erreurs tolérées (en %) sur les 100 derniers contrôles.
    pub guard_errors: i16,
    /// Début des paliers en cours (dernière activation ou reprise).
    pub sampling_since: DateTime<Utc>,
    /// Auto-confirmation suspendue par le garde-fou.
    pub suspended_at: Option<DateTime<Utc>>,
    /// Confiances des sources (en %) : étiquette fixée par la source d'arrivée,
    /// QR-facture, import, méthodes de Gedeon qui lisent le texte.
    pub conf_arrival: i16,
    pub conf_qr: i16,
    pub conf_import: i16,
    pub conf_text: i16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_confirm: true,
            auto_confirm_changed_at: None,
            threshold: 85,
            gap: 30,
            ai_high: 75,
            ai_medium: 50,
            ai_low: 25,
            sample_full: 100,
            sample_mid_until: 300,
            sample_mid_rate: 10,
            sample_rate: 2,
            guard_errors: 5,
            sampling_since: DateTime::<Utc>::MIN_UTC,
            suspended_at: None,
            conf_arrival: 100,
            conf_qr: 100,
            conf_import: 75,
            conf_text: 50,
        }
    }
}

/// Confiance (de 0 à 1) d'un réglage en %.
pub fn pct(v: i16) -> f32 {
    f32::from(v) / 100.0
}

impl Settings {
    /// Auto-confirmation en vigueur : activée et non suspendue par le garde-fou.
    pub fn auto_active(&self) -> bool {
        self.auto_confirm && self.suspended_at.is_none()
    }

    /// Confiance d'un niveau de l'IA.
    pub fn ai_confidence(&self, level: crate::ai::Level) -> f32 {
        f32::from(match level {
            crate::ai::Level::High => self.ai_high,
            crate::ai::Level::Medium => self.ai_medium,
            crate::ai::Level::Low => self.ai_low,
        }) / 100.0
    }

    fn threshold(&self) -> f32 {
        f32::from(self.threshold) / 100.0
    }

    fn gap(&self) -> f32 {
        f32::from(self.gap) / 100.0
    }
}

pub async fn settings(db: impl sqlx::PgExecutor<'_>) -> Result<Settings> {
    Ok(sqlx::query_as(
        "SELECT auto_confirm, auto_confirm_changed_at, threshold, gap, ai_high, ai_medium, ai_low,
                sample_full, sample_mid_until, sample_mid_rate, sample_rate, guard_errors,
                sampling_since, suspended_at, conf_arrival, conf_qr, conf_import, conf_text
         FROM classification_settings",
    )
    .fetch_optional(db)
    .await?
    .unwrap_or_default())
}

/// Valeur d'un champ et son score.
#[derive(Debug, Clone)]
pub struct Scored {
    pub value: Val,
    pub score: f32,
    /// Sources en jeu, la plus forte d'abord.
    pub sources: Vec<Source>,
}

impl Scored {
    pub fn origin(&self) -> Source {
        self.sources.first().copied().unwrap_or(Source::Gedeon)
    }
}

/// Évaluation d'un champ.
#[derive(Debug, Clone)]
pub struct FieldEval {
    pub key: Key,
    /// Valeur retenue (absente : étiquette sous 50 %, ou valeur proposée seulement).
    pub retained: Option<Scored>,
    /// Valeurs proposées, de la plus forte à la plus faible.
    pub options: Vec<Scored>,
    /// Le champ peut être auto-confirmé.
    pub confirmable: bool,
    /// Valeur fixée par un humain (finale).
    pub human: bool,
}

/// Combinaison des confiances de sources indépendantes.
pub fn combine(p: impl IntoIterator<Item = f32>) -> f32 {
    1.0 - p
        .into_iter()
        .fold(1.0, |acc, x| acc * (1.0 - x.clamp(0.0, 1.0)))
}

/// Évalue un champ à partir de ses candidats actifs.
pub fn evaluate_field(key: Key, cands: &[&Candidate], s: &Settings) -> FieldEval {
    // Valeur humaine : finale, la plus récente l'emporte.
    if let Some(h) = cands
        .iter()
        .filter(|c| c.source == Source::Human)
        .max_by_key(|c| (c.created_at, c.id))
    {
        let scored = Scored {
            value: h.value.clone(),
            score: 1.0,
            sources: vec![Source::Human],
        };
        let mut options = scores(cands);
        options.retain(|o| o.value.group_key() != h.value.group_key());
        options.insert(0, scored.clone());
        let retained = match (key, &h.value) {
            (Key::Tag(_), Val::Tag(false)) => None,
            _ => Some(scored),
        };
        return FieldEval {
            key,
            retained,
            options,
            confirmable: true,
            human: true,
        };
    }
    let options = scores(cands);
    let best = options.first();
    let second = options.get(1).map_or(0.0, |o| o.score);
    let confirmable = best.is_some_and(|b| {
        let full = b.score >= 1.0 - EPS;
        (full && second < 1.0 - EPS)
            || (b.score + EPS >= s.threshold() && b.score - second + EPS >= s.gap())
    });
    let retained = match key {
        Key::Tag(_) => best
            .filter(|b| matches!(b.value, Val::Tag(true)) && b.score + EPS >= TAG_MIN)
            .cloned(),
        _ => best.cloned(),
    };
    FieldEval {
        key,
        retained,
        options,
        confirmable,
        human: false,
    }
}

/// Méthode de Gedeon qui lit le texte du document comme l'IA (nom, date, habitude,
/// documents semblables) : son accord avec l'IA n'est pas une preuve indépendante, un
/// texte piégé pouvant orienter l'un et l'autre (issue #27). La QR-facture et les
/// règles écrites par l'utilisateur comptent, elles, comme des preuves distinctes.
///
/// La date fait exception : elle vient toujours du texte, faute d'autre témoin ; la
/// règle la plafonnerait à la confiance de l'IA et empêcherait toute
/// auto-confirmation. Une fausse date ne passe donc seule que si la catégorie et le
/// correspondant sont, eux, appuyés par une preuve indépendante du texte.
fn reads_text_like_ai(c: &Candidate) -> bool {
    c.source == Source::Gedeon && c.key != Key::Date && !matches!(c.method.as_str(), "qr" | "rule")
}

/// Valeur proposée et ses preuves.
struct Group {
    key: String,
    value: Val,
    /// Meilleure confiance par source (affichage, ordre des sources).
    by_source: BTreeMap<Source, f32>,
    /// Meilleure confiance des méthodes de Gedeon qui lisent le texte comme l'IA.
    gedeon_text: f32,
    /// Meilleure confiance des autres méthodes de Gedeon (QR-facture, règles).
    gedeon_other: f32,
    /// Date du dernier candidat.
    at: DateTime<Utc>,
}

impl Group {
    /// Score : sources indépendantes combinées. Les méthodes de Gedeon ne se cumulent
    /// pas entre elles (la meilleure compte) ; l'IA se combine avec une QR-facture ou
    /// une règle, mais pas avec une méthode qui lit le même texte : avec celle-ci,
    /// seule la plus forte des deux compte. Sans source forte (humain, import, source
    /// d'arrivée, QR-facture, règle), l'IA ne peut donc pas atteindre le seuil
    /// d'auto-confirmation par le seul accord avec le texte.
    fn score(&self) -> f32 {
        let ai = self.by_source.get(&Source::Ai).copied().unwrap_or(0.0);
        let gedeon_and_ai = combine([self.gedeon_other, ai]).max(self.gedeon_text);
        let others = self
            .by_source
            .iter()
            .filter(|(s, _)| !matches!(s, Source::Ai | Source::Gedeon))
            .map(|(_, p)| *p);
        combine(others.chain(std::iter::once(gedeon_and_ai)))
    }
}

/// Scores des valeurs proposées : meilleure confiance par source, sources
/// indépendantes combinées (voir [`Group::score`]).
fn scores(cands: &[&Candidate]) -> Vec<Scored> {
    let mut groups: Vec<Group> = Vec::new();
    for c in cands {
        let k = c.value.group_key();
        let g = match groups.iter_mut().position(|g| g.key == k) {
            Some(i) => &mut groups[i],
            None => {
                groups.push(Group {
                    key: k,
                    value: c.value.clone(),
                    by_source: BTreeMap::new(),
                    gedeon_text: 0.0,
                    gedeon_other: 0.0,
                    at: c.created_at,
                });
                groups.last_mut().expect("groupe ajouté")
            }
        };
        let p = g.by_source.entry(c.source).or_insert(0.0);
        *p = p.max(c.confidence);
        if c.source == Source::Gedeon {
            let slot = if reads_text_like_ai(c) {
                &mut g.gedeon_text
            } else {
                &mut g.gedeon_other
            };
            *slot = slot.max(c.confidence);
        }
        g.at = g.at.max(c.created_at);
    }
    let mut out: Vec<(Scored, DateTime<Utc>)> = groups
        .into_iter()
        .map(|g| {
            let score = g.score();
            let mut sources: Vec<(Source, f32)> = g.by_source.into_iter().collect();
            sources.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            (
                Scored {
                    value: g.value,
                    score,
                    sources: sources.into_iter().map(|s| s.0).collect(),
                },
                g.at,
            )
        })
        .collect();
    // Plus fort score d'abord ; à égalité, le plus récent.
    out.sort_by(|a, b| b.0.score.total_cmp(&a.0.score).then(b.1.cmp(&a.1)));
    out.into_iter().map(|(s, _)| s).collect()
}

/// Évaluation de tous les champs d'un document.
#[derive(Debug, Clone, Default)]
pub struct Evaluation {
    pub fields: BTreeMap<Key, FieldEval>,
}

impl Evaluation {
    pub fn new(cands: &[Candidate], s: &Settings) -> Self {
        let mut by_key: BTreeMap<Key, Vec<&Candidate>> = BTreeMap::new();
        for c in cands.iter().filter(|c| c.stale_at.is_none()) {
            by_key.entry(c.key).or_default().push(c);
        }
        Self {
            fields: by_key
                .into_iter()
                .map(|(k, v)| (k, evaluate_field(k, &v, s)))
                .collect(),
        }
    }

    pub fn retained(&self, key: Key) -> Option<&Val> {
        self.fields
            .get(&key)
            .and_then(|f| f.retained.as_ref())
            .map(|r| &r.value)
    }

    pub fn category(&self) -> Option<Uuid> {
        match self.retained(Key::Category) {
            Some(Val::Id(u)) => Some(*u),
            _ => None,
        }
    }

    pub fn correspondent(&self) -> Option<Uuid> {
        match self.retained(Key::Correspondent) {
            Some(Val::Id(u)) => Some(*u),
            _ => None,
        }
    }

    pub fn date(&self) -> Option<NaiveDate> {
        match self.retained(Key::Date) {
            Some(Val::Date(d)) => Some(*d),
            _ => None,
        }
    }

    pub fn tags(&self) -> Vec<Uuid> {
        self.fields
            .values()
            .filter_map(|f| match (f.key, &f.retained) {
                (Key::Tag(t), Some(r)) if matches!(r.value, Val::Tag(true)) => Some(t),
                _ => None,
            })
            .collect()
    }

    /// Valeurs retenues des champs personnalisés : ceux de la catégorie retenue, et
    /// ceux qu'un humain a saisis.
    pub fn custom(&self, category_fields: &[Uuid]) -> HashMap<Uuid, Value> {
        self.fields
            .values()
            .filter_map(|f| match (f.key, &f.retained) {
                (Key::Custom(id), Some(r)) if category_fields.contains(&id) || f.human => {
                    match &r.value {
                        Val::Json(v) if !v.is_null() => Some((id, v.clone())),
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect()
    }

    /// Champs du minimum qui empêchent l'auto-confirmation (vide : document
    /// auto-confirmable).
    pub fn blocking(&self, required: &[Uuid]) -> Vec<Key> {
        let mut out = Vec::new();
        let ok = |key: Key, accept: &dyn Fn(&Val) -> bool| {
            self.fields.get(&key).is_some_and(|f| {
                f.confirmable && f.retained.as_ref().is_some_and(|r| accept(&r.value))
            })
        };
        if !ok(Key::Category, &|v| matches!(v, Val::Id(_))) {
            out.push(Key::Category);
        }
        if !ok(Key::Date, &|v| matches!(v, Val::Date(_) | Val::None)) {
            out.push(Key::Date);
        }
        if !ok(Key::Correspondent, &|v| matches!(v, Val::Id(_) | Val::None)) {
            out.push(Key::Correspondent);
        }
        for f in required {
            if !ok(Key::Custom(*f), &|v| !v.is_none()) {
                out.push(Key::Custom(*f));
            }
        }
        out
    }
}

/// Champs obligatoires d'une catégorie, et tous ses champs.
async fn category_fields(
    db: &mut PgConnection,
    category: Option<Uuid>,
) -> Result<(Vec<Uuid>, Vec<Uuid>)> {
    let Some(c) = category else {
        return Ok((Vec::new(), Vec::new()));
    };
    let rows: Vec<(Uuid, bool)> =
        sqlx::query_as("SELECT field_id, required FROM category_fields WHERE category_id = $1")
            .bind(c)
            .fetch_all(&mut *db)
            .await?;
    Ok((
        rows.iter().filter(|r| r.1).map(|r| r.0).collect(),
        rows.iter().map(|r| r.0).collect(),
    ))
}

/// Écrit les valeurs retenues dans les colonnes du document.
async fn write_values(
    db: &mut PgConnection,
    id: Uuid,
    e: &Evaluation,
    all_fields: &[Uuid],
) -> Result<()> {
    sqlx::query(
        "UPDATE documents SET category_id = $2, correspondent_id = $3, document_date = $4
         WHERE id = $1",
    )
    .bind(id)
    .bind(e.category())
    .bind(e.correspondent())
    .bind(e.date())
    .execute(&mut *db)
    .await?;
    let tags = e.tags();
    sqlx::query("DELETE FROM document_tags WHERE document_id = $1 AND NOT (tag_id = ANY($2))")
        .bind(id)
        .bind(&tags)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO document_tags (document_id, tag_id) SELECT $1, unnest($2::uuid[])
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(&tags)
    .execute(&mut *db)
    .await?;
    let values = e.custom(all_fields);
    let keep: Vec<Uuid> = values.keys().copied().collect();
    sqlx::query(
        "DELETE FROM document_field_values WHERE document_id = $1 AND NOT (field_id = ANY($2))",
    )
    .bind(id)
    .bind(&keep)
    .execute(&mut *db)
    .await?;
    for (field, value) in values {
        sqlx::query(
            "INSERT INTO document_field_values (document_id, field_id, value) VALUES ($1, $2, $3)
             ON CONFLICT (document_id, field_id) DO UPDATE SET value = EXCLUDED.value",
        )
        .bind(id)
        .bind(field)
        .bind(value)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Recalcule la valeur retenue et l'état d'un document (sauf s'il est confirmé ou
/// dans la corbeille), puis réécrit son `metadata.json`.
/// Tous les champs du minimum ont-ils un candidat à 100 % ? (Pas d'appel à l'IA.)
pub async fn minimum_certain(pool: &PgPool, id: Uuid) -> Result<bool> {
    let mut conn = pool.acquire().await?;
    let s = settings(&mut *conn).await?;
    let cands = active(&mut conn, id).await?;
    let e = Evaluation::new(&cands, &s);
    let (required, _) = category_fields(&mut conn, e.category()).await?;
    let mut keys = vec![Key::Category, Key::Date, Key::Correspondent];
    keys.extend(required.into_iter().map(Key::Custom));
    Ok(keys.iter().all(|k| {
        e.fields
            .get(k)
            .and_then(|f| f.retained.as_ref())
            .is_some_and(|r| r.score >= 1.0 && !matches!(r.value, Val::New(_)))
    }))
}

pub async fn recompute(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    let row: Option<(Status, bool, bool, bool)> = sqlx::query_as(
        "SELECT status, deleted_at IS NOT NULL, returned, ai_pending FROM documents
         WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, deleted, returned, ai_pending)) = row else {
        return Ok(());
    };
    if status == Status::Confirmed || deleted {
        return Ok(());
    }
    let s = settings(&mut *tx).await?;
    let mut cands = active(&mut tx, id).await?;
    let mut e = Evaluation::new(&cands, &s);
    // Correspondant nouveau retenu, proposé par l'IA au niveau moyen ou élevé : créé
    // (« créé automatiquement ») ; au niveau faible, il reste un candidat à choisir.
    if let Some(Val::New(n)) = e.retained(Key::Correspondent).cloned()
        && cands.iter().any(|c| {
            c.key == Key::Correspondent
                && c.source == Source::Ai
                && matches!(c.method.as_str(), "high" | "medium")
                && matches!(&c.value, Val::New(m) if fold(m.name.trim()) == fold(n.name.trim()))
        })
    {
        // Nom seul : les alias proposés par l'IA, tirés du texte du document, ne sont pas
        // enregistrés sans validation humaine (un document piégé pourrait y glisser les
        // noms d'un autre correspondant, issue #26). Ils restent visibles dans le
        // candidat ; l'utilisateur les ajoute s'il le souhaite.
        let created = catalog::ensure_correspondent(pool, &n.name, &[], "ai").await?;
        sqlx::query(
            "UPDATE document_candidates SET correspondent_id = $2, new_correspondent = NULL
             WHERE document_id = $1 AND field = 'correspondent' AND new_correspondent IS NOT NULL
               AND lower(new_correspondent->>'name') = lower($3)",
        )
        .bind(id)
        .bind(created)
        .bind(&n.name)
        .execute(&mut *tx)
        .await?;
        cands = active(&mut tx, id).await?;
        e = Evaluation::new(&cands, &s);
    }
    let (required, all_fields) = category_fields(&mut tx, e.category()).await?;
    write_values(&mut tx, id, &e, &all_fields).await?;
    // État calculé après la réponse de l'IA (ou son échec définitif).
    let eligible = !returned && !ai_pending && e.blocking(&required).is_empty();
    let auto = s.auto_active() && eligible;
    // Un document qui serait auto-confirmé peut être tiré au sort pour contrôle.
    // Rien à mesurer (toutes les valeurs fixées par un humain) : pas de tirage.
    let snap = crate::sampling::measure(&cands, &s, &all_fields);
    // Suspension par le garde-fou : un document à contrôler le reste (issue #95).
    let keep_sample = s.auto_confirm && s.suspended_at.is_some() && eligible;
    // Valeur mesurée corrigée par un humain : le contrôle reste ouvert, même si un champ
    // obligatoire manque maintenant, sinon l'erreur ne serait pas comptée (issue #196).
    let keep_sample = keep_sample
        || (status == Status::Sample
            && s.auto_confirm
            && !returned
            && crate::sampling::corrected(&mut tx, id, &snap).await?);
    let new_status = match (auto, status) {
        (false, Status::Sample) if keep_sample => Status::Sample,
        (false, _) => Status::Unconfirmed,
        (true, Status::Auto | Status::Sample) => status,
        (true, _) if snap.measurable() && crate::sampling::draw(&mut tx, &s).await? => {
            Status::Sample
        }
        // Premier palier pas encore assez contrôlé : retenu (issue #85), sauf s'il n'y
        // a rien à mesurer (toutes les valeurs fixées par un humain).
        (true, _) if snap.measurable() && crate::sampling::held(&mut tx, &s).await? => {
            Status::Unconfirmed
        }
        (true, _) => Status::Auto,
    };
    if new_status == Status::Sample && status != Status::Sample {
        crate::sampling::snapshot(&mut tx, id, &snap).await?;
    } else if new_status == Status::Sample {
        crate::sampling::refresh(&mut tx, id, &snap).await?;
    } else if status == Status::Sample && new_status != Status::Sample {
        crate::sampling::drop_open(&mut tx, id).await?;
    }
    if new_status != status {
        sqlx::query("UPDATE documents SET status = $2 WHERE id = $1")
            .bind(id)
            .bind(new_status)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if new_status != status && matches!(new_status, Status::Auto | Status::Sample) {
        audit::record(
            pool,
            &Actor::default(),
            if new_status == Status::Auto {
                "document.auto_confirmed"
            } else {
                "document.sampled"
            },
            Some(&id.to_string()),
            json!({}),
        )
        .await?;
    }
    // Valeurs arrêtées (ou corrigées) : titre d'après le modèle (issue #91).
    if matches!(new_status, Status::Auto | Status::Sample) {
        crate::titles::refresh(pool, id, &Actor::default(), false).await?;
    }
    crate::documents::sync_metadata(pool, storage, id).await
}

/// Met en file le recalcul des documents non confirmés choisis par `filter` (clause
/// SQL sur `d`, sans paramètre).
pub async fn enqueue_recompute(pool: &PgPool, filter: &str) -> Result<u64> {
    Ok(sqlx::query(&format!(
        "INSERT INTO jobs (kind, document_id, priority)
         SELECT $1, d.id, $2 FROM documents d
         WHERE d.status <> 'confirmed' AND d.deleted_at IS NULL AND ({filter})
         ON CONFLICT (kind, document_id) WHERE status = 'queued' DO NOTHING"
    ))
    .bind(jobs::RECOMPUTE)
    .bind(jobs::PRIORITY_FOLLOW_UP)
    .execute(pool)
    .await?
    .rows_affected())
}

// --- Réglages ----------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SettingsInput {
    pub auto_confirm: bool,
    pub threshold: i16,
    pub gap: i16,
    /// Confiances des niveaux de l'IA ; absentes : inchangées.
    #[serde(default)]
    pub ai_high: Option<i16>,
    #[serde(default)]
    pub ai_medium: Option<i16>,
    #[serde(default)]
    pub ai_low: Option<i16>,
    /// Paliers de l'échantillon et garde-fou ; absents : inchangés.
    #[serde(default)]
    pub sample_full: Option<i32>,
    #[serde(default)]
    pub sample_mid_until: Option<i32>,
    #[serde(default)]
    pub sample_mid_rate: Option<i16>,
    #[serde(default)]
    pub sample_rate: Option<i16>,
    #[serde(default)]
    pub guard_errors: Option<i16>,
    /// Confiances des sources ; absentes : inchangées.
    #[serde(default)]
    pub conf_arrival: Option<i16>,
    #[serde(default)]
    pub conf_qr: Option<i16>,
    #[serde(default)]
    pub conf_import: Option<i16>,
    #[serde(default)]
    pub conf_text: Option<i16>,
}

/// Enregistre les réglages ; journalise l'activation ou la désactivation et
/// recalcule les documents concernés.
pub async fn save_settings(
    pool: &PgPool,
    input: &SettingsInput,
    actor: &Actor,
) -> Result<Settings> {
    if !(50..=100).contains(&input.threshold) {
        return Err(Error::Validation("seuil : de 50 à 100 %".into()));
    }
    if !(0..=100).contains(&input.gap) {
        return Err(Error::Validation("écart : de 0 à 100 points".into()));
    }
    let before = settings(pool).await?;
    let high = input.ai_high.unwrap_or(before.ai_high);
    let medium = input.ai_medium.unwrap_or(before.ai_medium);
    let low = input.ai_low.unwrap_or(before.ai_low);
    if ![high, medium, low].iter().all(|p| (0..=100).contains(p)) || high < medium || medium < low {
        return Err(Error::Validation(
            "confiances de l'IA : de 0 à 100 %, élevé ≥ moyen ≥ faible".into(),
        ));
    }
    let full = input.sample_full.unwrap_or(before.sample_full);
    let mid_until = input.sample_mid_until.unwrap_or(before.sample_mid_until);
    let mid_rate = input.sample_mid_rate.unwrap_or(before.sample_mid_rate);
    let rate = input.sample_rate.unwrap_or(before.sample_rate);
    let guard = input.guard_errors.unwrap_or(before.guard_errors);
    if full < 0
        || mid_until < 0
        || ![mid_rate, rate, guard]
            .iter()
            .all(|p| (0..=100).contains(p))
    {
        return Err(Error::Validation(
            "échantillon : nombres de contrôles positifs, parts et seuil de 0 à 100 %".into(),
        ));
    }
    let sources = (
        input.conf_arrival.unwrap_or(before.conf_arrival),
        input.conf_qr.unwrap_or(before.conf_qr),
        input.conf_import.unwrap_or(before.conf_import),
        input.conf_text.unwrap_or(before.conf_text),
    );
    if ![sources.0, sources.1, sources.2, sources.3]
        .iter()
        .all(|p| (0..=100).contains(p))
    {
        return Err(Error::Validation(
            "confiances des sources : de 0 à 100 %".into(),
        ));
    }
    sqlx::query(
        "UPDATE classification_settings SET auto_confirm = $1, threshold = $2, gap = $3,
             ai_high = $4, ai_medium = $5, ai_low = $6,
             sample_full = $7, sample_mid_until = $8, sample_mid_rate = $9, sample_rate = $10,
             guard_errors = $11, conf_arrival = $12, conf_qr = $13, conf_import = $14,
             conf_text = $15,
             -- Paliers repris du début à chaque activation.
             sampling_since = CASE WHEN $1 AND NOT auto_confirm THEN now()
                                   ELSE sampling_since END,
             auto_confirm_changed_at = CASE WHEN auto_confirm <> $1 THEN now()
                                            ELSE auto_confirm_changed_at END,
             updated_at = now()",
    )
    .bind(input.auto_confirm)
    .bind(input.threshold)
    .bind(input.gap)
    .bind(high)
    .bind(medium)
    .bind(low)
    .bind(full)
    .bind(mid_until)
    .bind(mid_rate)
    .bind(rate)
    .bind(guard)
    .bind(sources.0)
    .bind(sources.1)
    .bind(sources.2)
    .bind(sources.3)
    .execute(pool)
    .await?;
    let sources_changed = sources
        != (
            before.conf_arrival,
            before.conf_qr,
            before.conf_import,
            before.conf_text,
        );
    if sources_changed {
        // Candidats des documents non confirmés : nouvelle confiance par source.
        sqlx::query(
            "UPDATE document_candidates c SET confidence = CASE
                 WHEN c.source = 'import' AND c.method = 'arrival' THEN $1
                 WHEN c.source = 'gedeon' AND c.method = 'qr' THEN $2
                 WHEN c.source = 'import' THEN $3
                 ELSE $4 END / 100.0
             FROM documents d
             WHERE d.id = c.document_id AND d.status <> 'confirmed'
               AND (c.source = 'import'
                    OR (c.source = 'gedeon' AND c.method IN ('qr', 'name', 'date', 'similar', 'habit')))",
        )
        .bind(f32::from(sources.0))
        .bind(f32::from(sources.1))
        .bind(f32::from(sources.2))
        .bind(f32::from(sources.3))
        .execute(pool)
        .await?;
        audit::record(
            pool,
            actor,
            "classification.source_confidences_changed",
            None,
            json!({ "arrival": sources.0, "qr": sources.1, "import": sources.2, "text": sources.3 }),
        )
        .await?;
    }
    let levels_changed =
        sources_changed || (high, medium, low) != (before.ai_high, before.ai_medium, before.ai_low);
    if (high, medium, low) != (before.ai_high, before.ai_medium, before.ai_low) {
        // Candidats de l'IA des documents non confirmés : nouvelle confiance.
        sqlx::query(
            "UPDATE document_candidates c SET confidence = CASE c.method
                 WHEN 'high' THEN $1 WHEN 'medium' THEN $2 ELSE $3 END / 100.0
             FROM documents d
             WHERE d.id = c.document_id AND d.status <> 'confirmed' AND c.source = 'ai'
               AND c.method IN ('high', 'medium', 'low')",
        )
        .bind(f32::from(high))
        .bind(f32::from(medium))
        .bind(f32::from(low))
        .execute(pool)
        .await?;
        audit::record(
            pool,
            actor,
            "classification.ai_levels_changed",
            None,
            json!({ "high": high, "medium": medium, "low": low }),
        )
        .await?;
    }
    if before.auto_confirm != input.auto_confirm {
        audit::record(
            pool,
            actor,
            if input.auto_confirm {
                "classification.auto_confirm_enabled"
            } else {
                "classification.auto_confirm_disabled"
            },
            None,
            json!({}),
        )
        .await?;
    }
    if !input.auto_confirm {
        // Plus aucun document au-delà de « non confirmé ».
        sqlx::query(
            "UPDATE documents SET status = 'unconfirmed' WHERE status IN ('auto', 'sample')",
        )
        .execute(pool)
        .await?;
        sqlx::query("DELETE FROM sample_controls WHERE checked_at IS NULL")
            .execute(pool)
            .await?;
    }
    if levels_changed {
        enqueue_recompute(pool, "true").await?;
    } else if input.auto_confirm
        && (!before.auto_confirm || before.threshold != input.threshold || before.gap != input.gap)
    {
        enqueue_recompute(pool, "NOT d.returned").await?;
    }
    settings(pool).await
}

// --- Affichage ---------------------------------------------------------------------

/// Candidat tel que renvoyé par l'API.
#[derive(Debug, Clone, Serialize)]
pub struct CandidateOut {
    pub id: Uuid,
    pub field: &'static str,
    /// Étiquette ou champ personnalisé concerné.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_id: Option<Uuid>,
    /// Identifiant, date, booléen (étiquette) ou valeur ; `null` : « aucune valeur ».
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_correspondent: Option<NewCorrespondent>,
    pub source: Source,
    pub method: String,
    pub reason: String,
    pub confidence: f32,
    pub created_at: DateTime<Utc>,
    pub stale_at: Option<DateTime<Utc>>,
}

fn val_json(v: &Val) -> (Value, Option<NewCorrespondent>) {
    match v {
        Val::None => (Value::Null, None),
        Val::Id(u) => (json!(u), None),
        Val::New(n) => (Value::Null, Some(n.clone())),
        Val::Date(d) => (json!(d), None),
        Val::Tag(b) => (json!(b), None),
        Val::Json(v) => (v.clone(), None),
    }
}

fn key_id(k: Key) -> Option<Uuid> {
    k.tag_id().or(k.field_id())
}

impl From<&Candidate> for CandidateOut {
    fn from(c: &Candidate) -> Self {
        let (value, new_correspondent) = val_json(&c.value);
        Self {
            id: c.id,
            field: c.key.field(),
            field_id: key_id(c.key),
            value,
            new_correspondent,
            source: c.source,
            method: c.method.clone(),
            reason: c.reason.clone(),
            confidence: c.confidence,
            created_at: c.created_at,
            stale_at: c.stale_at,
        }
    }
}

/// Valeur proposée d'un champ, avec son score.
#[derive(Debug, Clone, Serialize)]
pub struct OptionOut {
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_correspondent: Option<NewCorrespondent>,
    pub score: f32,
    pub sources: Vec<Source>,
}

/// Évaluation d'un champ telle que renvoyée par l'API.
#[derive(Debug, Clone, Serialize)]
pub struct FieldOut {
    pub field: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_id: Option<Uuid>,
    /// La valeur retenue est la première option.
    pub retained: bool,
    pub confirmable: bool,
    pub human: bool,
    pub options: Vec<OptionOut>,
}

impl From<&FieldEval> for FieldOut {
    fn from(f: &FieldEval) -> Self {
        Self {
            field: f.key.field(),
            field_id: key_id(f.key),
            retained: f.retained.is_some(),
            confirmable: f.confirmable,
            human: f.human,
            options: f
                .options
                .iter()
                .map(|o| {
                    let (value, new_correspondent) = val_json(&o.value);
                    OptionOut {
                        value,
                        new_correspondent,
                        score: o.score,
                        sources: o.sources.clone(),
                    }
                })
                .collect(),
        }
    }
}

/// Candidats et évaluation d'un document, pour la fiche.
#[derive(Debug, Clone, Serialize, Default)]
pub struct View {
    /// Candidats, caducs compris (historique).
    pub candidates: Vec<CandidateOut>,
    /// Champs évalués (candidats actifs).
    pub fields: Vec<FieldOut>,
    /// Champs du minimum qui empêchent l'auto-confirmation.
    pub blocking: Vec<FieldRef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FieldRef {
    pub field: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_id: Option<Uuid>,
}

pub async fn view(pool: &PgPool, id: Uuid, category: Option<Uuid>) -> Result<(View, Evaluation)> {
    let cands = all(pool, id).await?;
    let s = settings(pool).await?;
    let e = Evaluation::new(&cands, &s);
    let mut conn = pool.acquire().await?;
    let (required, _) = category_fields(&mut conn, category).await?;
    let view = View {
        candidates: cands.iter().map(CandidateOut::from).collect(),
        fields: e.fields.values().map(FieldOut::from).collect(),
        blocking: e
            .blocking(&required)
            .into_iter()
            .map(|k| FieldRef {
                field: k.field(),
                field_id: key_id(k),
            })
            .collect(),
    };
    Ok((view, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(key: Key, value: Val, source: Source, method: &str, p: f32) -> Candidate {
        Candidate {
            id: Uuid::now_v7(),
            key,
            value,
            source,
            method: method.into(),
            reason: String::new(),
            confidence: p,
            user_id: None,
            created_at: Utc::now(),
            stale_at: None,
        }
    }

    fn eval(c: &[Candidate]) -> Evaluation {
        Evaluation::new(c, &Settings::default())
    }

    #[test]
    fn combinaison() {
        assert!((combine([0.75, 0.5]) - 0.875).abs() < 1e-6);
        assert!((combine([0.5]) - 0.5).abs() < 1e-6);
        assert!((combine([1.0, 0.25]) - 1.0).abs() < 1e-6);
        assert!(combine([]).abs() < 1e-6);
    }

    #[test]
    fn gedeon_garde_le_meilleur_score_sans_combiner() {
        let a = Uuid::from_u128(1);
        let e = eval(&[
            cand(Key::Category, Val::Id(a), Source::Gedeon, "name", 0.5),
            cand(Key::Category, Val::Id(a), Source::Gedeon, "rule", 0.75),
        ]);
        let f = &e.fields[&Key::Category];
        assert!((f.options[0].score - 0.75).abs() < 1e-6);
        // Import et Gedeon d'accord : 1 − 0,25 × 0,25 = 93,75 %.
        let e = eval(&[
            cand(Key::Category, Val::Id(a), Source::Gedeon, "rule", 0.75),
            cand(Key::Category, Val::Id(a), Source::Import, "migration", 0.75),
        ]);
        let f = &e.fields[&Key::Category];
        assert!((f.options[0].score - 0.9375).abs() < 1e-6);
        assert!(f.confirmable);
    }

    #[test]
    fn seuil_et_ecart() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        // 87,5 % contre 50 % : 37,5 points d'avance.
        let e = eval(&[
            cand(Key::Category, Val::Id(a), Source::Gedeon, "rule", 0.75),
            cand(Key::Category, Val::Id(a), Source::Ai, "medium", 0.5),
            cand(Key::Category, Val::Id(b), Source::Import, "migration", 0.5),
        ]);
        assert!(e.fields[&Key::Category].confirmable);
        assert_eq!(e.category(), Some(a));
        // 87,5 % contre 75 % : avance insuffisante.
        let e = eval(&[
            cand(Key::Category, Val::Id(a), Source::Gedeon, "rule", 0.75),
            cand(Key::Category, Val::Id(a), Source::Ai, "medium", 0.5),
            cand(Key::Category, Val::Id(b), Source::Import, "migration", 0.75),
        ]);
        assert!(!e.fields[&Key::Category].confirmable);
        assert_eq!(e.category(), Some(a));
        // Seul candidat à 75 % : sous le seuil.
        let e = eval(&[cand(
            Key::Category,
            Val::Id(a),
            Source::Import,
            "migration",
            0.75,
        )]);
        assert!(!e.fields[&Key::Category].confirmable);
    }

    #[test]
    fn ia_et_texte_ne_sont_pas_independants() {
        let a = Uuid::from_u128(1);
        let score = |c: &[Candidate]| eval(c).fields[&Key::Correspondent].options[0].score;
        let ai = || cand(Key::Correspondent, Val::Id(a), Source::Ai, "high", 0.75);
        // IA + nom trouvé dans le texte : une seule preuve, la plus forte (issue #27).
        let only_text = [
            ai(),
            cand(Key::Correspondent, Val::Id(a), Source::Gedeon, "name", 0.5),
        ];
        assert!((score(&only_text) - 0.75).abs() < EPS);
        assert!(!eval(&only_text).fields[&Key::Correspondent].confirmable);
        // IA + règle de l'utilisateur, IA + import : preuves indépendantes.
        let with_rule = [
            ai(),
            cand(Key::Correspondent, Val::Id(a), Source::Gedeon, "rule", 0.75),
        ];
        assert!((score(&with_rule) - 0.9375).abs() < EPS);
        let with_import = [
            ai(),
            cand(
                Key::Correspondent,
                Val::Id(a),
                Source::Import,
                "migration",
                0.75,
            ),
        ];
        assert!((score(&with_import) - 0.9375).abs() < EPS);
        // Règle + nom : méthodes de Gedeon, la meilleure compte ; l'IA s'ajoute à la
        // règle, le nom ne s'ajoute à rien.
        let all = [
            ai(),
            cand(Key::Correspondent, Val::Id(a), Source::Gedeon, "rule", 0.5),
            cand(Key::Correspondent, Val::Id(a), Source::Gedeon, "name", 0.5),
        ];
        assert!((score(&all) - 0.875).abs() < EPS);
        // Date : extraction et IA restent deux preuves (seul témoin possible).
        let d = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let date = eval(&[
            cand(Key::Date, Val::Date(d), Source::Ai, "high", 0.75),
            cand(Key::Date, Val::Date(d), Source::Gedeon, "date", 0.5),
        ]);
        assert!((date.fields[&Key::Date].options[0].score - 0.875).abs() < EPS);
        assert!(date.fields[&Key::Date].confirmable);
    }

    #[test]
    fn cent_pour_cent_l_emporte() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let e = eval(&[
            cand(Key::Correspondent, Val::Id(a), Source::Gedeon, "qr", 1.0),
            cand(Key::Correspondent, Val::Id(b), Source::Ai, "high", 0.75),
        ]);
        assert!(e.fields[&Key::Correspondent].confirmable);
        assert_eq!(e.correspondent(), Some(a));
        // Deux valeurs à 100 % en désaccord : pas d'auto-confirmation.
        let e = eval(&[
            cand(Key::Correspondent, Val::Id(a), Source::Gedeon, "qr", 1.0),
            cand(
                Key::Correspondent,
                Val::Id(b),
                Source::Import,
                "arrival",
                1.0,
            ),
        ]);
        assert!(!e.fields[&Key::Correspondent].confirmable);
    }

    #[test]
    fn valeur_humaine_finale() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut h = cand(Key::Category, Val::Id(b), Source::Human, "", 1.0);
        h.created_at = Utc::now() + chrono::Duration::seconds(1);
        let e = eval(&[
            cand(Key::Category, Val::Id(a), Source::Gedeon, "qr", 1.0),
            h,
        ]);
        let f = &e.fields[&Key::Category];
        assert!(f.human && f.confirmable);
        assert_eq!(e.category(), Some(b));
        assert_eq!(f.options.len(), 2);
    }

    #[test]
    fn etiquettes_a_partir_de_cinquante() {
        let (t1, t2, t3) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let e = eval(&[
            cand(Key::Tag(t1), Val::Tag(true), Source::Ai, "medium", 0.5),
            cand(Key::Tag(t2), Val::Tag(true), Source::Ai, "low", 0.25),
            cand(Key::Tag(t3), Val::Tag(true), Source::Import, "arrival", 1.0),
            cand(Key::Tag(t3), Val::Tag(false), Source::Human, "", 1.0),
        ]);
        assert_eq!(e.tags(), vec![t1]);
    }

    #[test]
    fn minimum() {
        let (c, k, f) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let d = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let mut cands = vec![
            cand(Key::Category, Val::Id(c), Source::Human, "", 1.0),
            cand(Key::Date, Val::Date(d), Source::Gedeon, "date", 0.5),
            cand(Key::Date, Val::Date(d), Source::Ai, "high", 0.75),
        ];
        // Correspondant sans candidat : 0 %.
        assert_eq!(eval(&cands).blocking(&[]), vec![Key::Correspondent]);
        // « Aucun correspondant » affirmé, assez sûr.
        cands.push(cand(Key::Correspondent, Val::None, Source::Import, "", 1.0));
        assert!(eval(&cands).blocking(&[]).is_empty());
        // Champ obligatoire sans valeur.
        assert_eq!(eval(&cands).blocking(&[f]), vec![Key::Custom(f)]);
        cands.push(cand(
            Key::Custom(f),
            Val::Json(json!("12.00")),
            Source::Gedeon,
            "qr",
            1.0,
        ));
        assert!(eval(&cands).blocking(&[f]).is_empty());
        let _ = k;
    }

    #[test]
    fn champs_hors_categorie() {
        let (f1, f2) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let e = eval(&[
            cand(
                Key::Custom(f1),
                Val::Json(json!("12.00")),
                Source::Gedeon,
                "qr",
                1.0,
            ),
            cand(
                Key::Custom(f2),
                Val::Json(json!("x")),
                Source::Human,
                "",
                1.0,
            ),
        ]);
        let v = e.custom(&[]);
        assert_eq!(v.len(), 1);
        assert!(v.contains_key(&f2));
        assert_eq!(e.custom(&[f1]).len(), 2);
    }
}
