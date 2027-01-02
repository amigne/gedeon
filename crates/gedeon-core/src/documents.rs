//! Documents : dépôt, consultation, classement, corbeille, liens libres.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

use crate::catalog::{self, Field};
use crate::jobs;
use crate::storage::{self, StagedFile, Storage};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize, Deserialize)]
#[sqlx(type_name = "document_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Non confirmé : valeurs retenues incertaines, à examiner par un humain.
    Unconfirmed,
    /// Auto-confirmé : toutes les sources concordent (F-64).
    Auto,
    /// À contrôler : aurait été auto-confirmé, tiré au sort pour mesurer le taux
    /// d'erreur de l'auto-confirmation.
    Sample,
    /// Confirmé par un humain.
    Confirmed,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct DocumentFile {
    pub id: Uuid,
    #[serde(skip)]
    pub document_id: Uuid,
    pub position: i32,
    pub original_name: String,
    pub stored_name: String,
    pub mime_type: String,
    pub size: i64,
    #[serde(serialize_with = "hex")]
    pub sha256: Vec<u8>,
    pub created_at: DateTime<Utc>,
    /// Version PDF avec couche texte produite par l'OCR.
    pub ocr_name: Option<String>,
    pub page_count: Option<i32>,
    pub has_thumbnail: bool,
    pub processed_at: Option<DateTime<Utc>>,
    pub process_error: Option<String>,
    /// Encodage d'un fichier texte (`utf-8`, `windows-1252`), trouvé au dépôt.
    #[serde(skip)]
    pub charset: Option<String>,
}

fn hex<S: serde::Serializer>(bytes: &[u8], s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// Ligne de liste.
#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Summary {
    pub id: Uuid,
    pub title: String,
    pub category_id: Option<Uuid>,
    pub correspondent_id: Option<Uuid>,
    pub document_date: Option<NaiveDate>,
    pub status: Status,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub file_count: i64,
    pub tag_ids: Vec<Uuid>,
    /// Fichier dont la vignette représente le document.
    pub thumbnail_file_id: Option<Uuid>,
    /// Traitement (OCR…) en attente ou en cours.
    pub processing_pending: bool,
    /// Recherche : pertinence et extrait du contenu, les termes trouvés entre
    /// `HIGHLIGHT_START` et `HIGHLIGHT_END`.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<f32>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

/// Marqueurs des termes trouvés dans les extraits (jamais du HTML).
pub const HIGHLIGHT_START: char = '\u{2063}';
pub const HIGHLIGHT_END: char = '\u{2064}';

#[derive(Debug, Clone, Serialize)]
pub struct FieldValue {
    pub field_id: Uuid,
    pub value: Value,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct FolderRef {
    pub id: Uuid,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct LinkRef {
    pub document_id: Uuid,
    pub title: String,
    pub note: String,
}

/// Identifiant d'origine d'un document importé (migration).
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ExternalRef {
    pub system: String,
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Detail {
    #[serde(flatten)]
    pub summary: Summary,
    /// Origine du titre : `file`, `generated`, `user` ou `import` (issue #91).
    pub title_source: String,
    /// Titre que donnerait le modèle, s'il en est réglé un et qu'il diffère du titre.
    pub title_proposal: Option<String>,
    pub notes: String,
    pub source: String,
    pub created_by: Option<Uuid>,
    #[serde(skip)]
    pub storage_path: String,
    pub files: Vec<DocumentFile>,
    pub fields: Vec<FieldValue>,
    pub folders: Vec<FolderRef>,
    pub links: Vec<LinkRef>,
    /// Texte extrait de l'ensemble des fichiers.
    pub content: String,
    /// Données lues dans le document (QR-facture, dates).
    pub extracted: Value,
    /// Valeurs candidates de chaque champ et valeur retenue (F-64).
    pub candidates: crate::candidates::View,
    /// Confirmation humaine : date et auteur.
    pub confirmed_at: Option<DateTime<Utc>>,
    pub confirmed_by: Option<String>,
    /// Renvoyé à classer : reste non confirmé jusqu'à la prochaine validation.
    pub returned: bool,
    /// Découpage proposé par l'IA (pages après lesquelles couper).
    pub split_after: Vec<i32>,
    /// Proposition de l'IA attendue : l'état est calculé après sa réponse (plafond
    /// atteint : « en attente de l'IA »).
    pub ai_pending: bool,
    pub processing: jobs::Processing,
    /// Identifiants d'origine (document importé d'un autre logiciel).
    pub external_refs: Vec<ExternalRef>,
    /// Dernière proposition de l'IA (F-60) et son éventuel échec.
    pub ai_suggested_at: Option<chrono::DateTime<chrono::Utc>>,
    pub ai_error: Option<String>,
    /// Proposition de l'IA (candidats actifs de l'IA).
    pub ai_proposal: Option<Value>,
    /// Qualité de lecture estimée (F-63), de 0 à 1.
    pub read_quality: Option<f32>,
    /// Envoi dont fait partie le document (issue #4) et ses autres documents.
    pub shipment_id: Option<Uuid>,
    pub shipment: Vec<crate::shipments::Member>,
}

macro_rules! summary_columns {
    () => {
        "SELECT d.id, d.title, d.category_id, d.correspondent_id, d.document_date,
       d.status, d.created_at, d.updated_at, d.deleted_at,
       (SELECT count(*) FROM document_files f WHERE f.document_id = d.id) AS file_count,
       ARRAY(SELECT dt.tag_id FROM document_tags dt WHERE dt.document_id = d.id) AS tag_ids,
       (SELECT f.id FROM document_files f WHERE f.document_id = d.id AND f.has_thumbnail
        ORDER BY f.position LIMIT 1) AS thumbnail_file_id,
       EXISTS (SELECT 1 FROM jobs j WHERE j.document_id = d.id
               AND j.status IN ('queued', 'running')
               AND j.kind <> 'sync_metadata') AS processing_pending"
    };
}
const SUMMARY_SELECT: &str = concat!(summary_columns!(), "\nFROM documents d");

pub async fn get(pool: &PgPool, id: Uuid) -> Result<Detail> {
    let summary = sqlx::query_as::<_, Summary>(&format!("{SUMMARY_SELECT} WHERE d.id = $1"))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)?;
    #[allow(clippy::type_complexity)]
    let (notes, source, created_by, storage_path, content, extracted): (
        String,
        String,
        Option<Uuid>,
        String,
        String,
        Value,
    ) = sqlx::query_as(
        "SELECT notes, source, created_by, storage_path, content, extracted
         FROM documents WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    #[allow(clippy::type_complexity)]
    let (ai_suggested_at, ai_error, read_quality, shipment_id): (
        Option<chrono::DateTime<chrono::Utc>>,
        Option<String>,
        Option<f32>,
        Option<Uuid>,
    ) = sqlx::query_as(
        "SELECT ai_suggested_at, ai_error, read_quality, shipment_id
         FROM documents WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    #[allow(clippy::type_complexity)]
    let (confirmed_at, confirmed_by, returned, split_after, ai_pending, title_source): (
        Option<DateTime<Utc>>,
        Option<String>,
        bool,
        Vec<i32>,
        bool,
        String,
    ) = sqlx::query_as(
        "SELECT confirmed_at, confirmed_by_name, returned, ai_split_after, ai_pending, title_source
         FROM documents WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    let (candidates, _) = crate::candidates::view(pool, id, summary.category_id).await?;
    let ai_proposal = ai_proposal(&candidates);
    let processing = jobs::document_state(pool, id).await?;
    let files = sqlx::query_as::<_, DocumentFile>(
        "SELECT * FROM document_files WHERE document_id = $1 ORDER BY position",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let fields = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT field_id, value FROM document_field_values WHERE document_id = $1",
    )
    .bind(id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(field_id, value)| FieldValue { field_id, value })
    .collect();
    let folders = sqlx::query_as::<_, FolderRef>(
        "SELECT f.id, f.title FROM folders f JOIN folder_documents fd ON fd.folder_id = f.id
         WHERE fd.document_id = $1 ORDER BY f.title",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let links = sqlx::query_as::<_, LinkRef>(
        "SELECT d.id AS document_id, d.title, l.note FROM document_links l
         JOIN documents d ON d.id = CASE WHEN l.a_id = $1 THEN l.b_id ELSE l.a_id END
         WHERE (l.a_id = $1 OR l.b_id = $1) AND d.deleted_at IS NULL ORDER BY d.title",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let external_refs = sqlx::query_as::<_, ExternalRef>(
        "SELECT system, external_id FROM document_external_refs WHERE document_id = $1
         ORDER BY system, length(external_id), external_id",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let title_proposal = crate::titles::proposal(pool, id).await?;
    Ok(Detail {
        summary,
        title_source,
        title_proposal,
        notes,
        source,
        created_by,
        storage_path,
        files,
        fields,
        folders,
        links,
        content,
        extracted,
        candidates,
        confirmed_at,
        confirmed_by,
        returned,
        split_after,
        ai_pending,
        processing,
        external_refs,
        ai_suggested_at,
        ai_error,
        ai_proposal,
        read_quality,
        shipment_id,
        shipment: match shipment_id {
            Some(_) => crate::shipments::members(pool, id).await?,
            None => Vec::new(),
        },
    })
}

/// Dernière proposition de l'IA reconstituée à partir de ses candidats (forme de
/// `ai::Proposal`), pour l'affichage des écarts de la reprise (F-62).
fn ai_proposal(v: &crate::candidates::View) -> Option<Value> {
    use crate::candidates::Source;
    let latest = v
        .candidates
        .iter()
        .filter(|c| c.source == Source::Ai)
        .map(|c| c.created_at)
        .max()?;
    let mut p = serde_json::Map::new();
    let mut tags = Vec::new();
    let mut fields = serde_json::Map::new();
    for c in v
        .candidates
        .iter()
        .filter(|c| c.source == Source::Ai && c.created_at == latest)
    {
        match (c.field, &c.field_id) {
            ("category", _) if !c.value.is_null() => {
                p.insert("category_id".into(), c.value.clone());
            }
            ("correspondent", _) if !c.value.is_null() => {
                p.insert("correspondent_id".into(), c.value.clone());
            }
            ("correspondent", _) if c.new_correspondent.is_some() => {
                p.insert("new_correspondent".into(), json!(c.new_correspondent));
            }
            ("date", _) if !c.value.is_null() => {
                p.insert("document_date".into(), c.value.clone());
            }
            ("tag", Some(t)) if c.value == Value::Bool(true) => tags.push(json!(t)),
            ("custom", Some(f)) if !c.value.is_null() => {
                fields.insert(f.to_string(), c.value.clone());
            }
            _ => {}
        }
    }
    if !tags.is_empty() {
        p.insert("tag_ids".into(), Value::Array(tags));
    }
    if !fields.is_empty() {
        p.insert("fields".into(), Value::Object(fields));
    }
    (!p.is_empty()).then_some(Value::Object(p))
}

// --- Liste -----------------------------------------------------------------------

/// Tri de la liste : une colonne, dans un sens ou dans l'autre (issue #100). Les
/// valeurs sans suffixe gardent leur sens d'avant (`added`, `date` : plus récents
/// d'abord ; `title` : A → Z), pour ne pas casser les liens existants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    Relevance,
    /// Ajout, plus récents d'abord.
    Added,
    /// Ajout, plus anciens d'abord (file de classement).
    AddedAsc,
    /// Date du document, plus récente d'abord ; sans date à la fin.
    Date,
    DateAsc,
    Title,
    TitleDesc,
    /// Catégorie, par nom ; sans catégorie à la fin, dans les deux sens.
    Category,
    CategoryDesc,
    Correspondent,
    CorrespondentDesc,
    /// Suppression (corbeille), plus récente d'abord.
    Deleted,
    DeletedAsc,
}

impl Sort {
    /// Tri par défaut : pertinence avec une recherche, date de suppression dans la
    /// corbeille, date du document sinon.
    fn default_for(f: &ListFilter, search: bool) -> Self {
        if search {
            Sort::Relevance
        } else if f.trash {
            Sort::Deleted
        } else {
            Sort::Date
        }
    }

    /// Clause ORDER BY, toujours départagée par l'identifiant (pagination stable).
    /// `relevance` : ordre de la pertinence, selon la requête.
    fn order_by(self, relevance: &'static str) -> &'static str {
        match self {
            Sort::Relevance => relevance,
            Sort::Added => " ORDER BY d.created_at DESC, d.id DESC",
            Sort::AddedAsc => " ORDER BY d.created_at, d.id",
            Sort::Date => " ORDER BY d.document_date DESC NULLS LAST, d.created_at DESC, d.id DESC",
            Sort::DateAsc => " ORDER BY d.document_date ASC NULLS LAST, d.created_at, d.id",
            Sort::Title => " ORDER BY lower(d.title), d.id",
            Sort::TitleDesc => " ORDER BY lower(d.title) DESC, d.id DESC",
            Sort::Category => {
                " ORDER BY (SELECT lower(c.name) FROM categories c WHERE c.id = d.category_id) NULLS LAST, lower(d.title), d.id"
            }
            Sort::CategoryDesc => {
                " ORDER BY (SELECT lower(c.name) FROM categories c WHERE c.id = d.category_id) DESC NULLS LAST, lower(d.title), d.id"
            }
            Sort::Correspondent => {
                " ORDER BY (SELECT lower(c.name) FROM correspondents c WHERE c.id = d.correspondent_id) NULLS LAST, lower(d.title), d.id"
            }
            Sort::CorrespondentDesc => {
                " ORDER BY (SELECT lower(c.name) FROM correspondents c WHERE c.id = d.correspondent_id) DESC NULLS LAST, lower(d.title), d.id"
            }
            Sort::Deleted => " ORDER BY d.deleted_at DESC NULLS LAST, d.id DESC",
            Sort::DeletedAsc => " ORDER BY d.deleted_at ASC NULLS LAST, d.id",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListFilter {
    pub status: Option<Status>,
    pub category_id: Option<Uuid>,
    pub correspondent_id: Option<Uuid>,
    pub tag_id: Option<Uuid>,
    pub folder_id: Option<Uuid>,
    /// Plusieurs étiquettes (toutes requises), séparées par des virgules.
    pub tags: Option<String>,
    /// Recherche plein texte : mots, "expression exacte", -exclusion, OR.
    pub q: Option<String>,
    /// Période sur la date du document (incluse).
    pub date_from: Option<NaiveDate>,
    pub date_to: Option<NaiveDate>,
    /// Période sur la date d'ajout (incluse).
    pub added_from: Option<NaiveDate>,
    pub added_to: Option<NaiveDate>,
    /// Filtre sur un champ personnalisé : `field_id`, `field_op`, `field_value`.
    pub field_id: Option<Uuid>,
    pub field_op: Option<FieldOp>,
    pub field_value: Option<String>,
    /// Échéance non traitée au plus tard à cette date (F-51), reports compris.
    pub deadline_before: Option<NaiveDate>,
    /// Lecture douteuse (F-63) : qualité de lecture estimée sous le seuil.
    #[serde(default)]
    pub doubtful: bool,
    /// Champs obligatoires de la catégorie sans valeur (documents confirmés avant
    /// l'ajout d'un champ obligatoire, F-64).
    #[serde(default)]
    pub missing_required: bool,
    /// Dernière proposition de l'IA en échec (refus, réponse interrompue…), reprise
    /// du fonds comme classification automatique ou manuelle.
    #[serde(default)]
    pub ai_failed: bool,
    /// Corbeille au lieu des documents actifs.
    #[serde(default)]
    pub trash: bool,
    /// Recherche par le sens (F-34) : `false` revient au plein texte seul.
    pub semantic: Option<bool>,
    /// Second temps de la recherche (issue #101) : seulement les documents trouvés par
    /// le sens et pas par le plein texte.
    #[serde(default)]
    pub meaning: bool,
    /// Par défaut : pertinence s'il y a une recherche, sinon ajout récent.
    pub sort: Option<Sort>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct Page {
    pub total: i64,
    pub items: Vec<Summary>,
    /// Recherche par le sens : utilisée (`true`), disponible mais écartée (`false`) ;
    /// absent sans recherche ou sans modèle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic: Option<bool>,
}

/// Question vectorisée, pour la recherche hybride.
pub struct QueryVector {
    /// Vecteur au format pgvector (voir `semantic::literal`).
    pub literal: String,
    /// Similarité minimale d'un document trouvé seulement par le sens.
    pub min_similarity: f32,
}

/// Constante de la fusion des classements (Reciprocal Rank Fusion).
const RRF_K: f64 = 60.0;
/// Morceaux les plus proches examinés pour une recherche par le sens.
const VECTOR_CANDIDATES: i64 = 200;

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FieldOp {
    Eq,
    Gt,
    Gte,
    Lt,
    Lte,
    Contains,
}

/// Recherche préparée à partir de `q`.
struct Search {
    q: String,
    /// Tolérance aux fautes (trigrammes) : pas pour les expressions exactes,
    /// les exclusions ni les recherches trop courtes.
    fuzzy: bool,
    /// Documents trouvés par approximation seulement, triés par identifiant, et leur
    /// ressemblance de 0 à 1 (voir [`Search::resolve`]).
    approx: Vec<Uuid>,
    scores: Vec<f32>,
}

/// Tolérance aux fautes : à partir de ce nombre de correspondances exactes, les
/// approchées ne sont plus cherchées (issue #118). Elles sont toujours classées après
/// les exactes.
const FUZZY_BELOW: i64 = 50;
/// Au-delà de ce nombre de mots, la recherche n'est plus tolérante aux fautes.
const FUZZY_MAX_TOKENS: usize = 20;
/// Mots proches retenus pour chaque mot cherché, les plus ressemblants d'abord.
const FUZZY_MAX_WORDS: usize = 200;

/// Nombre de fautes entre deux mots : lettre ajoutée, retirée ou remplacée, ou deux
/// lettres voisines inversées.
fn typos(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut before: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            row[j] = (prev[j] + 1)
                .min(row[j - 1] + 1)
                .min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        before = std::mem::replace(&mut prev, row);
    }
    prev[b.len()]
}

/// Chiffres d'une référence, y compris ceux que l'OCR lit comme des lettres.
fn digits(word: &str) -> String {
    word.chars()
        .map(|c| match c {
            'o' => '0',
            'i' | 'l' => '1',
            c => c,
        })
        .filter(char::is_ascii_digit)
        .collect()
}

/// Mots obtenus en inversant deux lettres voisines.
fn swaps(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    (1..chars.len())
        .filter(|i| chars[i - 1] != chars[*i])
        .map(|i| {
            let mut c = chars.clone();
            c.swap(i - 1, i);
            c.into_iter().collect()
        })
        .collect()
}

/// Ressemblance (de 0 à 1) d'un mot des documents avec un mot cherché, ou `None` s'il en
/// est trop éloigné : deux fautes au plus (une pour un mot de quatre lettres), ou un mot
/// qui contient celui cherché. Les chiffres d'un nombre ou d'une référence n'ont pas de
/// faute, confusions d'OCR mises à part : 2023 n'est pas 2024.
#[allow(clippy::cast_precision_loss)]
fn closeness(token: &str, word: &str) -> Option<f32> {
    let len = token.chars().count();
    let allowed = match len {
        _ if !token.chars().any(char::is_alphabetic) => 0,
        0..4 => 0,
        4 => 1,
        _ => 2,
    };
    let n = typos(token, word);
    let is_reference = token.chars().filter(char::is_ascii_digit).count() >= 3;
    (word.contains(token) || n <= allowed && (!is_reference || digits(token) == digits(word)))
        .then(|| 1.0 - n as f32 / len.max(word.chars().count()).max(1) as f32)
}

impl Search {
    fn from(q: Option<&str>) -> Option<Self> {
        let q: String = q?.trim().chars().take(500).collect();
        if q.is_empty() {
            return None;
        }
        // Guillemets : droits ou typographiques (rendus droits par `gedeon_search_clean`).
        let fuzzy = !q.contains(['"', '“', '”', '„'])
            && !q.split_whitespace().any(|w| w.starts_with('-'))
            && q.chars().count() >= 4;
        Some(Self {
            q,
            fuzzy,
            approx: Vec::new(),
            scores: Vec::new(),
        })
    }

    /// Compte les correspondances du plein texte, filtres appliqués, et retient celles
    /// trouvées par approximation, seulement s'il y a peu de correspondances exactes. La
    /// décision ne dépend ni de la page ni du tri.
    async fn resolve(&mut self, db: &mut sqlx::PgConnection, f: &ListFilter) -> Result<i64> {
        // Garde-fou : une recherche ne garde pas une connexion indéfiniment.
        sqlx::query("SET LOCAL statement_timeout = '30s'")
            .execute(&mut *db)
            .await?;
        let mut qb = QueryBuilder::<Postgres>::new("");
        push_search_cte(&mut qb, self, None);
        qb.push("SELECT count(*) FROM documents d, s");
        push_filters(&mut qb, f, None, None);
        qb.push(" AND d.search_vector @@ s.tsq");
        let exact: i64 = qb.build_query_scalar().fetch_one(&mut *db).await?;
        if !self.fuzzy || exact >= FUZZY_BELOW {
            return Ok(exact);
        }
        self.approximate(db, f).await?;
        Ok(exact + i64::try_from(self.approx.len()).unwrap_or(0))
    }

    /// Documents qui contiennent chaque mot cherché, tel quel ou à quelques fautes près :
    /// mots proches pris dans le vocabulaire (`search_words`), puis plein texte.
    async fn approximate(&mut self, db: &mut sqlx::PgConnection, f: &ListFilter) -> Result<()> {
        let (rest, exact) = split_references(&self.q);
        // Mots cherchés, découpés comme les documents. 12 : espaces ; 15 à 17 : mots
        // composés, dont les parties sont aussi rendues. Mots vides écartés.
        let tokens: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT token FROM ts_parse('pg_catalog.default', lower(gedeon_search_clean($1)))
             WHERE tokid NOT IN (12, 15, 16, 17)
               AND numnode(plainto_tsquery('gedeon_fr', token)) > 0",
        )
        .bind(&rest)
        .fetch_all(&mut *db)
        .await?;
        if tokens.is_empty() || tokens.len() > FUZZY_MAX_TOKENS {
            return Ok(());
        }
        // Présélection large par trigrammes, triée ensuite par `closeness`. Deux critères,
        // chacun avec l'index (un OR ne l'utiliserait pas) : partie du mot, mot entier.
        // Deux lettres inversées changent presque tous les trigrammes d'un mot court : ces
        // variantes sont cherchées telles quelles.
        sqlx::query(
            "SELECT set_config('pg_trgm.word_similarity_threshold', '0.3', true),
                    set_config('pg_trgm.similarity_threshold', '0.25', true)",
        )
        .execute(&mut *db)
        .await?;
        let (mut ords, mut words, mut sims) = (Vec::new(), Vec::new(), Vec::new());
        for (ord, token) in (0i32..).zip(&tokens) {
            let near: Vec<String> = sqlx::query_scalar(
                "SELECT word FROM search_words WHERE $1 <% word
                 UNION SELECT word FROM search_words WHERE word % $1
                 UNION SELECT word FROM search_words WHERE word = ANY($2)",
            )
            .bind(token)
            .bind(swaps(token))
            .fetch_all(&mut *db)
            .await?;
            let mut near: Vec<(f32, String)> = near
                .into_iter()
                .filter(|w| w != token)
                .filter_map(|w| closeness(token, &w).map(|c| (c, w)))
                .collect();
            near.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            near.truncate(FUZZY_MAX_WORDS);
            near.push((1.0, token.clone()));
            for (sim, word) in near {
                ords.push(ord);
                words.push(word);
                sims.push(sim);
            }
        }
        // Le planificateur sous-estime le coût de lecture des `search_vector` et
        // parcourrait tous les documents pour chaque mot : index du plein texte imposé.
        set_index_only(db, true).await?;
        let mut qb = QueryBuilder::<Postgres>::new("");
        push_search_cte(&mut qb, self, None);
        qb.push(
            ", near AS MATERIALIZED (
                 SELECT ord, plainto_tsquery('gedeon_fr', word) AS tsq, max(sim) AS sim
                 FROM unnest(",
        )
        .push_bind(ords)
        .push("::int[], ")
        .push_bind(words)
        .push("::text[], ")
        .push_bind(sims)
        .push(
            "::real[]) u(ord, word, sim) GROUP BY 1, 2),
             hits AS MATERIALIZED (
                 SELECT n.ord, x.id, max(n.sim) AS sim
                 FROM near n JOIN documents x ON x.search_vector @@ n.tsq GROUP BY 1, 2),
             found AS MATERIALIZED (
                 SELECT id, avg(sim)::real AS score FROM hits GROUP BY id HAVING count(*) = ",
        )
        .push_bind(i64::try_from(tokens.len()).unwrap_or(i64::MAX))
        .push(") SELECT d.id, a.score FROM found a JOIN documents d ON d.id = a.id CROSS JOIN s");
        push_filters(&mut qb, f, None, None);
        if !exact.is_empty() {
            qb.push(
                " AND d.search_vector @@ websearch_to_tsquery('gedeon_fr', gedeon_search_clean(",
            )
            .push_bind(exact)
            .push("))");
        }
        qb.push(" AND NOT d.search_vector @@ s.tsq ORDER BY d.id");
        let found: Vec<(Uuid, f32)> = qb.build_query_as().fetch_all(&mut *db).await?;
        set_index_only(db, false).await?;
        (self.approx, self.scores) = found.into_iter().unzip();
        Ok(())
    }
}

/// Impose les index (parcours « bitmap », le seul possible avec GIN) jusqu'à la fin de la
/// transaction, ou rétablit les réglages du serveur.
async fn set_index_only(db: &mut sqlx::PgConnection, on: bool) -> Result<()> {
    let value = if on { "off" } else { "DEFAULT" };
    for setting in ["enable_seqscan", "enable_indexscan", "jit"] {
        sqlx::query(&format!("SET LOCAL {setting} = {value}"))
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

/// Signes que `gedeon_search_clean` remplace par des espaces.
const JOINERS: [char; 6] = ['/', '\\', '<', '>', '–', '—'];

/// Met entre guillemets les termes que `gedeon_search_clean` couperait en plusieurs mots
/// (« 15/03/2024 ») : ils sont cherchés, ou exclus, comme des expressions exactes. Ce qui
/// est déjà entre guillemets n'est pas modifié.
fn quote_joined(q: &str) -> String {
    let q = q.replace(['“', '”', '„'], "\"");
    let quote = |w: &str| {
        let (minus, term) = w.strip_prefix('-').map_or(("", w), |t| ("-", t));
        if !term.contains(char::is_alphanumeric) {
            // Signes seuls : rien à chercher (trop de tirets feraient échouer PostgreSQL).
            String::new()
        } else if term.contains(JOINERS) {
            format!("{minus}\"{term}\"")
        } else {
            w.to_owned()
        }
    };
    q.split('"')
        .enumerate()
        .map(|(i, part)| {
            if i % 2 == 1 {
                part.to_owned()
            } else {
                part.split(char::is_whitespace)
                    .map(quote)
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        })
        .collect::<Vec<_>>()
        .join("\"")
}

/// Retire d'une recherche (guillemets droits) les termes répétés, sans en changer le sens :
/// l'extrait se calcule en un temps proportionnel aux répétitions de la recherche
/// multipliées par celles du document (issue #132).
fn dedupe_terms(q: &str) -> String {
    let mut quoted = false;
    let terms: Vec<&str> = q
        .split(|c: char| {
            quoted ^= c == '"';
            !quoted && c.is_whitespace()
        })
        .filter(|t| !t.is_empty())
        .collect();
    // « OR » sépare des groupes de termes, tous exigés dans un groupe. Comme pour
    // PostgreSQL, c'est un simple mot là où un terme est attendu (en début de recherche ou
    // après un autre « or ») et en fin de recherche (issue #191).
    let mut groups: Vec<Vec<&str>> = vec![Vec::new()];
    for (i, term) in terms.iter().enumerate() {
        let expected = groups.last().is_none_or(Vec::is_empty);
        if term.eq_ignore_ascii_case("or") && !expected && i + 1 < terms.len() {
            groups.push(Vec::new());
        } else if let Some(group) = groups.last_mut() {
            group.push(term);
        }
    }
    let mut seen_groups = HashSet::new();
    groups
        .into_iter()
        .filter_map(|group| {
            let mut seen = HashSet::new();
            let (mut keys, kept): (Vec<String>, Vec<&str>) = group
                .iter()
                .map(|t| (crate::text::fold(t), *t))
                .filter(|(key, _)| seen.insert(key.clone()))
                .unzip();
            keys.sort_unstable();
            seen_groups.insert(keys).then(|| kept.join(" "))
        })
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Répétitions admises dans une expression pour la surligner telle quelle.
const MAX_REPEATS: usize = 10;

/// Recherche à surligner dans l'extrait. Une expression qui répète sans cesse les mêmes
/// mots y est remplacée par ces mots, pour la même raison que [`dedupe_terms`].
fn highlighted(q: &str) -> String {
    let mut quoted = false;
    let terms = q.split(|c: char| {
        quoted ^= c == '"';
        !quoted && c.is_whitespace()
    });
    terms
        .map(|term| {
            let words: Vec<&str> = term
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect();
            let mut seen = HashSet::new();
            let distinct: Vec<&str> = words
                .iter()
                .filter(|w| seen.insert(crate::text::fold(w)))
                .copied()
                .collect();
            if words.len() - distinct.len() <= MAX_REPEATS {
                term.to_owned()
            } else if term.starts_with('-') {
                // Terme exclu : rien à surligner.
                String::new()
            } else {
                distinct.join(" ")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Sépare d'une recherche les dates et références à barre oblique (« 15/03/2024 ») : sans
/// tolérance aux fautes, elles restent des expressions exactes, rendues entre guillemets.
fn split_references(q: &str) -> (String, String) {
    let (exact, rest): (Vec<&str>, Vec<&str>) = q
        .split_whitespace()
        .partition(|w| w.contains(JOINERS) && w.chars().filter(char::is_ascii_digit).count() >= 3);
    (rest.join(" "), quote_joined(&exact.join(" ")))
}

/// `WITH s AS (…)` : requête plein texte (`tsq`) et mots à surligner (`hl`), une seule fois.
/// Avec `v` (recherche hybride), `v` : documents des morceaux les plus proches.
fn push_search_cte(
    qb: &mut QueryBuilder<'_, Postgres>,
    s: &Search,
    v: Option<(&QueryVector, &ListFilter)>,
) {
    let q = dedupe_terms(&quote_joined(&s.q));
    let hl = highlighted(&q);
    qb.push("WITH s AS (SELECT websearch_to_tsquery('gedeon_fr', gedeon_search_clean(")
        .push_bind(q)
        .push(")) AS tsq, websearch_to_tsquery('gedeon_fr', gedeon_search_clean(")
        .push_bind(hl)
        .push(")) AS hl) ");
    if let Some((v, f)) = v {
        // Documents des morceaux les plus proches (index HNSW, parcours itératif) :
        // filtres de la liste appliqués pendant le parcours, sinon les candidats
        // seraient pris parmi tous les documents (corbeille comprise) et un filtre
        // n'en laisserait parfois aucun. Vecteurs du modèle courant et du texte
        // actuel seulement (pas ceux d'un texte modifié depuis).
        qb.push(
            ", v AS (SELECT c.document_id, max(1 - c.dist)::real AS sim FROM (
                 SELECT ch.document_id, ch.embedding <=> ",
        )
        .push_bind(v.literal.clone())
        .push(
            "::halfvec AS dist FROM document_chunks ch
             JOIN documents d ON d.id = ch.document_id
             JOIN embedding_state e ON e.document_id = d.id AND e.model = ",
        )
        .push_bind(crate::semantic::model::MODEL_ID)
        .push(" AND e.input_sha = d.embed_sha");
        push_filters(qb, f, None, None);
        qb.push(" ORDER BY ch.embedding <=> ")
            .push_bind(v.literal.clone())
            .push("::halfvec LIMIT ")
            .push_bind(VECTOR_CANDIDATES)
            .push(") c GROUP BY c.document_id) ");
    }
}

/// Correspondance plein texte : exacte, ou approchée (retenue par [`Search::resolve`]).
/// Les approchées sont testées d'abord : cela évite de lire leur `search_vector`.
fn push_text_match(qb: &mut QueryBuilder<'_, Postgres>, s: &Search) {
    qb.push("(");
    if !s.approx.is_empty() {
        qb.push("d.id = ANY(")
            .push_bind(s.approx.clone())
            .push(") OR ");
    }
    qb.push("d.search_vector @@ s.tsq)");
}

/// Pertinence plein texte : correspondances exactes d'abord (plus de 1), puis approchées.
fn push_text_rank(qb: &mut QueryBuilder<'_, Postgres>, s: &Search) {
    qb.push("(CASE");
    if !s.approx.is_empty() {
        // Position dans les identifiants triés, par dichotomie.
        qb.push(" WHEN d.id = ANY(")
            .push_bind(s.approx.clone())
            .push(") THEN (")
            .push_bind(s.scores.clone())
            .push("::real[])[width_bucket(d.id, ")
            .push_bind(s.approx.clone())
            .push("::uuid[])]");
    }
    qb.push(
        " WHEN d.search_vector @@ s.tsq THEN 1 + ts_rank_cd(d.search_vector, s.tsq, 32)
          ELSE 0 END)",
    );
}

fn push_filters(
    qb: &mut QueryBuilder<'_, Postgres>,
    f: &ListFilter,
    search: Option<&Search>,
    vector: Option<&QueryVector>,
) {
    qb.push(if f.trash {
        " WHERE d.deleted_at IS NOT NULL"
    } else {
        " WHERE d.deleted_at IS NULL"
    });
    if let Some(s) = f.status {
        qb.push(" AND d.status = ").push_bind(s);
    }
    if let Some(c) = f.category_id {
        qb.push(" AND d.category_id = ").push_bind(c);
    }
    if let Some(c) = f.correspondent_id {
        qb.push(" AND d.correspondent_id = ").push_bind(c);
    }
    if let Some(t) = f.tag_id {
        qb.push(
            " AND EXISTS (SELECT 1 FROM document_tags x WHERE x.document_id = d.id AND x.tag_id = ",
        )
        .push_bind(t)
        .push(")");
    }
    if let Some(fo) = f.folder_id {
        qb.push(" AND EXISTS (SELECT 1 FROM folder_documents x WHERE x.document_id = d.id AND x.folder_id = ")
            .push_bind(fo)
            .push(")");
    }
    let tags: Vec<Uuid> = f
        .tags
        .as_deref()
        .unwrap_or("")
        .split(',')
        .filter_map(|t| Uuid::parse_str(t.trim()).ok())
        .take(20)
        .collect();
    for t in tags {
        qb.push(
            " AND EXISTS (SELECT 1 FROM document_tags x WHERE x.document_id = d.id AND x.tag_id = ",
        )
        .push_bind(t)
        .push(")");
    }
    if let Some(v) = f.date_from {
        qb.push(" AND d.document_date >= ").push_bind(v);
    }
    if let Some(v) = f.date_to {
        qb.push(" AND d.document_date <= ").push_bind(v);
    }
    if let Some(v) = f.added_from {
        qb.push(" AND d.created_at >= ").push_bind(v).push("::date");
    }
    if let Some(v) = f.added_to {
        qb.push(" AND d.created_at < (")
            .push_bind(v)
            .push("::date + 1)");
    }
    if let (Some(field), Some(op)) = (f.field_id, f.field_op) {
        let value = f.field_value.as_deref().unwrap_or("").trim().to_owned();
        qb.push(" AND EXISTS (SELECT 1 FROM document_field_values x WHERE x.document_id = d.id AND x.field_id = ")
            .push_bind(field);
        let numeric = value.replace(',', ".").replace(['\'', ' '], "");
        let is_num = !numeric.is_empty() && numeric.parse::<f64>().is_ok();
        match op {
            FieldOp::Contains => {
                qb.push(" AND gedeon_unaccent(lower(x.value #>> '{}')) LIKE '%' || gedeon_unaccent(lower(")
                    .push_bind(value.replace('\\', "").replace(['%', '_'], ""))
                    .push(")) || '%'");
            }
            _ if is_num => {
                // Nombres et montants (stockés en texte ou en nombre JSON).
                let sql = match op {
                    FieldOp::Eq => " = ",
                    FieldOp::Gt => " > ",
                    FieldOp::Gte => " >= ",
                    FieldOp::Lt => " < ",
                    _ => " <= ",
                };
                // CASE : PostgreSQL ne garantit pas l'ordre d'évaluation d'un AND,
                // la conversion ne doit porter que sur des valeurs numériques.
                qb.push(" AND CASE WHEN (x.value #>> '{}') ~ '^-?[0-9]+(\\.[0-9]+)?$' THEN (x.value #>> '{}')::numeric END")
                    .push(sql)
                    .push_bind(numeric)
                    .push("::numeric");
            }
            _ => {
                // Dates (AAAA-MM-JJ), textes, choix et oui/non : comparaison textuelle.
                let sql = match op {
                    FieldOp::Eq => " = ",
                    FieldOp::Gt => " > ",
                    FieldOp::Gte => " >= ",
                    FieldOp::Lt => " < ",
                    _ => " <= ",
                };
                qb.push(" AND lower(x.value #>> '{}')")
                    .push(sql)
                    .push("lower(")
                    .push_bind(value)
                    .push(")");
            }
        }
        qb.push(")");
    }
    if f.doubtful {
        qb.push(" AND d.read_quality < ")
            .push_bind(crate::quality::DOUBTFUL_BELOW);
    }
    if f.missing_required {
        qb.push(
            " AND EXISTS (SELECT 1 FROM category_fields cf WHERE cf.category_id = d.category_id
               AND cf.required AND NOT EXISTS (SELECT 1 FROM document_field_values x
                   WHERE x.document_id = d.id AND x.field_id = cf.field_id))",
        );
    }
    if f.ai_failed {
        qb.push(" AND d.ai_error IS NOT NULL");
    }
    if let Some(v) = f.deadline_before {
        qb.push(
            " AND EXISTS (SELECT 1 FROM deadline_items x WHERE x.document_id = d.id
               AND x.done_at IS NULL AND x.effective_date <= ",
        )
        .push_bind(v)
        .push(")");
    }
    if let Some(s) = search {
        qb.push(" AND (");
        push_text_match(qb, s);
        if let Some(v) = vector {
            qb.push(" OR v.sim >= ").push_bind(v.min_similarity);
        }
        qb.push(")");
    }
}

pub async fn list(pool: &PgPool, f: &ListFilter) -> Result<Page> {
    list_with(pool, f, None).await
}

/// Extrait surligné. Barres obliques et chevrons sont remplacés pendant l'analyse par des
/// caractères à usage privé, puis rétablis : mots découpés comme dans l'index, et pas de
/// balise à analyser (coût quadratique sur des commentaires HTML répétés).
const SNIPPET: &str = "translate(ts_headline('gedeon_fr', gedeon_break_runs(translate( \
     left(d.content, 50000), '<>/\\', '\u{e000}\u{e001}\u{e002}\u{e003}')), s.hl, \
     'StartSel=\u{2063}, StopSel=\u{2064}, MaxFragments=2, MaxWords=18, MinWords=6, \
      FragmentDelimiter=\" … \"'), '\u{e000}\u{e001}\u{e002}\u{e003}', '<>/\\') AS snippet";

/// Liste ; avec `vector`, la recherche est hybride : les classements plein texte et
/// par le sens sont fusionnés (RRF), et les extraits restent ceux du plein texte.
pub async fn list_with(
    pool: &PgPool,
    f: &ListFilter,
    vector: Option<&QueryVector>,
) -> Result<Page> {
    let mut search = Search::from(f.q.as_deref());
    let mut tx = pool.begin().await?;
    let mut text_total = 0;
    if let Some(s) = &mut search {
        text_total = s.resolve(&mut tx, f).await?;
    }
    let search = search.as_ref();
    let vector = vector.filter(|_| search.is_some());
    if vector.is_some() {
        // Assez de candidats pour la limite de la sous-requête vectorielle (40 par
        // défaut) ; parcours itératif (pgvector 0.8) : l'index continue tant que les
        // filtres n'ont pas laissé assez de morceaux.
        sqlx::query("SET LOCAL hnsw.ef_search = 200")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL hnsw.iterative_scan = relaxed_order")
            .execute(&mut *tx)
            .await?;
    }
    let mut sort = f
        .sort
        .unwrap_or_else(|| Sort::default_for(f, search.is_some()));
    if sort == Sort::Relevance && search.is_none() {
        // Pertinence sans recherche : sans objet, ordre par défaut.
        sort = Sort::default_for(f, false);
    }
    let order = sort.order_by(" ORDER BY rank DESC, d.document_date DESC NULLS LAST, d.id");
    let limit = f.limit.unwrap_or(50).clamp(1, 500);
    let offset = f.offset.unwrap_or(0).max(0);

    let (total, items) = match (search, vector) {
        (Some(s), Some(v)) => {
            // Candidats : plein texte ou proches par le sens, filtres appliqués.
            let cand = |qb: &mut QueryBuilder<'_, Postgres>| {
                push_search_cte(qb, s, Some((v, f)));
                qb.push(", cand AS (SELECT d.id, ");
                push_text_match(qb, s);
                qb.push(" AS ft, ");
                push_text_rank(qb, s);
                qb.push(
                    " AS fr, v.sim FROM documents d CROSS JOIN s LEFT JOIN v ON v.document_id = d.id",
                );
                push_filters(qb, f, Some(s), Some(v));
                qb.push(") ");
            };
            let mut count = QueryBuilder::<Postgres>::new("");
            cand(&mut count);
            count.push("SELECT count(*) FROM cand");
            let total: i64 = count.build_query_scalar().fetch_one(&mut *tx).await?;

            let mut qb = QueryBuilder::<Postgres>::new("");
            cand(&mut qb);
            qb.push(", r AS (SELECT id, (CASE WHEN ft THEN 1.0 / (")
                .push_bind(RRF_K)
                .push(
                    " + row_number() OVER (PARTITION BY ft ORDER BY fr DESC, id)) ELSE 0 END
                     + CASE WHEN sim IS NOT NULL THEN 1.0 / (",
                )
                .push_bind(RRF_K)
                .push(
                    " + row_number() OVER (PARTITION BY sim IS NOT NULL ORDER BY sim DESC, id))
                       ELSE 0 END)::real AS score FROM cand) ",
                );
            qb.push(summary_columns!());
            qb.push(", r.score AS rank, ")
                .push(SNIPPET)
                .push(" FROM r JOIN documents d ON d.id = r.id CROSS JOIN s")
                .push(order)
                .push(" LIMIT ")
                .push_bind(limit)
                .push(" OFFSET ")
                .push_bind(offset);
            let items = qb.build_query_as::<Summary>().fetch_all(&mut *tx).await?;
            (total, items)
        }
        _ => {
            let total = if search.is_some() {
                text_total
            } else {
                let mut count = QueryBuilder::<Postgres>::new("SELECT count(*) FROM documents d");
                push_filters(&mut count, f, None, None);
                count.build_query_scalar().fetch_one(&mut *tx).await?
            };

            let mut qb = QueryBuilder::<Postgres>::new("");
            if let Some(s) = search {
                push_search_cte(&mut qb, s, None);
                qb.push(summary_columns!());
                qb.push(", ");
                push_text_rank(&mut qb, s);
                qb.push("::real AS rank, ")
                    .push(SNIPPET)
                    .push(" FROM documents d, s");
            } else {
                qb.push(SUMMARY_SELECT);
            }
            push_filters(&mut qb, f, search, None);
            qb.push(order)
                .push(" LIMIT ")
                .push_bind(limit)
                .push(" OFFSET ")
                .push_bind(offset);
            let items = qb.build_query_as::<Summary>().fetch_all(&mut *tx).await?;
            (total, items)
        }
    };
    tx.commit().await?;
    Ok(Page {
        total,
        items,
        semantic: None,
    })
}

/// Second temps de la recherche (issue #101) : documents proches par le sens que le
/// plein texte ne trouve pas, filtres appliqués, les plus proches d'abord (ou selon le
/// tri demandé). Ils s'ajoutent à la suite des résultats du plein texte.
pub async fn list_meaning(pool: &PgPool, f: &ListFilter, v: &QueryVector) -> Result<Page> {
    let Some(mut s) = Search::from(f.q.as_deref()) else {
        return Ok(Page {
            total: 0,
            items: Vec::new(),
            semantic: None,
        });
    };
    let mut tx = pool.begin().await?;
    // Mêmes correspondances du plein texte qu'au premier temps.
    s.resolve(&mut tx, f).await?;
    sqlx::query("SET LOCAL hnsw.ef_search = 200")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL hnsw.iterative_scan = relaxed_order")
        .execute(&mut *tx)
        .await?;
    // Documents trouvés par le sens seulement : filtres de la liste, sans la condition
    // de recherche (ajoutée à la main : proche, et pas trouvé par le plein texte).
    let from = |qb: &mut QueryBuilder<'_, Postgres>| {
        qb.push(" FROM documents d CROSS JOIN s JOIN v ON v.document_id = d.id");
        push_filters(qb, f, None, None);
        qb.push(" AND v.sim >= ")
            .push_bind(v.min_similarity)
            .push(" AND NOT ");
        push_text_match(qb, &s);
    };
    let mut count = QueryBuilder::<Postgres>::new("");
    push_search_cte(&mut count, &s, Some((v, f)));
    count.push("SELECT count(*)");
    from(&mut count);
    let total: i64 = count.build_query_scalar().fetch_one(&mut *tx).await?;

    let order = f
        .sort
        .unwrap_or(Sort::Relevance)
        .order_by(" ORDER BY v.sim DESC, d.id");
    let mut qb = QueryBuilder::<Postgres>::new("");
    push_search_cte(&mut qb, &s, Some((v, f)));
    qb.push(summary_columns!()).push(", v.sim AS rank");
    from(&mut qb);
    qb.push(order)
        .push(" LIMIT ")
        .push_bind(f.limit.unwrap_or(50).clamp(1, 500))
        .push(" OFFSET ")
        .push_bind(f.offset.unwrap_or(0).max(0));
    let items = qb.build_query_as::<Summary>().fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(Page {
        total,
        items,
        semantic: Some(true),
    })
}

// --- Dépôt -----------------------------------------------------------------------

/// Fichier reçu, en attente d'intégration.
pub struct Incoming {
    pub original_name: String,
    pub staged: StagedFile,
    /// Fichier déjà enregistré dans Gedeon (copie) : type repris, sans nouveau contrôle.
    kind: Option<Kind>,
    /// Texte déjà extrait ou importé, et pages relues par l'IA, à reporter sur la copie.
    text: String,
    reread: Value,
    /// Fichier enregistré dont celui-ci est la copie.
    from: Option<Uuid>,
}

/// Type d'un fichier enregistré.
#[derive(Debug)]
struct Kind {
    mime: String,
    ext: String,
    charset: Option<String>,
}

impl Incoming {
    /// Fichier nouveau : son type sera contrôlé.
    pub fn new(original_name: impl Into<String>, staged: StagedFile) -> Self {
        Self {
            original_name: original_name.into(),
            staged,
            kind: None,
            text: String::new(),
            reread: serde_json::json!({}),
            from: None,
        }
    }

    /// Pages déjà relues par l'IA, par numéro de page.
    pub fn with_reread(mut self, reread: Value) -> Self {
        self.reread = reread;
        self
    }

    /// Copie d'un fichier d'un document, avec son texte et ses pages relues (issue #157).
    pub async fn copy_of(
        pool: &PgPool,
        storage: &Storage,
        storage_path: &str,
        file: &DocumentFile,
    ) -> Result<Self> {
        let path = storage.file_path(storage_path, &file.stored_name)?;
        let (text, reread): (String, Value) =
            sqlx::query_as("SELECT text_content, reread FROM document_files WHERE id = $1")
                .bind(file.id)
                .fetch_optional(pool)
                .await?
                .ok_or(Error::NotFound)?;
        let staged = storage.stage_copy(&path).await?;
        if staged.sha256.as_slice() != file.sha256.as_slice() {
            staged.discard().await;
            return Err(altered(&file.original_name));
        }
        Ok(Self {
            original_name: file.original_name.clone(),
            staged,
            kind: Some(Kind {
                mime: file.mime_type.clone(),
                ext: file
                    .stored_name
                    .rsplit_once('.')
                    .map_or("bin", |(_, e)| e)
                    .to_owned(),
                charset: file.charset.clone(),
            }),
            text,
            reread,
            from: Some(file.id),
        })
    }
}

/// Fichier dont le contenu ne correspond plus à l'empreinte enregistrée : le copier lui en
/// donnerait une nouvelle, et l'altération ne se verrait plus (issue #215).
pub(crate) fn altered(name: &str) -> Error {
    Error::Conflict(format!(
        "« {name} » a été modifié ou abîmé sur le disque (empreinte différente) : rien n'a été          changé. Reprenez ce fichier dans une sauvegarde"
    ))
}

#[derive(Debug, Serialize)]
pub struct Duplicate {
    pub name: String,
    pub document_id: Uuid,
    pub title: String,
    pub in_trash: bool,
}

#[derive(Debug, Serialize)]
pub struct Rejected {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Ingested {
    pub document: Option<Detail>,
    pub duplicates: Vec<Duplicate>,
    pub rejected: Vec<Rejected>,
}

pub struct IngestOptions<'a> {
    pub title: Option<&'a str>,
    pub source: &'a str,
    pub created_by: Option<Uuid>,
    /// Accepte un fichier déjà présent dans un autre document.
    pub allow_duplicates: bool,
    /// Priorité du traitement (OCR…) dans la file de tâches.
    pub priority: i16,
    /// Origine du titre donné ; `None` : `user` si un titre est donné, sinon `file`
    /// (titre tiré du nom du premier fichier).
    pub title_source: Option<crate::titles::Source>,
    /// What an automatic source adds to the document.
    pub arrival: Option<Arrival<'a>>,
}

/// Tags and notes given by an automatic source. They are saved in the same transaction as the
/// document: after an error, a retry would find a duplicate and could not add them (issue #203).
pub struct Arrival<'a> {
    pub source_name: &'a str,
    pub tag_ids: &'a [Uuid],
    pub notes: &'a str,
}

impl Arrival<'_> {
    async fn save(&self, tx: &mut sqlx::Transaction<'_, Postgres>, id: Uuid) -> Result<()> {
        use crate::candidates::{self, Key, New, Source, Val};
        if !self.notes.is_empty() {
            sqlx::query("UPDATE documents SET notes = $2 WHERE id = $1")
                .bind(id)
                .bind(self.notes)
                .execute(&mut **tx)
                .await?;
        }
        // A tag deleted since the source was read is left out.
        let tags: Vec<Uuid> = sqlx::query_scalar(
            "INSERT INTO document_tags (document_id, tag_id)
             SELECT $1, id FROM tags WHERE id = ANY($2) RETURNING tag_id",
        )
        .bind(id)
        .bind(self.tag_ids)
        .fetch_all(&mut **tx)
        .await?;
        if tags.is_empty() {
            return Ok(());
        }
        // Candidates (F-06, F-64), with the confidence set for arrivals.
        let arrival = candidates::pct(candidates::settings(&mut **tx).await?.conf_arrival);
        let new: Vec<_> = tags
            .into_iter()
            .map(|t| {
                New::new(
                    Key::Tag(t),
                    Val::Tag(true),
                    Source::Import,
                    "arrival",
                    arrival,
                )
                .because(format!("source « {} »", self.source_name))
            })
            .collect();
        candidates::add(tx, id, &new).await
    }
}

struct Accepted {
    original_name: String,
    staged: StagedFile,
    kind: Kind,
    text: String,
    reread: Value,
}

/// Contrôle type et doublons ; retourne les fichiers acceptés.
async fn screen(
    pool: &PgPool,
    files: Vec<Incoming>,
    allow_duplicates: bool,
    out: &mut Ingested,
) -> Result<Vec<Accepted>> {
    let mut accepted = Vec::new();
    let mut seen: Vec<[u8; 32]> = Vec::new();
    for f in files {
        // Copie d'un fichier déjà enregistré : acceptée telle quelle. Un nouveau contrôle
        // pourrait la refuser, et la fusion perdrait le fichier (issue #142).
        if let Some(kind) = f.kind {
            accepted.push(Accepted {
                original_name: f.original_name,
                staged: f.staged,
                kind,
                text: f.text,
                reread: f.reread,
            });
            continue;
        }
        let Some((mime, ext)) =
            storage::detect_mime(&f.staged.head, f.staged.text, &f.original_name)
        else {
            out.rejected.push(Rejected {
                name: f.original_name,
                reason: "type de fichier non pris en charge (PDF, images, texte, DOCX, ODT)".into(),
            });
            f.staged.discard().await;
            continue;
        };
        if f.staged.size == 0 {
            out.rejected.push(Rejected {
                name: f.original_name,
                reason: "fichier vide".into(),
            });
            f.staged.discard().await;
            continue;
        }
        if let Err(reason) = storage::check_type_size(mime, f.staged.size) {
            out.rejected.push(Rejected {
                name: f.original_name,
                reason,
            });
            f.staged.discard().await;
            continue;
        }
        if !allow_duplicates {
            let existing: Option<(Uuid, String, Option<DateTime<Utc>>)> = sqlx::query_as(
                "SELECT d.id, d.title, d.deleted_at FROM document_files f
                 JOIN documents d ON d.id = f.document_id WHERE f.sha256 = $1
                 ORDER BY d.deleted_at NULLS FIRST LIMIT 1",
            )
            .bind(f.staged.sha256.as_slice())
            .fetch_optional(pool)
            .await?;
            if let Some((document_id, title, deleted)) = existing {
                out.duplicates.push(Duplicate {
                    name: f.original_name,
                    document_id,
                    title,
                    in_trash: deleted.is_some(),
                });
                f.staged.discard().await;
                continue;
            }
            if seen.contains(&f.staged.sha256) {
                out.rejected.push(Rejected {
                    name: f.original_name,
                    reason: "fichier identique à un autre fichier du même envoi".into(),
                });
                f.staged.discard().await;
                continue;
            }
            seen.push(f.staged.sha256);
        }
        // Encodage à enregistrer : fichiers texte seulement.
        let charset = (mime == "text/plain")
            .then_some(f.staged.text)
            .flatten()
            .map(|c| crate::plaintext::Charset::name(c).to_owned());
        accepted.push(Accepted {
            original_name: f.original_name,
            staged: f.staged,
            kind: Kind {
                mime: mime.to_owned(),
                ext: ext.to_owned(),
                charset,
            },
            text: f.text,
            reread: f.reread,
        });
    }
    Ok(accepted)
}

/// Place les fichiers sur disque puis les enregistre en base. Retourne leurs identifiants.
async fn attach(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    storage: &Storage,
    document_id: Uuid,
    rel_dir: &str,
    first_position: usize,
    files: Vec<Accepted>,
    placed: &mut Vec<String>,
) -> Result<Vec<Uuid>> {
    let mut ids = Vec::with_capacity(files.len());
    for (i, f) in files.into_iter().enumerate() {
        let position = first_position + i;
        let stored = storage::stored_name(position, &f.original_name, &f.kind.ext);
        let size = i64::try_from(f.staged.size).unwrap_or(i64::MAX);
        let sha = f.staged.sha256;
        let stored = storage.commit(f.staged, rel_dir, &stored).await?;
        placed.push(stored.clone());
        let id = Uuid::now_v7();
        ids.push(id);
        sqlx::query(
            "INSERT INTO document_files (id, document_id, position, original_name, stored_name,
                                         mime_type, size, sha256, charset, text_content, reread)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id)
        .bind(document_id)
        .bind(i32::try_from(position).unwrap_or(i32::MAX))
        .bind(f.original_name.chars().take(255).collect::<String>())
        .bind(&stored)
        .bind(&f.kind.mime)
        .bind(size)
        .bind(sha.as_slice())
        .bind(&f.kind.charset)
        .bind(&f.text)
        .bind(&f.reread)
        .execute(&mut **tx)
        .await?;
    }
    Ok(ids)
}

/// Crée un document à partir d'un ou plusieurs fichiers.
pub async fn ingest(
    pool: &PgPool,
    storage: &Storage,
    files: Vec<Incoming>,
    opts: IngestOptions<'_>,
) -> Result<Ingested> {
    ingest_with_companions(pool, storage, files, Vec::new(), opts).await
}

/// Comme [`ingest`], avec des fichiers d'accompagnement (texte d'un e-mail…)
/// ajoutés après les fichiers principaux. Ils ne sont jamais refusés comme
/// doublons et ne créent pas de document à eux seuls : si aucun fichier principal
/// n'est accepté, ils sont abandonnés.
pub async fn ingest_with_companions(
    pool: &PgPool,
    storage: &Storage,
    files: Vec<Incoming>,
    companions: Vec<Incoming>,
    opts: IngestOptions<'_>,
) -> Result<Ingested> {
    let mut out = Ingested::default();
    let mut accepted = screen(pool, files, opts.allow_duplicates, &mut out).await?;
    if accepted.is_empty() {
        for c in companions {
            c.staged.discard().await;
        }
        return Ok(out);
    }
    accepted.extend(screen(pool, companions, true, &mut out).await?);
    let id = Uuid::now_v7();
    let now = Utc::now();
    let rel_dir = Storage::document_rel_dir(id, now);
    let given: Option<String> = opts
        .title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| t.chars().take(300).collect());
    let title_source = opts.title_source.unwrap_or(if given.is_some() {
        crate::titles::Source::User
    } else {
        crate::titles::Source::File
    });
    let title = given.unwrap_or_else(|| crate::titles::default_title(&accepted[0].original_name));

    let created = async {
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO documents (id, title, storage_path, source, created_by, created_at,
                                    updated_at, title_source)
             VALUES ($1, $2, $3, $4, $5, $6, $6, $7)",
        )
        .bind(id)
        .bind(&title)
        .bind(&rel_dir)
        .bind(opts.source)
        .bind(opts.created_by)
        .bind(now)
        .bind(title_source.as_str())
        .execute(&mut *tx)
        .await?;
        if let Some(arrival) = &opts.arrival {
            arrival.save(&mut tx, id).await?;
        }
        attach(&mut tx, storage, id, &rel_dir, 0, accepted, &mut Vec::new()).await?;
        jobs::enqueue(&mut *tx, jobs::PROCESS_DOCUMENT, id, opts.priority).await?;
        tx.commit().await?;
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = created {
        discard_failed_creation(pool, storage, id, &rel_dir).await?;
        return Err(e);
    }
    sync_metadata(pool, storage, id).await?;
    out.document = Some(get(pool, id).await?);
    Ok(out)
}

/// Deletes the folder of a document whose creation failed, so that no file is orphaned (#182).
/// It is kept if the database knows the document (the answer to the commit was lost) or does not
/// answer.
pub async fn discard_failed_creation(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    rel_dir: &str,
) -> Result<()> {
    let known = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM documents WHERE id = $1)")
        .bind(id)
        .fetch_one(pool)
        .await;
    if matches!(known, Ok(false)) {
        storage.remove_document_dir(rel_dir).await?;
    } else {
        tracing::warn!(document = %id, "fichiers d'un dépôt en échec laissés sur le disque");
    }
    Ok(())
}

/// Ajoute des fichiers à un document existant.
pub async fn add_files(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    files: Vec<Incoming>,
    allow_duplicates: bool,
) -> Result<Ingested> {
    let mut out = Ingested::default();
    let doc = get(pool, id).await?;
    if doc.summary.deleted_at.is_some() {
        for f in files {
            f.staged.discard().await;
        }
        return Err(Error::Validation(
            "le document est dans la corbeille".into(),
        ));
    }
    let accepted = screen(pool, files, allow_duplicates, &mut out).await?;
    if !accepted.is_empty() {
        let mut placed = Vec::new();
        if let Err(e) = append(pool, storage, &doc, accepted, &mut placed).await {
            discard_placed(pool, storage, id, &doc.storage_path, &placed).await;
            return Err(e);
        }
        sync_metadata(pool, storage, id).await?;
    }
    out.document = Some(get(pool, id).await?);
    Ok(out)
}

/// Ajoute les fichiers à la suite de ceux du document. Celui-ci est verrouillé avant le
/// choix des positions et des noms : deux ajouts simultanés se suivent (issue #212).
async fn append(
    pool: &PgPool,
    storage: &Storage,
    doc: &Detail,
    files: Vec<Accepted>,
    placed: &mut Vec<String>,
) -> Result<()> {
    let id = doc.summary.id;
    let mut tx = pool.begin().await?;
    Locked::read(&mut tx, id).await?;
    append_locked(&mut tx, storage, id, &doc.storage_path, files, placed).await?;
    tx.commit().await?;
    Ok(())
}

/// Ajoute les fichiers à un document déjà verrouillé et demande son traitement.
/// Retourne leurs identifiants.
async fn append_locked(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    storage: &Storage,
    id: Uuid,
    rel_dir: &str,
    files: Vec<Accepted>,
    placed: &mut Vec<String>,
) -> Result<Vec<Uuid>> {
    let next: i32 = sqlx::query_scalar(
        "SELECT coalesce(max(position) + 1, 0) FROM document_files WHERE document_id = $1",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let first = usize::try_from(next).unwrap_or(0);
    let ids = attach(tx, storage, id, rel_dir, first, files, placed).await?;
    sqlx::query("UPDATE documents SET updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    jobs::enqueue(
        &mut **tx,
        jobs::PROCESS_DOCUMENT,
        id,
        jobs::PRIORITY_INTERACTIVE,
    )
    .await?;
    Ok(ids)
}

/// Ajoute à `target` les copies des fichiers de `source`, tous deux verrouillés. Refusé si
/// les fichiers de `source` ne sont plus ceux qui ont été copiés : il va être supprimé, un
/// fichier ajouté entre-temps serait perdu (issue #211). Retourne chaque fichier copié et sa
/// copie.
pub(crate) async fn append_copies(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    storage: &Storage,
    (target, rel_dir): (Uuid, &str),
    (source, title): (Uuid, &str),
    copies: Vec<Incoming>,
    placed: &mut Vec<String>,
) -> Result<Vec<(Uuid, Uuid)>> {
    // Verrouillés aussi : une relecture appliquée au même moment attend.
    let now: Vec<(Uuid, String, Value)> = sqlx::query_as(
        "SELECT id, text_content, reread FROM document_files WHERE document_id = $1
         ORDER BY position FOR UPDATE",
    )
    .bind(source)
    .fetch_all(&mut **tx)
    .await?;
    let same =
        now.len() == copies.len() && now.iter().zip(&copies).all(|(f, c)| c.from == Some(f.0));
    if !same {
        return Err(Error::Conflict(format!(
            "les fichiers de « {title} » ont changé pendant la fusion : rien n'a été modifié, \
             recommencez"
        )));
    }
    let old: Vec<Uuid> = now.iter().map(|f| f.0).collect();
    let files = copies
        .into_iter()
        .zip(now)
        .filter_map(|(c, (_, text, reread))| {
            Some(Accepted {
                original_name: c.original_name,
                staged: c.staged,
                kind: c.kind?,
                text,
                reread,
            })
        })
        .collect();
    let new = append_locked(tx, storage, target, rel_dir, files, placed).await?;
    // Nombre de pages repris sans attendre le traitement : les pages des relectures sont
    // numérotées d'après lui.
    sqlx::query(
        "UPDATE document_files n SET page_count = o.page_count
         FROM unnest($1::uuid[], $2::uuid[]) AS c (old, new)
         JOIN document_files o ON o.id = c.old
         WHERE n.id = c.new",
    )
    .bind(&old)
    .bind(&new)
    .execute(&mut **tx)
    .await?;
    Ok(old.into_iter().zip(new).collect())
}

/// Retire du disque des fichiers placés par une opération annulée. Ceux que la base
/// connaît sont gardés (validation dont la réponse s'est perdue) ; sans réponse de la
/// base, tous le sont.
pub(crate) async fn discard_placed(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    rel_dir: &str,
    placed: &[String],
) {
    let known: std::result::Result<Vec<String>, _> =
        sqlx::query_scalar("SELECT stored_name FROM document_files WHERE document_id = $1")
            .bind(id)
            .fetch_all(pool)
            .await;
    let Ok(known) = known else {
        tracing::warn!(document = %id, "fichiers d'une opération annulée laissés sur le disque");
        return;
    };
    for name in placed.iter().filter(|n| !known.contains(n)) {
        if let Err(e) = storage.remove_file(rel_dir, name).await {
            tracing::warn!(document = %id, fichier = %name, erreur = %e, "fichier non retiré");
        }
    }
}

/// Retire un fichier d'un document (au moins un fichier doit rester).
pub async fn remove_file(pool: &PgPool, storage: &Storage, id: Uuid, file_id: Uuid) -> Result<()> {
    let doc = get(pool, id).await?;
    let file = doc
        .files
        .iter()
        .find(|f| f.id == file_id)
        .ok_or(Error::NotFound)?;
    let last_file = || {
        Error::Validation(
            "un document doit garder au moins un fichier ; supprimez plutôt le document".into(),
        )
    };
    if doc.files.len() == 1 {
        return Err(last_file());
    }
    // Verrou sur le document : deux retraits simultanés ne doivent pas le vider.
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT 1 FROM documents WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let deleted = sqlx::query(
        "DELETE FROM document_files WHERE id = $1 AND document_id = $2
           AND EXISTS (SELECT 1 FROM document_files o WHERE o.document_id = $2 AND o.id <> $1)",
    )
    .bind(file_id)
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if deleted == 0 {
        return Err(last_file());
    }
    sqlx::query("UPDATE documents SET updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    storage
        .remove_file(&doc.storage_path, &file.stored_name)
        .await?;
    if let Some(ocr) = &file.ocr_name {
        storage.remove_file(&doc.storage_path, ocr).await?;
    }
    storage.remove_thumbnail(file_id).await;
    // Le contenu et les suggestions dépendent des fichiers : nouveau calcul.
    jobs::enqueue(pool, jobs::PROCESS_DOCUMENT, id, jobs::PRIORITY_INTERACTIVE).await?;
    sync_metadata(pool, storage, id).await
}

/// Fichier d'un document et son chemin sur disque.
pub async fn file(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    file_id: Uuid,
) -> Result<(DocumentFile, PathBuf)> {
    let (f, rel) = file_row(pool, id, file_id).await?;
    let path = storage.file_path(&rel, &f.stored_name)?;
    Ok((f, path))
}

/// Version OCR d'un fichier (PDF cherchable rangé à côté de l'original). Le nom lu
/// en base est validé par `Storage::file_path`, comme celui de l'original.
pub async fn ocr_file(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    file_id: Uuid,
) -> Result<(DocumentFile, PathBuf)> {
    let (f, rel) = file_row(pool, id, file_id).await?;
    let ocr = f.ocr_name.as_deref().ok_or(Error::NotFound)?;
    let path = storage.file_path(&rel, ocr)?;
    Ok((f, path))
}

/// Ligne d'un fichier et dossier de stockage de son document.
async fn file_row(pool: &PgPool, id: Uuid, file_id: Uuid) -> Result<(DocumentFile, String)> {
    let f = sqlx::query_as::<_, DocumentFile>(
        "SELECT * FROM document_files WHERE id = $1 AND document_id = $2",
    )
    .bind(file_id)
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(Error::NotFound)?;
    let rel: String = sqlx::query_scalar("SELECT storage_path FROM documents WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await?;
    Ok((f, rel))
}

// --- Modification ----------------------------------------------------------------

fn deserialize_some<'de, D, T>(d: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

/// Modification partielle. Pour les champs facultatifs, `null` efface la valeur
/// et l'absence la laisse inchangée. Les valeurs de classement saisies ou choisies
/// deviennent finales (candidats humains à 100 %, F-64) ; seules celles qui diffèrent
/// de la valeur retenue sont enregistrées.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Update {
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub category_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub correspondent_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub document_date: Option<Option<NaiveDate>>,
    pub notes: Option<String>,
    /// Valeurs des champs personnalisés ; `null` efface. Les champs absents sont inchangés.
    pub fields: Option<HashMap<Uuid, Value>>,
    /// Remplace l'ensemble des étiquettes.
    pub tag_ids: Option<Vec<Uuid>>,
    /// Étiquettes à ajouter ou à retirer, sans toucher aux autres.
    #[serde(default)]
    pub add_tag_ids: Vec<Uuid>,
    #[serde(default)]
    pub remove_tag_ids: Vec<Uuid>,
}

/// Valeurs d'un document lues sous verrou : jusqu'à la fin de la transaction, aucune
/// autre modification ne peut s'intercaler (issue #167).
#[derive(sqlx::FromRow)]
pub(crate) struct Locked {
    pub title: String,
    title_source: String,
    pub notes: String,
    status: Status,
    deleted_at: Option<DateTime<Utc>>,
    category_id: Option<Uuid>,
    correspondent_id: Option<Uuid>,
    document_date: Option<NaiveDate>,
    #[sqlx(skip)]
    pub tag_ids: Vec<Uuid>,
    #[sqlx(skip)]
    fields: Vec<(Uuid, Value)>,
}

impl Locked {
    pub async fn read(db: &mut sqlx::PgConnection, id: Uuid) -> Result<Self> {
        let mut d = sqlx::query_as::<_, Self>(
            "SELECT title, title_source, notes, status, deleted_at, category_id,
                    correspondent_id, document_date
             FROM documents WHERE id = $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(Error::NotFound)?;
        if d.deleted_at.is_some() {
            return Err(Error::Validation(
                "le document est dans la corbeille".into(),
            ));
        }
        // Requêtes distinctes, après l'obtention du verrou : elles voient ce qu'a
        // enregistré la modification attendue.
        d.tag_ids = sqlx::query_scalar("SELECT tag_id FROM document_tags WHERE document_id = $1")
            .bind(id)
            .fetch_all(&mut *db)
            .await?;
        d.fields = sqlx::query_as(
            "SELECT field_id, value FROM document_field_values WHERE document_id = $1",
        )
        .bind(id)
        .fetch_all(&mut *db)
        .await?;
        Ok(d)
    }
}

/// Values shown by the document page when the user confirms them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Displayed {
    pub category_id: Option<Uuid>,
    pub correspondent_id: Option<Uuid>,
    pub document_date: Option<NaiveDate>,
    pub tag_ids: Vec<Uuid>,
    pub fields: HashMap<Uuid, Value>,
}

impl Displayed {
    fn matches(&self, d: &Locked) -> bool {
        // The browser writes 5.0 as 5: same number, but two different JSON values.
        let same = |a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => a == b,
        };
        let shown: HashMap<_, _> = self.fields.iter().filter(|(_, v)| !v.is_null()).collect();
        let stored: HashMap<_, _> = d
            .fields
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(f, v)| (f, v))
            .collect();
        self.category_id == d.category_id
            && self.correspondent_id == d.correspondent_id
            && self.document_date == d.document_date
            && self.tag_ids.iter().collect::<HashSet<_>>() == d.tag_ids.iter().collect()
            && shown.len() == stored.len()
            && shown
                .iter()
                .all(|(f, v)| stored.get(*f).is_some_and(|s| same(v, s)))
    }
}

fn not_in_trash(d: &Detail) -> Result<()> {
    if d.summary.deleted_at.is_some() {
        return Err(Error::Validation(
            "le document est dans la corbeille".into(),
        ));
    }
    Ok(())
}

fn fk_error(e: Error) -> Error {
    match e {
        Error::Database(sqlx::Error::Database(d)) if d.is_foreign_key_violation() => {
            Error::Validation("catégorie, correspondant ou étiquette inconnu".into())
        }
        e => e,
    }
}

/// Most tags in one list of a request: the lists are compared with one another.
pub const MAX_TAGS: usize = 500;

/// Refuses lists of tags that are too long.
pub fn check_tag_count(lists: &[&[Uuid]]) -> Result<()> {
    if lists.iter().any(|l| l.len() > MAX_TAGS) {
        return Err(Error::Validation(format!("{MAX_TAGS} étiquettes au plus")));
    }
    Ok(())
}

pub async fn update(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    upd: Update,
    actor: &crate::audit::Actor,
) -> Result<Detail> {
    use crate::candidates::{self, Key, Val};
    check_tag_count(&[
        upd.tag_ids.as_deref().unwrap_or_default(),
        &upd.add_tag_ids,
        &upd.remove_tag_ids,
    ])?;
    let new_title = match &upd.title {
        Some(t) => {
            let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
            if t.is_empty() || t.chars().count() > 300 {
                return Err(Error::Validation("titre : 1 à 300 caractères".into()));
            }
            Some(t)
        }
        None => None,
    };
    let all_fields: HashMap<Uuid, Field> = match &upd.fields {
        Some(_) => catalog::list_fields(pool)
            .await?
            .into_iter()
            .map(|f| (f.id, f))
            .collect(),
        None => HashMap::new(),
    };
    let mut tx = pool.begin().await?;
    let current = Locked::read(&mut tx, id).await?;
    let title = new_title.unwrap_or_else(|| current.title.clone());
    // Titre modifié par un humain : il n'est plus remplacé par le modèle (issue #91).
    let title_source = if title == current.title {
        current.title_source.clone()
    } else {
        crate::titles::Source::User.as_str().to_owned()
    };
    let notes = upd.notes.clone().unwrap_or_else(|| current.notes.clone());

    // Valeurs modifiées : candidats humains.
    let mut human: Vec<(Key, Val)> = Vec::new();
    if let Some(c) = upd.category_id
        && c != current.category_id
    {
        human.push((Key::Category, c.map_or(Val::None, Val::Id)));
    }
    if let Some(c) = upd.correspondent_id
        && c != current.correspondent_id
    {
        human.push((Key::Correspondent, c.map_or(Val::None, Val::Id)));
    }
    if let Some(d) = upd.document_date
        && d != current.document_date
    {
        human.push((Key::Date, d.map_or(Val::None, Val::Date)));
    }
    if let Some(new_values) = &upd.fields {
        let values: HashMap<Uuid, &Value> = current.fields.iter().map(|(f, v)| (*f, v)).collect();
        for (field_id, raw) in new_values {
            let field = all_fields
                .get(field_id)
                .ok_or_else(|| Error::Validation("champ personnalisé inconnu".into()))?;
            // Choix de liste inchangé : gardé, même renommé ou retiré depuis (issue #197).
            if field.kind == catalog::FieldKind::Select
                && values.get(field_id).copied() == Some(raw)
            {
                continue;
            }
            let v = catalog::validate_value(field, raw)?;
            if values.get(field_id).copied() != Some(&v)
                && !(v.is_null() && !values.contains_key(field_id))
            {
                human.push((
                    Key::Custom(*field_id),
                    if v.is_null() { Val::None } else { Val::Json(v) },
                ));
            }
        }
    }
    if let Some(tags) = &upd.tag_ids {
        for t in tags {
            if !current.tag_ids.contains(t) {
                human.push((Key::Tag(*t), Val::Tag(true)));
            }
        }
        for t in &current.tag_ids {
            if !tags.contains(t) {
                human.push((Key::Tag(*t), Val::Tag(false)));
            }
        }
    }

    for t in &upd.add_tag_ids {
        let known = current.tag_ids.contains(t) || human.iter().any(|(k, _)| *k == Key::Tag(*t));
        if !known && !upd.remove_tag_ids.contains(t) {
            human.push((Key::Tag(*t), Val::Tag(true)));
        }
    }
    for t in &upd.remove_tag_ids {
        human.retain(|(k, _)| *k != Key::Tag(*t));
        if current.tag_ids.contains(t) {
            human.push((Key::Tag(*t), Val::Tag(false)));
        }
    }

    let confirmed = current.status == Status::Confirmed;
    sqlx::query(
        "UPDATE documents SET title = $2, notes = $3, title_source = $4, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&title)
    .bind(&notes)
    .bind(&title_source)
    .execute(&mut *tx)
    .await?;
    candidates::add_human(&mut tx, id, &human, actor.user_id, "")
        .await
        .map_err(fk_error)?;
    if confirmed {
        // Document confirmé : exclu de tout recalcul, les valeurs saisies sont
        // écrites telles quelles.
        write_human(&mut tx, id, &human).await.map_err(fk_error)?;
    }
    tx.commit().await?;
    if confirmed {
        // Valeurs corrigées : titre recalculé s'il vient du modèle ou du fichier.
        crate::titles::refresh(pool, id, actor, false).await?;
        sync_metadata(pool, storage, id).await?;
    } else {
        candidates::recompute(pool, storage, id).await?;
    }
    get(pool, id).await
}

/// Écrit des valeurs humaines dans les colonnes d'un document confirmé.
async fn write_human(
    tx: &mut sqlx::PgConnection,
    id: Uuid,
    values: &[(crate::candidates::Key, crate::candidates::Val)],
) -> Result<()> {
    use crate::candidates::{Key, Val};
    for (key, value) in values {
        let id_of = |v: &Val| match v {
            Val::Id(u) => Some(*u),
            _ => None,
        };
        match key {
            Key::Category => {
                sqlx::query("UPDATE documents SET category_id = $2 WHERE id = $1")
                    .bind(id)
                    .bind(id_of(value))
                    .execute(&mut *tx)
                    .await?;
            }
            Key::Correspondent => {
                sqlx::query("UPDATE documents SET correspondent_id = $2 WHERE id = $1")
                    .bind(id)
                    .bind(id_of(value))
                    .execute(&mut *tx)
                    .await?;
            }
            Key::Date => {
                let d = match value {
                    Val::Date(d) => Some(*d),
                    _ => None,
                };
                sqlx::query("UPDATE documents SET document_date = $2 WHERE id = $1")
                    .bind(id)
                    .bind(d)
                    .execute(&mut *tx)
                    .await?;
            }
            Key::Tag(t) => {
                if matches!(value, Val::Tag(true)) {
                    sqlx::query("INSERT INTO document_tags (document_id, tag_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                        .bind(id)
                        .bind(t)
                        .execute(&mut *tx)
                        .await?;
                } else {
                    sqlx::query("DELETE FROM document_tags WHERE document_id = $1 AND tag_id = $2")
                        .bind(id)
                        .bind(t)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            Key::Custom(f) => match value {
                Val::Json(v) if !v.is_null() => {
                    sqlx::query(
                        "INSERT INTO document_field_values (document_id, field_id, value) VALUES ($1, $2, $3)
                         ON CONFLICT (document_id, field_id) DO UPDATE SET value = EXCLUDED.value",
                    )
                    .bind(id)
                    .bind(f)
                    .bind(v)
                    .execute(&mut *tx)
                    .await?;
                }
                _ => {
                    sqlx::query("DELETE FROM document_field_values WHERE document_id = $1 AND field_id = $2")
                        .bind(id)
                        .bind(f)
                        .execute(&mut *tx)
                        .await?;
                }
            },
        }
    }
    Ok(())
}

/// Champs obligatoires manquants pour confirmer : catégorie, puis champs
/// obligatoires de la catégorie.
async fn check_confirmable(db: &mut sqlx::PgConnection, d: &Locked) -> Result<()> {
    let Some(category) = d.category_id else {
        return Err(Error::Validation(
            "un document confirmé doit avoir une catégorie".into(),
        ));
    };
    let present: Vec<Uuid> = d.fields.iter().map(|(f, _)| *f).collect();
    let missing: Vec<String> = sqlx::query_scalar(
        "SELECT f.name FROM category_fields cf JOIN custom_fields f ON f.id = cf.field_id
         WHERE cf.category_id = $1 AND cf.required AND NOT (cf.field_id = ANY($2))
         ORDER BY cf.position",
    )
    .bind(category)
    .bind(&present)
    .fetch_all(db)
    .await?;
    if !missing.is_empty() {
        return Err(Error::Validation(format!(
            "champs obligatoires manquants : {}",
            missing.join(", ")
        )));
    }
    Ok(())
}

/// Valider (F-20) : toutes les valeurs retenues (étiquettes et champs facultatifs
/// compris) deviennent finales, le document passe « confirmé ». Les autres candidats
/// deviennent caducs. Retourne l'état précédent.
///
/// `displayed`: the values the user sees. If the document has others by now (a suggestion
/// changed by the worker, for example), nothing is confirmed: [`Error::Changed`].
pub async fn confirm(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    displayed: Option<&Displayed>,
    actor: &crate::audit::Actor,
) -> Result<Status> {
    use crate::candidates::{self, Key, Val};
    let mut tx = pool.begin().await?;
    let d = Locked::read(&mut tx, id).await?;
    let status = d.status;
    if status == Status::Confirmed {
        return Ok(status);
    }
    if displayed.is_some_and(|s| !s.matches(&d)) {
        return Err(Error::Changed(
            "des valeurs ont changé depuis l'affichage du document : vérifiez-les, puis validez \
             de nouveau"
                .into(),
        ));
    }
    check_confirmable(&mut tx, &d).await?;
    let active = candidates::active(&mut tx, id).await?;
    let mut finals: Vec<(Key, Val)> = vec![
        (Key::Category, d.category_id.map_or(Val::None, Val::Id)),
        (
            Key::Correspondent,
            d.correspondent_id.map_or(Val::None, Val::Id),
        ),
        (Key::Date, d.document_date.map_or(Val::None, Val::Date)),
    ];
    finals.extend(d.tag_ids.iter().map(|t| (Key::Tag(*t), Val::Tag(true))));
    finals.extend(
        d.fields
            .iter()
            .map(|(f, v)| (Key::Custom(*f), Val::Json(v.clone()))),
    );
    // Valeur déjà fixée par un humain : gardée telle quelle.
    finals.retain(|(k, v)| {
        !active
            .iter()
            .any(|c| c.source == candidates::Source::Human && c.key == *k && c.value == *v)
    });
    candidates::add_human(&mut tx, id, &finals, actor.user_id, "confirm").await?;
    sqlx::query(
        "UPDATE document_candidates SET stale_at = now()
         WHERE document_id = $1 AND stale_at IS NULL AND source <> 'human'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE documents SET status = 'confirmed', confirmed_at = now(), confirmed_by = $2,
             confirmed_by_name = $3, returned = false, updated_at = now(),
             -- Valider vaut traitement à la main d'une proposition en échec.
             ai_error = NULL
         WHERE id = $1",
    )
    .bind(id)
    .bind(actor.user_id)
    .bind(actor.username.as_deref())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    crate::audit::record(
        pool,
        actor,
        "document.confirmed",
        Some(&id.to_string()),
        json!({ "from": status }),
    )
    .await?;
    // Document à contrôler : valeurs automatiques comparées aux valeurs confirmées.
    if status == Status::Sample {
        let finals = crate::sampling::Finals {
            category: d.category_id,
            correspondent: d.correspondent_id,
            date: d.document_date,
            tags: d.tag_ids.clone(),
            fields: d.fields.iter().cloned().collect(),
        };
        crate::sampling::checked(pool, id, &finals, actor).await?;
    }
    // Valeurs arrêtées : titre d'après le modèle (issue #91).
    crate::titles::refresh(pool, id, actor, false).await?;
    sync_metadata(pool, storage, id).await?;
    Ok(status)
}

/// Résultat d'une validation en lot.
#[derive(Debug, Default, Serialize)]
pub struct ConfirmResult {
    pub confirmed: usize,
    pub errors: Vec<ConfirmError>,
}

#[derive(Debug, Serialize)]
pub struct ConfirmError {
    pub id: Uuid,
    pub title: String,
    pub message: String,
}

/// Valider en lot : un document refusé (catégorie ou champ obligatoire manquant)
/// n'empêche pas les autres.
pub async fn confirm_many(
    pool: &PgPool,
    storage: &Storage,
    ids: &[Uuid],
    actor: &crate::audit::Actor,
) -> Result<ConfirmResult> {
    if ids.is_empty() || ids.len() > 500 {
        return Err(Error::Validation("sélection : 1 à 500 documents".into()));
    }
    let mut out = ConfirmResult::default();
    for id in ids {
        match confirm(pool, storage, *id, None, actor).await {
            Ok(_) => out.confirmed += 1,
            Err(Error::NotFound) => {}
            Err(Error::Validation(message)) => {
                let title: String = sqlx::query_scalar("SELECT title FROM documents WHERE id = $1")
                    .bind(id)
                    .fetch_optional(pool)
                    .await?
                    .unwrap_or_default();
                out.errors.push(ConfirmError {
                    id: *id,
                    title,
                    message,
                });
            }
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

/// Renvoyer à classer (F-20) : le document repasse « non confirmé », ses valeurs
/// restent ; il n'est plus auto-confirmé jusqu'à la prochaine validation.
pub async fn unconfirm(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    actor: &crate::audit::Actor,
) -> Result<()> {
    let d = get(pool, id).await?;
    not_in_trash(&d)?;
    sqlx::query(
        "UPDATE documents SET status = 'unconfirmed', returned = true, confirmed_at = NULL,
             confirmed_by = NULL, confirmed_by_name = NULL, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    // Document à contrôler renvoyé : le contrôle n'aura pas lieu.
    let mut conn = pool.acquire().await?;
    crate::sampling::drop_open(&mut conn, id).await?;
    drop(conn);
    crate::audit::record(
        pool,
        actor,
        "document.returned",
        Some(&id.to_string()),
        json!({ "from": d.summary.status }),
    )
    .await?;
    sync_metadata(pool, storage, id).await
}

// --- Corbeille -------------------------------------------------------------------

pub async fn trash(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let n =
        sqlx::query("UPDATE documents SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    sync_metadata(pool, storage, id).await
}

/// Sort un document de la corbeille. Le worker ignore les documents supprimés : le
/// traitement (ou, s'il est fait, le recalcul) est remis en file (issue #156).
pub async fn restore(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query(
        "UPDATE documents SET deleted_at = NULL WHERE id = $1 AND deleted_at IS NOT NULL",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    // Toujours le traitement complet : il saute les fichiers déjà lus et refait la
    // proposition de l'IA si elle a été manquée.
    jobs::enqueue(
        &mut *tx,
        jobs::PROCESS_DOCUMENT,
        id,
        jobs::PRIORITY_INTERACTIVE,
    )
    .await?;
    tx.commit().await?;
    sync_metadata(pool, storage, id).await
}

/// Supprime définitivement un document de la corbeille (base et fichiers).
///
/// Le dossier est d'abord écarté dans `tmp/`, puis effacé une fois la suppression
/// enregistrée : en cas d'échec avant, le document reste dans la corbeille avec ses
/// fichiers ; après, rien ne reste parmi les documents et [`sweep_purged`] efface le
/// reliquat (issue #166).
pub async fn purge(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    let trashed: bool =
        sqlx::query_scalar("SELECT deleted_at IS NOT NULL FROM documents WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(false);
    if !trashed {
        return Err(Error::NotFound);
    }
    let purged = delete_locked(&mut tx, storage, id).await?;
    if let Err(e) = tx.commit().await {
        undo_delete(pool, storage, id).await;
        return Err(e.into());
    }
    purged.finish(storage).await;
    // Envoi réduit à un seul document : dissous.
    crate::shipments::cleanup(pool, storage).await
}

/// Efface un document tout juste créé par une opération qui n'a pas abouti. À la
/// différence de [`purge`], il n'est pas dans la corbeille.
pub(crate) async fn discard_created(pool: &PgPool, storage: &Storage, id: Uuid) {
    let discarded = async {
        let mut tx = pool.begin().await?;
        let deleted = delete_locked(&mut tx, storage, id).await?;
        tx.commit().await?;
        Ok::<_, Error>(deleted)
    }
    .await;
    match discarded {
        Ok(d) => d.finish(storage).await,
        Err(e) => {
            tracing::warn!(document = %id, erreur = %e, "copie d'une opération annulée non effacée");
            undo_delete(pool, storage, id).await;
        }
    }
}

/// Document supprimé dans une transaction, dossier écarté : [`Self::finish`] une fois la
/// transaction validée, [`undo_delete`] si elle est annulée.
pub(crate) struct Deleted {
    id: Uuid,
    file_ids: Vec<Uuid>,
}

/// Supprime un document verrouillé et écarte son dossier.
pub(crate) async fn delete_locked(
    db: &mut sqlx::PgConnection,
    storage: &Storage,
    id: Uuid,
) -> Result<Deleted> {
    let file_ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM document_files WHERE document_id = $1")
            .bind(id)
            .fetch_all(&mut *db)
            .await?;
    let rel: String =
        sqlx::query_scalar("DELETE FROM documents WHERE id = $1 RETURNING storage_path")
            .bind(id)
            .fetch_optional(&mut *db)
            .await?
            .ok_or(Error::NotFound)?;
    storage.set_aside(id, &rel).await?;
    Ok(Deleted { id, file_ids })
}

impl Deleted {
    pub async fn finish(self, storage: &Storage) {
        for f in self.file_ids {
            storage.remove_thumbnail(f).await;
        }
        if let Err(e) = storage.remove_set_aside(self.id).await {
            tracing::warn!(document = %self.id, erreur = %e, "fichiers d'un document supprimé effacés plus tard");
        }
    }
}

/// Suppression annulée, ou validation sans réponse : seule la base fait foi.
pub(crate) async fn undo_delete(pool: &PgPool, storage: &Storage, id: Uuid) {
    if let Err(e) = settle_purged(pool, storage, id).await {
        tracing::warn!(document = %id, erreur = %e, "suppression interrompue, reprise plus tard");
    }
}

/// Termine une suppression interrompue : dossier remis en place si le document existe
/// encore, effacé sinon. Une purge en cours garde le document verrouillé : attendue.
async fn settle_purged(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    let rel: Option<String> =
        sqlx::query_scalar("SELECT storage_path FROM documents WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    match rel {
        Some(rel) => storage.put_back(id, &rel).await?,
        None => storage.remove_set_aside(id).await?,
    }
    tx.commit().await?;
    Ok(())
}

/// Reprend les suppressions définitives interrompues (arrêt brutal, fichier impossible à
/// effacer). Retourne le nombre de dossiers réglés ; un échec n'arrête pas les autres.
pub async fn sweep_purged(pool: &PgPool, storage: &Storage) -> Result<u64> {
    let mut settled = 0;
    for id in storage.list_set_aside().await? {
        match settle_purged(pool, storage, id).await {
            Ok(()) => settled += 1,
            Err(e) => {
                tracing::warn!(document = %id, erreur = %e, "suppression de fichiers en échec");
            }
        }
    }
    Ok(settled)
}

/// Vide la corbeille : purge tous les documents qui s'y trouvent. Retourne le nombre de
/// documents supprimés.
pub async fn empty_trash(pool: &PgPool, storage: &Storage) -> Result<u64> {
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM documents WHERE deleted_at IS NOT NULL")
            .fetch_all(pool)
            .await?;
    purge_all(pool, storage, &ids).await
}

/// Purge les documents restés dans la corbeille plus de `days` jours.
pub async fn purge_expired(pool: &PgPool, storage: &Storage, days: i64) -> Result<u64> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM documents WHERE deleted_at < $1")
        .bind(Utc::now() - Duration::days(days.max(1)))
        .fetch_all(pool)
        .await?;
    purge_all(pool, storage, &ids).await
}

/// Purge ces documents ; ceux restaurés ou supprimés entre-temps sont passés (issue #182).
async fn purge_all(pool: &PgPool, storage: &Storage, ids: &[Uuid]) -> Result<u64> {
    let mut purged = 0;
    for id in ids {
        match purge(pool, storage, *id).await {
            Ok(()) => purged += 1,
            Err(Error::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(purged)
}

/// Fait attendre l'indexation des documents, pas les recherches. Si une indexation dure
/// trop, abandon : le prochain nettoyage s'en chargera.
async fn lock_search_words(db: &mut sqlx::PgConnection) -> Result<()> {
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *db)
        .await?;
    sqlx::query("LOCK TABLE search_words IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *db)
        .await?;
    Ok(())
}

/// Retire du vocabulaire de recherche les mots qui ne sont plus dans aucun document
/// (documents supprimés ou modifiés). La relecture de tous les documents se fait sans
/// verrou ; l'indexation n'attend que la vérification finale, limitée aux mots à retirer
/// et aux documents indexés entre-temps.
pub async fn purge_search_words(pool: &PgPool) -> Result<u64> {
    // Verrou pris et rendu aussitôt : les indexations en cours sont terminées, donc vues par
    // la relecture ; les suivantes seront datées d'après `since`.
    let mut tx = pool.begin().await?;
    lock_search_words(&mut tx).await?;
    let since: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;

    let unused: Vec<String> = sqlx::query_scalar(
        "WITH used AS MATERIALIZED (
             SELECT DISTINCT w AS word FROM documents d, gedeon_search_tokens(d.search_text) w)
         SELECT s.word FROM search_words s
         WHERE NOT EXISTS (SELECT 1 FROM used u WHERE u.word = s.word)",
    )
    .fetch_all(pool)
    .await?;
    if unused.is_empty() {
        return Ok(0);
    }
    let mut tx = pool.begin().await?;
    lock_search_words(&mut tx).await?;
    let n = sqlx::query(
        "WITH used AS MATERIALIZED (
             SELECT DISTINCT w AS word FROM documents d, gedeon_search_tokens(d.search_text) w
             WHERE d.search_at >= $2)
         DELETE FROM search_words s USING unnest($1::text[]) x(word)
         WHERE s.word = x.word AND NOT EXISTS (SELECT 1 FROM used u WHERE u.word = s.word)",
    )
    .bind(&unused)
    .bind(since)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(n)
}

// --- Liens libres ----------------------------------------------------------------

fn ordered(a: Uuid, b: Uuid) -> (Uuid, Uuid) {
    if a < b { (a, b) } else { (b, a) }
}

pub async fn link(pool: &PgPool, storage: &Storage, a: Uuid, b: Uuid, note: &str) -> Result<()> {
    if a == b {
        return Err(Error::Validation(
            "un document ne peut pas être lié à lui-même".into(),
        ));
    }
    get(pool, a).await?;
    get(pool, b).await?;
    let (x, y) = ordered(a, b);
    sqlx::query(
        "INSERT INTO document_links (a_id, b_id, note) VALUES ($1, $2, $3)
         ON CONFLICT (a_id, b_id) DO UPDATE SET note = EXCLUDED.note",
    )
    .bind(x)
    .bind(y)
    .bind(note.trim().chars().take(500).collect::<String>())
    .execute(pool)
    .await?;
    sync_metadata(pool, storage, a).await?;
    sync_metadata(pool, storage, b).await
}

pub async fn unlink(pool: &PgPool, storage: &Storage, a: Uuid, b: Uuid) -> Result<()> {
    let (x, y) = ordered(a, b);
    let n = sqlx::query("DELETE FROM document_links WHERE a_id = $1 AND b_id = $2")
        .bind(x)
        .bind(y)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    sync_metadata(pool, storage, a).await?;
    sync_metadata(pool, storage, b).await
}

// --- metadata.json ---------------------------------------------------------------

/// Version autonome des métadonnées (noms plutôt qu'identifiants), écrite à côté
/// des fichiers pour qu'un document reste compréhensible sans Gedeon.
pub async fn export_metadata(pool: &PgPool, id: Uuid) -> Result<Value> {
    let d = get(pool, id).await?;
    let category: Option<String> = match d.summary.category_id {
        Some(c) => {
            sqlx::query_scalar("SELECT name FROM categories WHERE id = $1")
                .bind(c)
                .fetch_optional(pool)
                .await?
        }
        None => None,
    };
    let correspondent: Option<String> = match d.summary.correspondent_id {
        Some(c) => {
            sqlx::query_scalar("SELECT name FROM correspondents WHERE id = $1")
                .bind(c)
                .fetch_optional(pool)
                .await?
        }
        None => None,
    };
    let tags: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT t.id, t.name FROM tags t JOIN document_tags dt ON dt.tag_id = t.id
         WHERE dt.document_id = $1 ORDER BY lower(t.name)",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let fields: Vec<(Uuid, String, String, Value)> = sqlx::query_as(
        "SELECT f.id, f.name, f.kind::text, v.value FROM document_field_values v
         JOIN custom_fields f ON f.id = v.field_id WHERE v.document_id = $1 ORDER BY lower(f.name)",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    // Origine et score de chaque valeur retenue (pas la liste des candidats).
    let (_, evaluation) = crate::candidates::view(pool, id, d.summary.category_id).await?;
    let provenance = |key: crate::candidates::Key| -> Value {
        match evaluation
            .fields
            .get(&key)
            .and_then(|f| f.retained.as_ref())
        {
            Some(r) => json!({
                "origin": r.origin().origin(),
                "score": (r.score * 100.0).round() as i64,
            }),
            None => Value::Null,
        }
    };
    let mut values = serde_json::Map::new();
    for (name, key, present) in [
        (
            "category",
            crate::candidates::Key::Category,
            category.is_some(),
        ),
        (
            "correspondent",
            crate::candidates::Key::Correspondent,
            correspondent.is_some(),
        ),
        (
            "document_date",
            crate::candidates::Key::Date,
            d.summary.document_date.is_some(),
        ),
    ] {
        let p = provenance(key);
        if present && !p.is_null() {
            values.insert(name.into(), p);
        }
    }
    let tag_values: serde_json::Map<String, Value> = tags
        .iter()
        .map(|(t, name)| (name.clone(), provenance(crate::candidates::Key::Tag(*t))))
        .filter(|(_, v)| !v.is_null())
        .collect();
    if !tag_values.is_empty() {
        values.insert("tags".into(), Value::Object(tag_values));
    }
    let field_values: serde_json::Map<String, Value> = fields
        .iter()
        .map(|(f, name, _, _)| (name.clone(), provenance(crate::candidates::Key::Custom(*f))))
        .filter(|(_, v)| !v.is_null())
        .collect();
    if !field_values.is_empty() {
        values.insert("fields".into(), Value::Object(field_values));
    }
    // Texte relu par l'IA et validé (page → texte) : il n'existe qu'en base, il est
    // gardé ici pour survivre à une reconstruction depuis les fichiers.
    let reread: HashMap<Uuid, Value> = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT id, reread FROM document_files WHERE document_id = $1 AND reread <> '{}'::jsonb",
    )
    .bind(id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    Ok(json!({
        "format": "gedeon-metadata/1",
        "id": d.summary.id,
        "title": d.summary.title,
        "title_source": d.title_source,
        "status": d.summary.status,
        "confirmed_at": d.confirmed_at,
        "confirmed_by": d.confirmed_by,
        "values": values,
        "category": category,
        "correspondent": correspondent,
        "document_date": d.summary.document_date,
        "tags": tags.iter().map(|(_, n)| n).collect::<Vec<_>>(),
        "fields": fields.into_iter().map(|(_, name, kind, value)| json!({ "name": name, "kind": kind, "value": value })).collect::<Vec<_>>(),
        "notes": d.notes,
        "folders": d.folders.iter().map(|f| json!({ "id": f.id, "title": f.title })).collect::<Vec<_>>(),
        "shipment": d.shipment_id,
        "links": d.links.iter().map(|l| json!({ "document_id": l.document_id, "title": l.title, "note": l.note })).collect::<Vec<_>>(),
        "files": d.files.iter().map(|f| {
            let mut v = json!({
                "id": f.id,
                "name": f.stored_name,
                "ocr_name": f.ocr_name,
                "page_count": f.page_count,
                "original_name": f.original_name,
                "mime_type": f.mime_type,
                "size": f.size,
                "sha256": f.sha256.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            });
            if let Some(r) = reread.get(&f.id) {
                v["reread"] = r.clone();
            }
            v
        }).collect::<Vec<_>>(),
        "source": d.source,
        "external_refs": d.external_refs,
        "created_at": d.summary.created_at,
        "updated_at": d.summary.updated_at,
        "deleted_at": d.summary.deleted_at,
    }))
}

/// Texte d'un fichier, pages relues validées substituées (`reread` : numéro de page
/// → texte). Les pages sont séparées par un saut de page.
pub fn merge_reread(text: &str, reread: &serde_json::Value) -> String {
    let Some(map) = reread.as_object().filter(|m| !m.is_empty()) else {
        return text.to_owned();
    };
    let mut pages: Vec<String> = text
        .trim_end_matches('\u{c}')
        .split('\u{c}')
        .map(str::to_owned)
        .collect();
    for (k, v) in map {
        let (Ok(n), Some(t)) = (k.parse::<usize>(), v.as_str()) else {
            continue;
        };
        if n == 0 || n > 10_000 {
            continue;
        }
        if pages.len() < n {
            pages.resize(n, String::new());
        }
        pages[n - 1] = t.to_owned();
    }
    pages.join("\u{c}")
}

/// Texte du document : textes des fichiers (pages relues comprises), dans l'ordre,
/// séparés par un saut de page.
pub async fn effective_content(pool: &PgPool, id: Uuid) -> Result<String> {
    let files: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT text_content, reread FROM document_files WHERE document_id = $1 ORDER BY position",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(files
        .iter()
        .map(|(t, r)| merge_reread(t, r).trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\u{c}\n"))
}

/// Recalcule le texte du document après une relecture (ou un retour au texte de
/// Tesseract) : index plein texte, qualité de lecture ; les vecteurs de la recherche
/// par le sens sont recalculés par le worker (texte modifié).
pub async fn refresh_content(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let content = effective_content(pool, id).await?;
    sqlx::query(
        "UPDATE documents SET content = $2, read_quality = $3, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&content)
    .bind(crate::quality::score(&content))
    .execute(pool)
    .await?;
    sync_metadata(pool, storage, id).await
}

/// Une écriture de `metadata.json` à la fois par processus : chacune tient une connexion
/// (verrou) et en demande une autre ; plusieurs de front épuiseraient la réserve.
static METADATA_WRITES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// Met à jour l'index de recherche et `metadata.json`. Les écritures d'un même document se
/// suivent, serveur et worker compris : la dernière décrit bien l'état enregistré
/// (issue #179).
pub async fn sync_metadata(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let _turn = METADATA_WRITES
        .acquire()
        .await
        .map_err(|e| Error::Io(std::io::Error::other(e)))?;
    let mut lock = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('metadata:' || $1::text, 0))")
        .bind(id)
        .execute(&mut *lock)
        .await?;
    write_metadata(pool, storage, id).await?;
    lock.commit().await?;
    Ok(())
}

async fn write_metadata(pool: &PgPool, storage: &Storage, id: Uuid) -> Result<()> {
    let rel: String = sqlx::query_scalar("SELECT storage_path FROM documents WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)?;
    sqlx::query("SELECT gedeon_search_refresh($1)")
        .bind(id)
        .execute(pool)
        .await?;
    let meta = export_metadata(pool, id).await?;
    storage.write_metadata(&rel, &meta).await
}

/// Au-delà, les documents touchés par un changement du catalogue sont mis à jour par le
/// worker plutôt que pendant la requête (issue #158).
const SYNC_NOW: usize = 50;

/// Met à jour l'index et `metadata.json` des documents touchés par un changement du
/// catalogue (renommage d'une catégorie, d'une étiquette…) : tout de suite s'il y en a
/// peu, sinon par une tâche du worker pour chacun. Un document qui échoue est repris par
/// le worker, sans faire échouer le changement, déjà enregistré.
pub async fn sync_metadata_where(pool: &PgPool, storage: &Storage, ids: &[Uuid]) -> Result<()> {
    let mut later = Vec::new();
    if ids.len() > SYNC_NOW {
        later.extend_from_slice(ids);
    } else {
        for id in ids {
            match sync_metadata(pool, storage, *id).await {
                Ok(()) | Err(Error::NotFound) => {}
                Err(e) => {
                    tracing::warn!(document = %id, erreur = %e, "metadata.json repris plus tard");
                    later.push(*id);
                }
            }
        }
    }
    if later.is_empty() {
        return Ok(());
    }
    jobs::enqueue_all(pool, jobs::SYNC_METADATA, &later, jobs::PRIORITY_FOLLOW_UP).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn termes_repetes_retires_de_la_recherche() {
        for (q, expected) in [
            ("bail loyer", "bail loyer"),
            ("bail Bail loyer BAIL", "bail loyer"),
            ("bail -bail", "bail -bail"),
            ("\"le bail\" bail \"Le bail\"", "\"le bail\" bail"),
            // « OR » : répétitions retirées dans chaque groupe, puis entre les groupes.
            ("a b a or c c OR b a", "a b OR c"),
            // « or » en tête, en fin ou après un autre « or » : un mot (#191).
            ("or bail bail", "or bail"),
            ("bail bail or", "bail or"),
            ("or or bail bail", "or OR bail"),
            ("bail or or loyer loyer", "bail OR or loyer"),
            ("or", "or"),
            ("", ""),
            ("\"a or a\" b", "\"a or a\" b"),
        ] {
            assert_eq!(dedupe_terms(q), expected, "{q}");
        }
        let many = "xa ".repeat(20);
        assert_eq!(
            highlighted("\"porte à porte\" bail"),
            "\"porte à porte\" bail"
        );
        assert_eq!(highlighted(&format!("\"{many}xb\" bail")), "xa xb bail");
        assert_eq!(highlighted(&format!("bail -\"{many}\"")).trim(), "bail");
        assert_eq!(highlighted(&"xa/".repeat(20)), "xa");
    }

    #[test]
    fn titres_par_defaut() {
        assert_eq!(
            crate::titles::default_title("2024-03-15_facture_EDF.pdf"),
            "2024 03 15 facture EDF"
        );
        assert_eq!(crate::titles::default_title(""), "Document sans titre");
        assert_eq!(
            crate::titles::default_title("___.pdf"),
            "Document sans titre"
        );
    }

    #[test]
    fn termes_a_barre_oblique() {
        for (q, expected) in [
            ("facture 15/03/2024", "facture \"15/03/2024\""),
            ("trajet -Berne/Lausanne", "trajet -\"Berne/Lausanne\""),
            (
                "\"trajet Berne/Lausanne direct\" km/h",
                "\"trajet Berne/Lausanne direct\" \"km/h\"",
            ),
            ("“a/b c” d", "\"a/b c\" d"),
            ("facture / avoir – 2024", "facture  avoir  2024"),
            ("Dupont\u{a0}15/03/2024", "Dupont \"15/03/2024\""),
            ("--- <!-- /---/", "  "),
            ("simple -mot \"exact\"", "simple -mot \"exact\""),
        ] {
            assert_eq!(quote_joined(q), expected);
        }
        assert_eq!(
            split_references("facutre 15/03/2024 Genevre/Lausanne"),
            (
                "facutre Genevre/Lausanne".to_owned(),
                "\"15/03/2024\"".to_owned()
            )
        );
    }

    #[test]
    fn mots_proches() {
        assert_eq!(typos("brancrad", "brancard"), 1); // lettres inversées
        assert_eq!(typos("rnontant", "montant"), 2); // OCR : rn pour m
        assert_eq!(typos("", "abc"), 3);
        assert!(closeness("c1ient", "client").is_some());
        assert!(closeness("exemple", "info@exemple.ch").is_some());
        assert!(closeness("brancrad", "branche").is_none());
        // Mots courts : une faute à quatre lettres, aucune en dessous.
        assert!(closeness("bail", "bain").is_some());
        assert!(closeness("bail", "brin").is_none());
        assert!(closeness("eau", "eaz").is_none());
        // Nombres : pas de faute, mais une partie d'un numéro suffit.
        assert!(closeness("2024", "2023").is_none());
        assert!(closeness("2024", "20240012").is_some());
        // Références : mêmes chiffres, sauf confusions d'OCR.
        assert!(closeness("fa2024001", "fa2024002").is_none());
        assert!(closeness("fa2024001", "fa2o24001").is_some());
        assert!(closeness("af2024001", "fa2024001").is_some());
        assert!(closeness("resiliaton", "resiliation").is_some());
        assert_eq!(swaps("bail"), ["abil", "bial", "bali"]);
        assert_eq!(swaps("aab"), ["aba"]);
        // Le plus ressemblant d'abord.
        assert!(closeness("terraeu", "terreau") > closeness("terraeu", "terrine"));
    }

    #[test]
    fn pages_relues() {
        let t = "page un\u{c}pg deux mal lue\u{c}page trois\u{c}";
        let r = serde_json::json!({"2": "page deux relue", "x": "ignoré"});
        assert_eq!(
            merge_reread(t, &r),
            "page un\u{c}page deux relue\u{c}page trois"
        );
        assert_eq!(merge_reread(t, &serde_json::json!({})), t);
        // Image sans texte lu : la page relue s'ajoute.
        assert_eq!(
            merge_reread("", &serde_json::json!({"1": "ticket"})),
            "ticket"
        );
    }

    #[test]
    fn liens_ordonnes() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        assert_eq!(ordered(b, a), (a, b));
    }
}
