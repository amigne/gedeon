//! Suggestions de classement (F-13) : règles configurables, correspondants
//! reconnus dans le texte, similarité avec les documents déjà classés.
//!
//! Les suggestions deviennent des valeurs candidates de Gedeon (F-64).

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::qrbill::QrBill;
use crate::text::{count_words, fold};
use crate::{Error, Result};
use crate::{candidates, catalog};

// --- Règles ----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize, Deserialize)]
#[sqlx(type_name = "rule_kind", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum RuleKind {
    /// Mot ou expression présent dans le texte (sans tenir compte des accents ni de la casse).
    Keyword,
    /// Expression régulière (insensible à la casse).
    Regex,
    /// IBAN du créancier (QR-facture ou texte).
    Iban,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Rule {
    pub id: Uuid,
    pub name: String,
    pub kind: RuleKind,
    pub pattern: String,
    pub category_id: Option<Uuid>,
    pub correspondent_id: Option<Uuid>,
    pub tag_ids: Vec<Uuid>,
    pub enabled: bool,
    pub position: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuleInput {
    pub name: String,
    pub kind: RuleKind,
    pub pattern: String,
    #[serde(default)]
    pub category_id: Option<Uuid>,
    #[serde(default)]
    pub correspondent_id: Option<Uuid>,
    #[serde(default)]
    pub tag_ids: Vec<Uuid>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

fn build_regex(pattern: &str) -> Result<Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
        .map_err(|e| Error::Validation(format!("expression régulière invalide : {e}")))
}

fn normalize_iban(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase()
}

fn validate(input: &RuleInput) -> Result<(String, String)> {
    let name = input.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Error::Validation(
            "nom de la règle : 1 à 100 caractères".into(),
        ));
    }
    let pattern = input.pattern.trim().to_owned();
    if pattern.is_empty() || pattern.chars().count() > 500 {
        return Err(Error::Validation("motif : 1 à 500 caractères".into()));
    }
    match input.kind {
        RuleKind::Regex => {
            build_regex(&pattern)?;
        }
        RuleKind::Iban => {
            let iban = normalize_iban(&pattern);
            if iban.len() < 15 || iban.len() > 34 {
                return Err(Error::Validation("IBAN invalide".into()));
            }
        }
        RuleKind::Keyword => {}
    }
    if input.category_id.is_none() && input.correspondent_id.is_none() && input.tag_ids.is_empty() {
        return Err(Error::Validation(
            "la règle doit proposer une catégorie, un correspondant ou des étiquettes".into(),
        ));
    }
    Ok((name, pattern))
}

fn fk_error(e: sqlx::Error) -> Error {
    match &e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            Error::Validation("catégorie ou correspondant inconnu".into())
        }
        _ => e.into(),
    }
}

async fn check_tags(pool: &PgPool, tags: &[Uuid]) -> Result<()> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE id = ANY($1)")
        .bind(tags)
        .fetch_one(pool)
        .await?;
    if usize::try_from(n).unwrap_or(0) != tags.len() {
        return Err(Error::Validation("étiquette inconnue".into()));
    }
    Ok(())
}

pub async fn list_rules(pool: &PgPool) -> Result<Vec<Rule>> {
    Ok(sqlx::query_as::<_, Rule>(
        "SELECT id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled, position
         FROM rules ORDER BY position, lower(name)",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn create_rule(pool: &PgPool, input: RuleInput) -> Result<Rule> {
    let (name, pattern) = validate(&input)?;
    check_tags(pool, &input.tag_ids).await?;
    sqlx::query_as::<_, Rule>(
        "INSERT INTO rules (id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled, position)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, (SELECT COALESCE(max(position) + 1, 0) FROM rules))
         RETURNING id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled, position",
    )
    .bind(Uuid::now_v7())
    .bind(name)
    .bind(input.kind)
    .bind(pattern)
    .bind(input.category_id)
    .bind(input.correspondent_id)
    .bind(&input.tag_ids)
    .bind(input.enabled)
    .fetch_one(pool)
    .await
    .map_err(fk_error)
}

pub async fn update_rule(pool: &PgPool, id: Uuid, input: RuleInput) -> Result<Rule> {
    let (name, pattern) = validate(&input)?;
    check_tags(pool, &input.tag_ids).await?;
    sqlx::query_as::<_, Rule>(
        "UPDATE rules SET name = $2, kind = $3, pattern = $4, category_id = $5,
                correspondent_id = $6, tag_ids = $7, enabled = $8
         WHERE id = $1
         RETURNING id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled, position",
    )
    .bind(id)
    .bind(name)
    .bind(input.kind)
    .bind(pattern)
    .bind(input.category_id)
    .bind(input.correspondent_id)
    .bind(&input.tag_ids)
    .bind(input.enabled)
    .fetch_optional(pool)
    .await
    .map_err(fk_error)?
    .ok_or(Error::NotFound)
}

pub async fn delete_rule(pool: &PgPool, id: Uuid) -> Result<()> {
    let n = sqlx::query("DELETE FROM rules WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 { Err(Error::NotFound) } else { Ok(()) }
}

/// Supprime les étiquettes disparues des règles (appelé après suppression ou fusion).
pub async fn forget_tag(pool: &PgPool, tag: Uuid, replacement: Option<Uuid>) -> Result<()> {
    sqlx::query(
        "UPDATE rules SET tag_ids = (
             SELECT COALESCE(array_agg(DISTINCT t), '{}') FROM unnest(
                 array_replace(tag_ids, $1, $2)) AS t WHERE t IS NOT NULL)
         WHERE $1 = ANY(tag_ids)",
    )
    .bind(tag)
    .bind(replacement)
    .execute(pool)
    .await?;
    Ok(())
}

// --- Calcul des suggestions --------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Suggestions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correspondent_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_date: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tag_ids: Vec<Uuid>,
    /// Montant lu sur la QR-facture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    /// Valeurs de champs proposées (IA), par identifiant de champ.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<Uuid, serde_json::Value>,
    /// Correspondant absent du catalogue, à créer après validation (IA).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_correspondent: Option<NewCorrespondent>,
    /// Pages après lesquelles découper le document (IA).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split_after: Vec<u32>,
    /// Motif de chaque suggestion, pour l'interface (« règle « Électricité » »…).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub reasons: HashMap<String, String>,
}

/// Correspondant proposé qui n'existe pas encore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewCorrespondent {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

static IBAN_IN_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:CH|LI)\d{2}(?: ?[0-9A-Z]{4}){4} ?[0-9A-Z]\b").expect("regex")
});

/// Calcule les suggestions à partir du texte et de la QR-facture éventuelle.
pub async fn compute(
    pool: &PgPool,
    text: &str,
    qr: Option<&QrBill>,
    date: Option<NaiveDate>,
) -> Result<Suggestions> {
    let mut s = Suggestions {
        document_date: date,
        amount: qr.and_then(|q| q.amount.clone()),
        ..Default::default()
    };
    if date.is_some() {
        s.reasons
            .insert("document_date".into(), "date trouvée dans le texte".into());
    }
    if s.amount.is_some() {
        s.reasons.insert("amount".into(), "QR-facture".into());
    }
    let folded = fold(text);
    let mut ibans: Vec<String> = IBAN_IN_TEXT
        .find_iter(&text.to_uppercase())
        .map(|m| normalize_iban(m.as_str()))
        .collect();
    if let Some(q) = qr {
        ibans.push(q.iban.clone());
    }

    // 1. Règles, dans l'ordre : la première qui propose une catégorie (ou un
    //    correspondant) l'emporte ; les étiquettes s'additionnent.
    for rule in list_rules(pool).await?.into_iter().filter(|r| r.enabled) {
        let matched = match rule.kind {
            RuleKind::Keyword => count_words(&folded, &fold(rule.pattern.trim())) > 0,
            RuleKind::Regex => build_regex(&rule.pattern).is_ok_and(|re| re.is_match(text)),
            RuleKind::Iban => ibans.contains(&normalize_iban(&rule.pattern)),
        };
        if !matched {
            continue;
        }
        let why = format!("règle « {} »", rule.name);
        if s.category_id.is_none() && rule.category_id.is_some() {
            s.category_id = rule.category_id;
            s.reasons.insert("category_id".into(), why.clone());
        }
        if s.correspondent_id.is_none() && rule.correspondent_id.is_some() {
            s.correspondent_id = rule.correspondent_id;
            s.reasons.insert("correspondent_id".into(), why.clone());
        }
        if !rule.tag_ids.is_empty() {
            for t in rule.tag_ids {
                if !s.tag_ids.contains(&t) {
                    s.tag_ids.push(t);
                }
            }
            s.reasons.entry("tag_ids".into()).or_insert(why);
        }
    }

    // 2. Correspondant reconnu par son nom ou un alias (créancier de la QR-facture
    //    en priorité, puis occurrences dans le texte, le début du document compte double).
    if s.correspondent_id.is_none() {
        let head: String = folded.chars().take(3000).collect();
        let creditor = qr.map(|q| fold(&q.creditor.name));
        let mut best: Option<(Uuid, usize, &'static str)> = None;
        for c in catalog::list_correspondents(pool).await? {
            let mut score = 0;
            let mut why = "nom trouvé dans le texte";
            for name in std::iter::once(&c.name).chain(c.aliases.iter()) {
                let n = fold(name.trim());
                if n.chars().count() < 3 {
                    continue;
                }
                if creditor
                    .as_deref()
                    .is_some_and(|cr| cr == n || count_words(cr, &n) > 0)
                {
                    score += 100;
                    why = "créancier de la QR-facture";
                }
                score += count_words(&folded, &n) + count_words(&head, &n);
            }
            if score > 0 && best.is_none_or(|(_, b, _)| score > b) {
                best = Some((c.id, score, why));
            }
        }
        if let Some((id, _, why)) = best {
            s.correspondent_id = Some(id);
            s.reasons.insert("correspondent_id".into(), why.into());
        }
    }

    // 3. Similarité : catégorie la plus fréquente des documents déjà classés de ce correspondant.
    if s.category_id.is_none()
        && let Some(corr) = s.correspondent_id
    {
        let rows: Vec<(Uuid, i64)> = sqlx::query_as(
            "SELECT category_id, count(*) FROM documents
                 WHERE correspondent_id = $1 AND status = 'confirmed' AND deleted_at IS NULL
                   AND category_id IS NOT NULL
                 GROUP BY category_id ORDER BY count(*) DESC",
        )
        .bind(corr)
        .fetch_all(pool)
        .await?;
        let total: i64 = rows.iter().map(|r| r.1).sum();
        if let Some((cat, n)) = rows.first()
            && *n >= 2
            && n * 10 >= total * 6
        {
            s.category_id = Some(*cat);
            s.reasons.insert(
                "category_id".into(),
                format!("{n} documents classés de ce correspondant sur {total}"),
            );
        }
    }
    Ok(s)
}

/// Méthode de Gedeon d'après le motif d'une suggestion.
fn method_of(reason: &str) -> &'static str {
    if reason.starts_with("règle") {
        "rule"
    } else if reason.starts_with("créancier") || reason == "QR-facture" {
        "qr"
    } else if reason.starts_with("nom trouvé") {
        "name"
    } else if reason.starts_with("date trouvée") {
        "date"
    } else if reason.contains("documents semblables") {
        "similar"
    } else if reason.contains("documents classés") {
        "habit"
    } else {
        "gedeon"
    }
}

/// Confiance des méthodes de Gedeon.
pub const GEDEON_CONFIDENCE: f32 = 0.5;

/// Candidats de Gedeon tirés des suggestions. Le montant de la QR-facture est
/// proposé pour chaque champ « montant » (`monetary`) : seuls ceux de la catégorie
/// retenue sont écrits sur le document.
pub fn to_candidates(s: &Suggestions, monetary: &[Uuid]) -> Vec<candidates::New> {
    use candidates::{Key, New, Source, Val};
    let reason = |k: &str| s.reasons.get(k).cloned().unwrap_or_default();
    let new = |key: Key, value: Val, k: &str| {
        let r = reason(k);
        New::new(key, value, Source::Gedeon, method_of(&r), GEDEON_CONFIDENCE).because(r)
    };
    let mut out = Vec::new();
    if let Some(c) = s.category_id {
        out.push(new(Key::Category, Val::Id(c), "category_id"));
    }
    if let Some(c) = s.correspondent_id {
        out.push(new(Key::Correspondent, Val::Id(c), "correspondent_id"));
    }
    if let Some(d) = s.document_date {
        out.push(new(Key::Date, Val::Date(d), "document_date"));
    }
    for t in &s.tag_ids {
        out.push(new(Key::Tag(*t), Val::Tag(true), "tag_ids"));
    }
    if let Some(a) = &s.amount {
        for f in monetary {
            out.push(new(
                Key::Custom(*f),
                Val::Json(serde_json::Value::String(a.clone())),
                "amount",
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_des_regles() {
        let base = RuleInput {
            name: "Électricité".into(),
            kind: RuleKind::Keyword,
            pattern: "kWh".into(),
            category_id: Some(Uuid::nil()),
            correspondent_id: None,
            tag_ids: vec![],
            enabled: true,
        };
        assert!(validate(&base).is_ok());
        assert!(
            validate(&RuleInput {
                category_id: None,
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            validate(&RuleInput {
                kind: RuleKind::Regex,
                pattern: "(".into(),
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            validate(&RuleInput {
                kind: RuleKind::Iban,
                pattern: "CH12".into(),
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            validate(&RuleInput {
                kind: RuleKind::Iban,
                pattern: "CH44 3199 9123 0008 8901 2".into(),
                ..base
            })
            .is_ok()
        );
    }

    #[test]
    fn iban_dans_le_texte() {
        let t = "Payable sur CH44 3199 9123 0008 8901 2 avant fin du mois".to_uppercase();
        let found: Vec<String> = IBAN_IN_TEXT
            .find_iter(&t)
            .map(|m| normalize_iban(m.as_str()))
            .collect();
        assert_eq!(found, vec!["CH4431999123000889012"]);
    }
}
