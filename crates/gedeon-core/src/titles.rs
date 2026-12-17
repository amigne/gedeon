//! Titre automatique d'après un modèle (issue #91).
//!
//! Le modèle (`{correspondant} : {catégorie} {date}`…) est réglé par un
//! administrateur ; vide, la fonction est désactivée. Le titre est calculé dès que
//! les valeurs d'un document sont arrêtées (auto-confirmation, confirmation) et de
//! nouveau après une correction, mais seulement si le titre est encore celui tiré
//! du nom du fichier ou déjà généré : un titre saisi par un humain ou importé
//! d'un autre logiciel n'est jamais remplacé sans demande explicite.

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::audit::{self, Actor};
use crate::documents::Status;
use crate::{Error, Result, jobs};

/// Format de date par défaut.
pub const DEFAULT_DATE_FORMAT: &str = "JJ.MM.AAAA";
/// Modèle proposé à l'activation.
pub const SUGGESTED_TEMPLATE: &str = "{correspondant} : {catégorie} {date}";

/// Origine du titre d'un document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Tiré du nom du premier fichier.
    File,
    /// Calculé d'après le modèle.
    Generated,
    /// Saisi ou choisi par un humain.
    User,
    /// Repris d'un autre logiciel (migration).
    Import,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Generated => "generated",
            Self::User => "user",
            Self::Import => "import",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "file" => Self::File,
            "generated" => Self::Generated,
            "user" => Self::User,
            "import" => Self::Import,
            _ => return None,
        })
    }

    /// Titre que le modèle peut remplacer sans demande explicite.
    pub fn replaceable(self) -> bool {
        matches!(self, Self::File | Self::Generated)
    }
}

/// Titre tiré du nom d'un fichier : extension retirée, `_` et `-` changés en
/// espaces, 300 caractères au plus.
pub fn default_title(original_name: &str) -> String {
    let stem = std::path::Path::new(original_name)
        .file_stem()
        .map(|s| s.to_string_lossy().replace(['_', '-'], " "))
        .unwrap_or_default();
    let t = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = t.chars().take(300).collect();
    if t.is_empty() {
        "Document sans titre".into()
    } else {
        t
    }
}

/// Origine probable d'un titre dont l'origine n'est pas connue (reconstruction
/// depuis un `metadata.json` écrit avant l'issue #91) : par prudence, `user` dès
/// que le titre n'est pas exactement celui du nom du premier fichier.
pub fn infer(title: &str, first_file: Option<&str>, imported: bool) -> Source {
    if imported {
        Source::Import
    } else if first_file.is_some_and(|n| default_title(n) == title) {
        Source::File
    } else {
        Source::User
    }
}

// --- Modèle ------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Var {
    Correspondent,
    Category,
    Date,
}

/// Modèle analysé : `texts[i]` précède `vars[i]`, le dernier texte suit la dernière
/// variable (`texts.len() == vars.len() + 1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    texts: Vec<String>,
    vars: Vec<Var>,
}

/// Valeurs d'un document.
#[derive(Debug, Clone, Default)]
pub struct Values<'a> {
    pub correspondent: Option<&'a str>,
    pub category: Option<&'a str>,
    pub date: Option<NaiveDate>,
}

fn var_name(name: &str) -> Option<Var> {
    match name.trim().to_lowercase().as_str() {
        "correspondant" => Some(Var::Correspondent),
        "catégorie" | "categorie" => Some(Var::Category),
        "date" => Some(Var::Date),
        _ => None,
    }
}

impl Template {
    /// Analyse un modèle ; erreur lisible si une accolade est seule ou une variable
    /// inconnue. Un modèle sans variable est refusé.
    pub fn parse(template: &str) -> std::result::Result<Self, String> {
        let mut texts = vec![String::new()];
        let mut vars = Vec::new();
        let mut rest = template;
        while let Some(i) = rest.find(['{', '}']) {
            if rest[i..].starts_with('}') {
                return Err("accolade fermante sans accolade ouvrante".into());
            }
            texts.last_mut().unwrap().push_str(&rest[..i]);
            let after = &rest[i + 1..];
            let Some(end) = after.find('}') else {
                return Err("accolade ouvrante non fermée".into());
            };
            let name = &after[..end];
            if name.contains('{') {
                return Err("accolade ouvrante non fermée".into());
            }
            let v = var_name(name).ok_or_else(|| {
                format!(
                    "variable inconnue « {{{name}}} » (variables : {{correspondant}}, {{catégorie}}, {{date}})"
                )
            })?;
            vars.push(v);
            texts.push(String::new());
            rest = &after[end + 1..];
        }
        texts.last_mut().unwrap().push_str(rest);
        if vars.is_empty() {
            return Err(
                "le modèle doit contenir au moins une variable : {correspondant}, {catégorie} ou {date}"
                    .into(),
            );
        }
        Ok(Self { texts, vars })
    }

    /// Titre calculé. Une variable sans valeur disparaît avec le séparateur qui la
    /// suit (ou, en fin de modèle, celui qui la précède) ; le texte placé avant la
    /// première variable et après la dernière est toujours gardé. Sans aucune valeur :
    /// `None` (le titre en place reste).
    pub fn render(&self, values: &Values<'_>, date_format: &str) -> Option<String> {
        let date = values.date.map(|d| format_date(d, date_format));
        let value = |v: Var| -> Option<&str> {
            match v {
                Var::Correspondent => values.correspondent,
                Var::Category => values.category,
                Var::Date => date.as_deref(),
            }
            .map(str::trim)
            .filter(|s| !s.is_empty())
        };
        let mut out = self.texts[0].clone();
        let mut previous: Option<usize> = None;
        for (i, v) in self.vars.iter().enumerate() {
            let Some(s) = value(*v) else { continue };
            if let Some(p) = previous {
                // Séparateur placé juste après la valeur précédente.
                out.push_str(&self.texts[p + 1]);
            }
            out.push_str(s);
            previous = Some(i);
        }
        previous?;
        out.push_str(&self.texts[self.vars.len()]);
        let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
        let t: String = t.chars().take(300).collect();
        (!t.is_empty()).then_some(t)
    }
}

const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// Jetons du format de date, les plus longs d'abord.
const DATE_TOKENS: [&str; 5] = ["AAAA", "MMMM", "AA", "MM", "JJ"];

/// Date mise en forme : `AAAA` (année), `AA` (deux chiffres), `MMMM` (mois en
/// lettres), `MM`, `JJ` ; le reste est recopié.
pub fn format_date(d: NaiveDate, format: &str) -> String {
    let mut out = String::new();
    let mut rest = format;
    'outer: while !rest.is_empty() {
        for t in DATE_TOKENS {
            if let Some(r) = rest.strip_prefix(t) {
                out.push_str(&match t {
                    "AAAA" => format!("{:04}", d.year()),
                    "AA" => format!("{:02}", d.year().rem_euclid(100)),
                    "MMMM" => MONTHS[d.month0() as usize].to_owned(),
                    "MM" => format!("{:02}", d.month()),
                    _ => format!("{:02}", d.day()),
                });
                rest = r;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn check_date_format(format: &str) -> std::result::Result<(), String> {
    let n = format.chars().count();
    if !(1..=50).contains(&n) {
        return Err("format de date : 1 à 50 caractères".into());
    }
    if !DATE_TOKENS.iter().any(|t| format.contains(t)) {
        return Err("format de date : utilisez JJ, MM, MMMM, AA ou AAAA".into());
    }
    Ok(())
}

// --- Réglages ----------------------------------------------------------------------

/// Réglage du titre automatique.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Settings {
    /// Modèle ; vide : fonction désactivée.
    pub template: String,
    pub date_format: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            template: String::new(),
            date_format: DEFAULT_DATE_FORMAT.into(),
        }
    }
}

/// Réglage et documents concernés par « appliquer aux documents existants ».
#[derive(Debug, Clone, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub settings: Settings,
    /// Modèle proposé à l'activation.
    pub suggested: &'static str,
    /// Documents dont le titre serait remplacé par l'application du modèle.
    pub eligible: i64,
}

pub async fn settings(db: impl sqlx::PgExecutor<'_>) -> Result<Settings> {
    Ok(sqlx::query_as(
        "SELECT title_template AS template, title_date_format AS date_format
         FROM classification_settings",
    )
    .fetch_optional(db)
    .await?
    .unwrap_or_default())
}

/// Documents à qui le modèle s'applique sans demande explicite : titre par défaut
/// ou généré, valeurs arrêtées, hors corbeille.
const ELIGIBLE: &str = "d.title_source IN ('file', 'generated')
     AND d.status IN ('auto', 'sample', 'confirmed') AND d.deleted_at IS NULL";

pub async fn view(pool: &PgPool) -> Result<View> {
    let eligible: i64 = sqlx::query_scalar(&format!(
        "SELECT count(*) FROM documents d WHERE {ELIGIBLE}"
    ))
    .fetch_one(pool)
    .await?;
    Ok(View {
        settings: settings(pool).await?,
        suggested: SUGGESTED_TEMPLATE,
        eligible,
    })
}

/// Enregistre le réglage (le modèle est validé ; vide : désactivé). Les titres ne
/// sont pas recalculés : voir [`apply_all`].
pub async fn save_settings(pool: &PgPool, input: &Settings, actor: &Actor) -> Result<View> {
    let template = input.template.trim();
    if template.chars().count() > 200 {
        return Err(Error::Validation(
            "modèle de titre : 200 caractères au plus".into(),
        ));
    }
    if !template.is_empty() {
        Template::parse(template)
            .map_err(|e| Error::Validation(format!("modèle de titre : {e}")))?;
    }
    let date_format = input.date_format.trim();
    let date_format = if date_format.is_empty() {
        DEFAULT_DATE_FORMAT
    } else {
        date_format
    };
    check_date_format(date_format).map_err(Error::Validation)?;
    let before = settings(pool).await?;
    sqlx::query(
        "UPDATE classification_settings SET title_template = $1, title_date_format = $2,
             updated_at = now()",
    )
    .bind(template)
    .bind(date_format)
    .execute(pool)
    .await?;
    if before.template != template || before.date_format != date_format {
        audit::record(
            pool,
            actor,
            "classification.title_template_changed",
            None,
            json!({ "template": template, "date_format": date_format }),
        )
        .await?;
    }
    view(pool).await
}

/// Met en file le calcul du titre des documents existants dont le titre est par
/// défaut ou déjà généré. Retourne le nombre de documents mis en file.
pub async fn apply_all(pool: &PgPool, actor: &Actor) -> Result<u64> {
    if settings(pool).await?.template.is_empty() {
        return Err(Error::Validation(
            "aucun modèle de titre n'est réglé".into(),
        ));
    }
    let n = sqlx::query(&format!(
        "INSERT INTO jobs (kind, document_id, priority)
         SELECT $1, d.id, $2 FROM documents d WHERE {ELIGIBLE}
         ON CONFLICT (kind, document_id) WHERE status = 'queued' DO NOTHING"
    ))
    .bind(jobs::GENERATE_TITLE)
    .bind(jobs::PRIORITY_BACKGROUND)
    .execute(pool)
    .await?
    .rows_affected();
    audit::record(
        pool,
        actor,
        "classification.title_template_applied",
        None,
        json!({ "documents": n }),
    )
    .await?;
    Ok(n)
}

#[derive(FromRow)]
struct Row {
    title: String,
    title_source: String,
    status: Status,
    deleted: bool,
    correspondent: Option<String>,
    category: Option<String>,
    document_date: Option<NaiveDate>,
}

const ROW: &str = "SELECT d.title, d.title_source, d.status, d.deleted_at IS NOT NULL AS deleted,
        r.name AS correspondent, c.name AS category, d.document_date
     FROM documents d
     LEFT JOIN correspondents r ON r.id = d.correspondent_id
     LEFT JOIN categories c ON c.id = d.category_id
     WHERE d.id = $1";

fn render(s: &Settings, row: &Row) -> Option<String> {
    let t = Template::parse(&s.template).ok()?;
    t.render(
        &Values {
            correspondent: row.correspondent.as_deref(),
            category: row.category.as_deref(),
            date: row.document_date,
        },
        &s.date_format,
    )
}

/// Titre que le modèle donnerait au document (affichage) ; `None` sans modèle, sans
/// valeur ou s'il est égal au titre en place.
pub async fn proposal(pool: &PgPool, id: Uuid) -> Result<Option<String>> {
    let s = settings(pool).await?;
    if s.template.is_empty() {
        return Ok(None);
    }
    let Some(row) = sqlx::query_as::<_, Row>(ROW)
        .bind(id)
        .fetch_optional(pool)
        .await?
    else {
        return Ok(None);
    };
    Ok(render(&s, &row).filter(|t| *t != row.title))
}

/// Calcule le titre d'un document d'après le modèle et l'enregistre s'il change.
/// Sans `force`, seulement pour un titre par défaut ou déjà généré et des valeurs
/// arrêtées (auto-confirmé, à contrôler ou confirmé) ; avec `force` (demande
/// explicite sur la fiche), quel que soit le titre en place. La génération est
/// inscrite au journal ; `metadata.json` n'est pas réécrit (à l'appelant de le
/// faire). Retourne vrai si le titre a changé.
pub async fn refresh(pool: &PgPool, id: Uuid, actor: &Actor, force: bool) -> Result<bool> {
    let s = settings(pool).await?;
    if s.template.is_empty() {
        return if force {
            Err(Error::Validation(
                "aucun modèle de titre n'est réglé".into(),
            ))
        } else {
            Ok(false)
        };
    }
    let mut tx = pool.begin().await?;
    let Some(row) = sqlx::query_as::<_, Row>(&format!("{ROW} FOR UPDATE OF d"))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return if force {
            Err(Error::NotFound)
        } else {
            Ok(false)
        };
    };
    let source = Source::parse(&row.title_source).unwrap_or(Source::User);
    if row.deleted {
        return if force {
            Err(Error::Validation(
                "le document est dans la corbeille".into(),
            ))
        } else {
            Ok(false)
        };
    }
    let settled = matches!(
        row.status,
        Status::Auto | Status::Sample | Status::Confirmed
    );
    if !force && !(source.replaceable() && settled) {
        return Ok(false);
    }
    let Some(title) = render(&s, &row) else {
        return if force {
            Err(Error::Validation(
                "ni correspondant, ni catégorie, ni date : le titre ne peut pas être calculé"
                    .into(),
            ))
        } else {
            Ok(false)
        };
    };
    if title == row.title && source == Source::Generated {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE documents SET title = $2, title_source = 'generated', updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&title)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit::record(
        pool,
        actor,
        "document.title_generated",
        Some(&id.to_string()),
        json!({ "from": row.title, "to": title }),
    )
    .await?;
    Ok(title != row.title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, j: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, j).unwrap()
    }

    fn render(
        t: &str,
        c: Option<&str>,
        k: Option<&str>,
        date: Option<NaiveDate>,
    ) -> Option<String> {
        Template::parse(t).unwrap().render(
            &Values {
                correspondent: c,
                category: k,
                date,
            },
            DEFAULT_DATE_FORMAT,
        )
    }

    #[test]
    fn modele_complet() {
        let t = SUGGESTED_TEMPLATE;
        let date = Some(d(2026, 10, 14));
        assert_eq!(
            render(t, Some("EDL SA"), Some("Facture"), date).as_deref(),
            Some("EDL SA : Facture 14.10.2026")
        );
    }

    #[test]
    fn valeurs_manquantes() {
        let t = SUGGESTED_TEMPLATE;
        let date = Some(d(2026, 10, 14));
        assert_eq!(
            render(t, None, Some("Facture"), date).as_deref(),
            Some("Facture 14.10.2026")
        );
        assert_eq!(
            render(t, Some("EDL SA"), None, date).as_deref(),
            Some("EDL SA : 14.10.2026")
        );
        assert_eq!(
            render(t, Some("EDL SA"), Some("Facture"), None).as_deref(),
            Some("EDL SA : Facture")
        );
        assert_eq!(render(t, None, None, date).as_deref(), Some("14.10.2026"));
        assert_eq!(render(t, Some("  "), None, None), None);
        assert_eq!(render(t, None, None, None), None);
        // Texte avant la première et après la dernière variable : gardé.
        let t = "Facture {correspondant}, {date} (scan)";
        assert_eq!(
            render(t, None, None, date).as_deref(),
            Some("Facture 14.10.2026 (scan)")
        );
        assert_eq!(
            render(t, Some("Garage"), None, None).as_deref(),
            Some("Facture Garage (scan)")
        );
        assert_eq!(render(t, None, None, None), None);
    }

    #[test]
    fn variables_et_erreurs() {
        assert!(Template::parse("{Catégorie} {categorie} { date }").is_ok());
        assert!(Template::parse("sans variable").is_err());
        assert!(Template::parse("{inconnue}").is_err());
        assert!(Template::parse("{date").is_err());
        assert!(Template::parse("date}").is_err());
        assert!(Template::parse("{{date}}").is_err());
    }

    #[test]
    fn formats_de_date() {
        let x = d(2026, 8, 4);
        assert_eq!(format_date(x, "JJ.MM.AAAA"), "04.08.2026");
        assert_eq!(format_date(x, "AAAA-MM-JJ"), "2026-08-04");
        assert_eq!(format_date(x, "JJ MMMM AAAA"), "04 août 2026");
        assert_eq!(format_date(x, "MM/AA"), "08/26");
        assert!(check_date_format("JJ.MM.AAAA").is_ok());
        assert!(check_date_format("xyz").is_err());
        assert!(check_date_format("").is_err());
    }

    #[test]
    fn origines() {
        assert_eq!(
            default_title("2024-03-15_facture_EDF.pdf"),
            "2024 03 15 facture EDF"
        );
        assert_eq!(infer("scan 001", Some("scan_001.pdf"), false), Source::File);
        assert_eq!(
            infer("Mon titre", Some("scan_001.pdf"), false),
            Source::User
        );
        assert_eq!(
            infer("scan 001", Some("scan_001.pdf"), true),
            Source::Import
        );
        assert_eq!(infer("x", None, false), Source::User);
        for s in ["file", "generated", "user", "import"] {
            assert_eq!(Source::parse(s).unwrap().as_str(), s);
        }
        assert!(Source::File.replaceable() && !Source::User.replaceable());
    }
}
