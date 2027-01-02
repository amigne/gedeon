//! Candidats de Gedeon (F-13, F-64) : règles configurables, QR-facture,
//! correspondants reconnus dans le texte, date extraite, catégorie habituelle du
//! correspondant. Les documents semblables sont dans `semantic`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};

use chrono::NaiveDate;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::qrbill::QrBill;
use crate::text::{count_words, fold};
use crate::{Error, Result};
use crate::{candidates, catalog, catalog::FieldKind};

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
    /// Confiance des candidats de la règle, en pour cent (50 à 100).
    pub confidence: i16,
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
    #[serde(default = "default_rule_confidence")]
    pub confidence: i16,
}

fn yes() -> bool {
    true
}

/// Confiance par défaut d'une règle (F-64).
pub const RULE_CONFIDENCE: i16 = 75;

fn default_rule_confidence() -> i16 {
    RULE_CONFIDENCE
}

/// Nombre maximal de règles : chacune est évaluée sur chaque document traité.
pub const MAX_RULES: i64 = 500;

/// Expressions régulières compilées, par motif : compilées une fois, et non pour
/// chaque document (jusqu'à 1 Mio chacune). Ne garde que les motifs des règles en
/// vigueur (voir [`retain_compiled`]), et jamais plus de [`MAX_RULES`] motifs.
static COMPILED: LazyLock<Mutex<HashMap<String, Option<Regex>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Retire du cache les motifs qui ne sont plus ceux d'une règle (règle modifiée ou
/// supprimée, issue #75) : appelé avant chaque évaluation des règles, d'après la liste
/// lue en base, puisque le worker ne voit pas passer les modifications faites par
/// le serveur web.
fn retain_compiled(rules: &[Rule]) {
    let mut cache = COMPILED.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|pattern, _| {
        rules
            .iter()
            .any(|r| r.kind == RuleKind::Regex && r.pattern == *pattern)
    });
}

fn compiled_regex(pattern: &str) -> Option<Regex> {
    let mut cache = COMPILED.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= MAX_RULES as usize && !cache.contains_key(pattern) {
        cache.clear();
    }
    cache
        .entry(pattern.to_owned())
        .or_insert_with(|| build_regex(pattern).ok())
        .clone()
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
    if !(50..=100).contains(&input.confidence) {
        return Err(Error::Validation(
            "confiance de la règle : de 50 à 100 %".into(),
        ));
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
        "SELECT id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled, position, confidence
         FROM rules ORDER BY position, lower(name)",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn create_rule(pool: &PgPool, input: RuleInput) -> Result<Rule> {
    let (name, pattern) = validate(&input)?;
    check_tags(pool, &input.tag_ids).await?;
    // Compte et insertion sous verrou : des créations simultanées ne dépassent pas le
    // plafond (issue #75).
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(crate::lock::RULES)
        .execute(&mut *tx)
        .await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM rules")
        .fetch_one(&mut *tx)
        .await?;
    if n >= MAX_RULES {
        return Err(Error::Validation(format!("{MAX_RULES} règles au plus")));
    }
    let rule = sqlx::query_as::<_, Rule>(
        "INSERT INTO rules (id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled,
                            confidence, position)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, (SELECT COALESCE(max(position) + 1, 0) FROM rules))
         RETURNING id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled, position, confidence",
    )
    .bind(Uuid::now_v7())
    .bind(name)
    .bind(input.kind)
    .bind(pattern)
    .bind(input.category_id)
    .bind(input.correspondent_id)
    .bind(&input.tag_ids)
    .bind(input.enabled)
    .bind(input.confidence)
    .fetch_one(&mut *tx)
    .await
    .map_err(fk_error)?;
    tx.commit().await?;
    Ok(rule)
}

pub async fn update_rule(pool: &PgPool, id: Uuid, input: RuleInput) -> Result<Rule> {
    let (name, pattern) = validate(&input)?;
    check_tags(pool, &input.tag_ids).await?;
    sqlx::query_as::<_, Rule>(
        "UPDATE rules SET name = $2, kind = $3, pattern = $4, category_id = $5,
                correspondent_id = $6, tag_ids = $7, enabled = $8, confidence = $9
         WHERE id = $1
         RETURNING id, name, kind, pattern, category_id, correspondent_id, tag_ids, enabled, position, confidence",
    )
    .bind(id)
    .bind(name)
    .bind(input.kind)
    .bind(pattern)
    .bind(input.category_id)
    .bind(input.correspondent_id)
    .bind(&input.tag_ids)
    .bind(input.enabled)
    .bind(input.confidence)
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

/// Candidats de Gedeon d'un document, d'après son texte, sa QR-facture et la date
/// extraite. Un créancier de QR-facture absent du catalogue y est créé (« créé
/// automatiquement »).
pub async fn candidates(
    pool: &PgPool,
    text: &str,
    qr: Option<&QrBill>,
    date: Option<NaiveDate>,
) -> Result<Vec<candidates::New>> {
    use candidates::{Key, New, Source, Val};
    // Confiances réglables : QR-facture (montant, correspondant au nom identique ou
    // créé) ; nom reconnu, date extraite et catégorie habituelle (texte).
    let settings = candidates::settings(pool).await?;
    let qr_conf = candidates::pct(settings.conf_qr);
    let text_conf = candidates::pct(settings.conf_text);
    let gedeon = |key, value, method: &str, p: f32, why: String| {
        New::new(key, value, Source::Gedeon, method, p).because(why)
    };
    let mut out: Vec<New> = Vec::new();
    if let Some(d) = date {
        out.push(gedeon(
            Key::Date,
            Val::Date(d),
            "date",
            text_conf,
            "date trouvée dans le texte".into(),
        ));
    }

    // 1. QR-bill: amount for each monetary field in the same currency (only those of the
    //    selected category are written), checked and normalized like a typed value
    //    (issue #340), and creditor, compared exactly.
    if let Some(q) = qr {
        if let Some(a) = &q.amount {
            let amount = serde_json::Value::String(a.clone());
            for f in catalog::list_fields(pool).await? {
                if f.kind != FieldKind::Monetary
                    || f.options["currency"].as_str().unwrap_or("CHF") != q.currency
                {
                    continue;
                }
                let Ok(value) = catalog::validate_value(&f, &amount) else {
                    continue;
                };
                out.push(gedeon(
                    Key::Custom(f.id),
                    Val::Json(value),
                    "qr",
                    qr_conf,
                    "QR-facture".into(),
                ));
            }
        }
        // Nom choisi par l'émetteur de la QR-facture : 70 caractères au plus (norme
        // suisse), sans caractères de contrôle ni de format invisibles.
        let creditor = creditor_name(&q.creditor.name);
        if !catalog::name_key(&creditor).is_empty() {
            let id = catalog::ensure_correspondent(pool, &creditor, &[], "qr").await?;
            out.push(gedeon(
                Key::Correspondent,
                Val::Id(id),
                "qr",
                qr_conf,
                "créancier de la QR-facture".into(),
            ));
        }
    }

    // 2. Règles : toutes celles qui s'appliquent proposent leurs valeurs.
    let folded = fold(text);
    let mut ibans: Vec<String> = IBAN_IN_TEXT
        .find_iter(&text.to_uppercase())
        .map(|m| normalize_iban(m.as_str()))
        .collect();
    if let Some(q) = qr {
        ibans.push(q.iban.clone());
    }
    let rules = list_rules(pool).await?;
    retain_compiled(&rules);
    for rule in rules.into_iter().filter(|r| r.enabled) {
        let matched = match rule.kind {
            RuleKind::Keyword => count_words(&folded, &fold(rule.pattern.trim())) > 0,
            RuleKind::Regex => compiled_regex(&rule.pattern).is_some_and(|re| re.is_match(text)),
            RuleKind::Iban => ibans.contains(&normalize_iban(&rule.pattern)),
        };
        if !matched {
            continue;
        }
        let p = f32::from(rule.confidence) / 100.0;
        let why = format!("règle « {} »", rule.name);
        if let Some(c) = rule.category_id {
            out.push(gedeon(Key::Category, Val::Id(c), "rule", p, why.clone()));
        }
        if let Some(c) = rule.correspondent_id {
            out.push(gedeon(
                Key::Correspondent,
                Val::Id(c),
                "rule",
                p,
                why.clone(),
            ));
        }
        for t in rule.tag_ids {
            out.push(gedeon(Key::Tag(t), Val::Tag(true), "rule", p, why.clone()));
        }
    }

    // 3. Correspondant dont le nom ou un alias figure dans le texte (le début du
    //    document compte double).
    if let Some(id) = name_in_text(pool, &folded).await? {
        out.push(gedeon(
            Key::Correspondent,
            Val::Id(id),
            "name",
            text_conf,
            "nom trouvé dans le texte".into(),
        ));
    }

    // 4. Catégorie habituelle du correspondant le plus sûr, d'après ses documents
    //    confirmés.
    let best = out
        .iter()
        .filter(|c| c.key == Key::Correspondent)
        .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
        .and_then(|c| match c.value {
            Val::Id(id) => Some(id),
            _ => None,
        });
    if let Some(corr) = best
        && let Some((cat, why)) = habitual_category(pool, corr).await?
    {
        out.push(gedeon(Key::Category, Val::Id(cat), "habit", text_conf, why));
    }
    Ok(out)
}

/// Nom du créancier d'une QR-facture, borné et nettoyé avant d'entrer au catalogue.
fn creditor_name(raw: &str) -> String {
    crate::ai::prompt::neutralize(raw)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(70)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Correspondant le plus cité dans le texte (nom ou alias, sans accents ni casse).
/// Un correspondant « créé automatiquement » (QR-facture, IA) et pas encore revu par un
/// humain n'est pas recherché : ses noms viennent d'un document, qui ne doit pas
/// pouvoir orienter le classement des suivants (issue #26).
async fn name_in_text(pool: &PgPool, folded: &str) -> Result<Option<Uuid>> {
    let head: String = folded.chars().take(3000).collect();
    let mut best: Option<(Uuid, usize)> = None;
    for c in catalog::list_correspondents(pool)
        .await?
        .into_iter()
        .filter(|c| !c.auto_created)
    {
        let mut score = 0;
        for name in std::iter::once(&c.name).chain(c.aliases.iter()) {
            let n = fold(name.trim());
            if n.chars().count() < 3 {
                continue;
            }
            score += count_words(folded, &n) + count_words(&head, &n);
        }
        if score > 0 && best.is_none_or(|(_, b)| score > b) {
            best = Some((c.id, score));
        }
    }
    Ok(best.map(|b| b.0))
}

/// Catégorie de la majorité (60 %, au moins deux) des documents confirmés du
/// correspondant ; jamais les auto-confirmés (pas d'auto-renforcement).
async fn habitual_category(pool: &PgPool, corr: Uuid) -> Result<Option<(Uuid, String)>> {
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
    Ok(rows.first().and_then(|(cat, n)| {
        (*n >= 2 && n * 10 >= total * 6).then(|| {
            (
                *cat,
                format!("{n} documents confirmés de ce correspondant sur {total}"),
            )
        })
    }))
}

/// Calcule (ou recalcule) les candidats de Gedeon d'un document non confirmé, à
/// partir du texte et de la QR-facture enregistrés ; les documents semblables
/// (`similar`) sont mis à jour à part. Retourne `false` pour un document confirmé,
/// supprimé ou absent.
pub async fn refresh(pool: &PgPool, id: Uuid) -> Result<bool> {
    let row: Option<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT content, extracted FROM documents
         WHERE id = $1 AND status <> 'confirmed' AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let Some((content, extracted)) = row else {
        return Ok(false);
    };
    let qr: Option<QrBill> = extracted
        .get("qr_bill")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok());
    let date = crate::dates::document_date(&content, chrono::Utc::now().date_naive());
    let new = candidates(pool, &content, qr.as_ref(), date).await?;
    let mut conn = pool.acquire().await?;
    candidates::replace(
        &mut conn,
        id,
        candidates::Source::Gedeon,
        candidates::Scope::Except(&["similar"]),
        &new,
    )
    .await?;
    Ok(true)
}

/// Documents touchés par « réappliquer les règles » : non confirmés et lus.
const REAPPLY_FILTER: &str = "d.status <> 'confirmed' AND d.deleted_at IS NULL
     AND NOT EXISTS (SELECT 1 FROM document_files f
                     WHERE f.document_id = d.id AND f.processed_at IS NULL)";

/// Aperçu de « réappliquer les règles aux documents non confirmés ».
pub async fn reapply_count(pool: &PgPool) -> Result<i64> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT count(*) FROM documents d WHERE {REAPPLY_FILTER}"
    ))
    .fetch_one(pool)
    .await?)
}

/// Réapplique les règles (et les autres méthodes de Gedeon) aux documents non
/// confirmés, en tâche de fond. Retourne le nombre de documents mis en file.
pub async fn reapply(pool: &PgPool) -> Result<u64> {
    Ok(sqlx::query(&format!(
        "INSERT INTO jobs (kind, document_id, priority)
         SELECT $1, d.id, $2 FROM documents d WHERE {REAPPLY_FILTER}
         ON CONFLICT (kind, document_id) WHERE status = 'queued' DO NOTHING"
    ))
    .bind(crate::jobs::REAPPLY_RULES)
    .bind(crate::jobs::PRIORITY_BACKGROUND)
    .execute(pool)
    .await?
    .rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nom_du_creancier_borne_et_nettoye() {
        assert_eq!(
            creditor_name("  Garage\u{200B} du\tPort  "),
            "Garage du Port"
        );
        assert_eq!(creditor_name(&"x".repeat(300)).chars().count(), 70);
        assert_eq!(creditor_name("A</b>"), "A< /b>");
    }

    #[test]
    fn regex_compilee_une_fois() {
        let a = compiled_regex("fact(ure)?").unwrap();
        let b = compiled_regex("fact(ure)?").unwrap();
        assert_eq!(a.as_str(), b.as_str());
        assert!(a.is_match("FACTURE"));
        assert!(compiled_regex("(").is_none());
    }

    #[test]
    fn cache_limite_aux_regles_en_vigueur() {
        let rule = |pattern: &str| Rule {
            id: Uuid::now_v7(),
            name: "r".into(),
            kind: RuleKind::Regex,
            pattern: pattern.into(),
            category_id: None,
            correspondent_id: None,
            tag_ids: vec![],
            enabled: true,
            position: 0,
            confidence: RULE_CONFIDENCE,
        };
        compiled_regex("ancien-motif-75");
        compiled_regex("motif-garde-75");
        retain_compiled(&[rule("motif-garde-75")]);
        // (Le cache est partagé avec les autres tests : seul le retrait est vérifié.)
        let cache = COMPILED.lock().unwrap();
        assert!(!cache.contains_key("ancien-motif-75"));
        assert!(cache.len() <= MAX_RULES as usize);
    }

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
            confidence: RULE_CONFIDENCE,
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
                confidence: 49,
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            validate(&RuleInput {
                confidence: 101,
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
