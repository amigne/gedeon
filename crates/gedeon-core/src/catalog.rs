//! Catalogue de classement : catégories, champs personnalisés, correspondants, étiquettes.

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::text::fold;
use crate::{Error, Result};

fn unique_violation(e: sqlx::Error, what: &str, name: &str) -> Error {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            Error::Conflict(format!("{what} « {name} » existe déjà"))
        }
        _ => e.into(),
    }
}

fn clean_name(raw: &str, max: usize, what: &str) -> Result<String> {
    let n = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() || n.chars().count() > max {
        return Err(Error::Validation(format!("{what} : 1 à {max} caractères")));
    }
    Ok(n)
}

// --- Champs personnalisés ---------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize, Deserialize)]
#[sqlx(type_name = "field_kind", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Text,
    Number,
    Monetary,
    Date,
    Select,
    Boolean,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Field {
    pub id: Uuid,
    pub name: String,
    pub kind: FieldKind,
    pub options: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FieldInput {
    pub name: String,
    pub kind: FieldKind,
    #[serde(default)]
    pub options: Value,
}

/// Normalise les options selon le type de champ.
fn normalize_options(kind: FieldKind, options: &Value) -> Result<Value> {
    match kind {
        FieldKind::Select => {
            let choices: Vec<String> = options
                .get("choices")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let unique: std::collections::HashSet<&String> = choices.iter().collect();
            if unique.is_empty() || unique.len() != choices.len() {
                return Err(Error::Validation(
                    "liste de choix : au moins un choix, sans doublon".into(),
                ));
            }
            Ok(json!({ "choices": choices }))
        }
        FieldKind::Monetary => {
            let currency = options
                .get("currency")
                .and_then(Value::as_str)
                .unwrap_or("CHF")
                .trim()
                .to_uppercase();
            if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(Error::Validation(
                    "devise : code à 3 lettres (ex. CHF, EUR)".into(),
                ));
            }
            Ok(json!({ "currency": currency }))
        }
        FieldKind::Date => {
            // Échéance (F-50) : rappel `remind_days` jours avant la date.
            let deadline = options
                .get("deadline")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !deadline {
                return Ok(json!({}));
            }
            let days = match options.get("remind_days") {
                None | Some(Value::Null) => DEFAULT_REMIND_DAYS,
                Some(v) => remind_days(v)?,
            };
            Ok(json!({ "deadline": true, "remind_days": days }))
        }
        _ => Ok(json!({})),
    }
}

/// Délai de rappel par défaut d'un champ « échéance », en jours.
pub const DEFAULT_REMIND_DAYS: i64 = 7;

fn remind_days(v: &Value) -> Result<i64> {
    v.as_i64()
        .filter(|d| (0..=365).contains(d))
        .ok_or_else(|| Error::Validation("délai de rappel : de 0 à 365 jours".into()))
}

/// Valide et normalise la valeur d'un champ. `Null` signifie « vide ».
pub fn validate_value(field: &Field, value: &Value) -> Result<Value> {
    let err = |m: &str| Error::Validation(format!("{} : {m}", field.name));
    if value.is_null() {
        return Ok(Value::Null);
    }
    match field.kind {
        FieldKind::Text => {
            // Caractères de contrôle retirés : PostgreSQL refuse U+0000 (issue #151).
            let s: String = value
                .as_str()
                .ok_or_else(|| err("texte attendu"))?
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .collect();
            let s = s.trim();
            if s.chars().count() > 1000 {
                return Err(err("1000 caractères au maximum"));
            }
            Ok(if s.is_empty() { Value::Null } else { json!(s) })
        }
        FieldKind::Number => {
            let n = match value {
                Value::Number(n) => n.as_f64(),
                Value::String(s) if s.trim().is_empty() => return Ok(Value::Null),
                Value::String(s) => s.trim().replace(',', ".").parse::<f64>().ok(),
                _ => None,
            }
            .filter(|n| n.is_finite())
            .ok_or_else(|| err("nombre attendu"))?;
            Ok(json!(n))
        }
        FieldKind::Monetary => {
            // Stocké sous forme de chaîne décimale à 2 chiffres pour éviter les arrondis.
            let raw = match value {
                Value::Number(n) => n.to_string(),
                Value::String(s) => s
                    .trim()
                    .replace(['\'', ' ', '\u{a0}'], "")
                    .replace(',', "."),
                _ => return Err(err("montant attendu")),
            };
            if raw.is_empty() {
                return Ok(Value::Null);
            }
            let (neg, digits) = raw
                .strip_prefix('-')
                .map_or((false, raw.as_str()), |d| (true, d));
            let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
            let ok = !int.is_empty()
                && int.len() <= 12
                && int.bytes().all(|b| b.is_ascii_digit())
                && frac.len() <= 2
                && frac.bytes().all(|b| b.is_ascii_digit());
            if !ok {
                return Err(err("montant invalide (ex. 123.45)"));
            }
            let int = int.trim_start_matches('0');
            let int = if int.is_empty() { "0" } else { int };
            Ok(json!(format!(
                "{}{int}.{frac:0<2}",
                if neg { "-" } else { "" }
            )))
        }
        FieldKind::Date => {
            let s = value.as_str().ok_or_else(|| err("date attendue"))?.trim();
            if s.is_empty() {
                return Ok(Value::Null);
            }
            // Quatre chiffres pour l'année, et pas d'an 0 (refusé par PostgreSQL).
            let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .filter(|d| (1..=9999).contains(&d.year()) && s.len() == 10)
                .ok_or_else(|| err("date invalide (AAAA-MM-JJ)"))?;
            Ok(json!(d.format("%Y-%m-%d").to_string()))
        }
        FieldKind::Select => {
            let s = value.as_str().ok_or_else(|| err("choix attendu"))?;
            if s.is_empty() {
                return Ok(Value::Null);
            }
            let allowed = field.options["choices"]
                .as_array()
                .is_some_and(|c| c.iter().any(|v| v == s));
            if !allowed {
                return Err(err("choix inconnu"));
            }
            Ok(json!(s))
        }
        FieldKind::Boolean => value
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| err("oui/non attendu")),
    }
}

pub async fn list_fields(pool: &PgPool) -> Result<Vec<Field>> {
    Ok(sqlx::query_as::<_, Field>(
        "SELECT id, name, kind, options FROM custom_fields ORDER BY lower(name)",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn get_field(pool: &PgPool, id: Uuid) -> Result<Field> {
    sqlx::query_as::<_, Field>("SELECT id, name, kind, options FROM custom_fields WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)
}

pub async fn create_field(pool: &PgPool, input: FieldInput) -> Result<Field> {
    let name = clean_name(&input.name, 100, "nom du champ")?;
    let options = normalize_options(input.kind, &input.options)?;
    sqlx::query_as::<_, Field>(
        "INSERT INTO custom_fields (id, name, kind, options) VALUES ($1, $2, $3, $4)
         RETURNING id, name, kind, options",
    )
    .bind(Uuid::now_v7())
    .bind(&name)
    .bind(input.kind)
    .bind(options)
    .fetch_one(pool)
    .await
    .map_err(|e| unique_violation(e, "le champ", &name))
}

/// Renomme un champ ou modifie ses options. Le type n'est pas modifiable
/// (les valeurs existantes deviendraient incohérentes).
pub async fn update_field(pool: &PgPool, id: Uuid, input: FieldInput) -> Result<Field> {
    let current = get_field(pool, id).await?;
    if current.kind != input.kind {
        return Err(Error::Validation(
            "le type d'un champ ne peut pas être modifié ; créez un nouveau champ".into(),
        ));
    }
    let name = clean_name(&input.name, 100, "nom du champ")?;
    let options = normalize_options(input.kind, &input.options)?;
    sqlx::query_as::<_, Field>(
        "UPDATE custom_fields SET name = $2, options = $3 WHERE id = $1
         RETURNING id, name, kind, options",
    )
    .bind(id)
    .bind(&name)
    .bind(options)
    .fetch_one(pool)
    .await
    .map_err(|e| unique_violation(e, "le champ", &name))
}

pub async fn delete_field(pool: &PgPool, id: Uuid) -> Result<()> {
    let n = sqlx::query("DELETE FROM custom_fields WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 { Err(Error::NotFound) } else { Ok(()) }
}

// --- Catégories -------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CategoryField {
    pub field_id: Uuid,
    #[serde(default)]
    pub required: bool,
    /// Délai de rappel propre à la catégorie (champ « échéance ») ; absent : celui du champ.
    #[serde(default)]
    pub remind_days: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Category {
    pub id: Uuid,
    pub name: String,
    /// Ce que recouvre la catégorie (une ligne, transmise à l'IA) ; absente : `None`.
    pub description: Option<String>,
    /// Champs proposés, dans l'ordre d'affichage.
    pub fields: Vec<CategoryField>,
    pub document_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CategoryInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub fields: Vec<CategoryField>,
}

/// Longueur maximale de la description d'une catégorie, en caractères.
pub const CATEGORY_DESCRIPTION_MAX: usize = 300;

/// Description d'une catégorie : sur une ligne, espaces réduits, 300 caractères au
/// plus ; vide ou absente : `None`.
pub fn clean_category_description(raw: Option<&str>) -> Result<Option<String>> {
    let d = raw
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if d.is_empty() {
        return Ok(None);
    }
    if d.chars().count() > CATEGORY_DESCRIPTION_MAX {
        return Err(Error::Validation(format!(
            "description de la catégorie : {CATEGORY_DESCRIPTION_MAX} caractères au maximum"
        )));
    }
    Ok(Some(d))
}

pub async fn list_categories(pool: &PgPool) -> Result<Vec<Category>> {
    let rows: Vec<(Uuid, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT c.id, c.name, c.description,
                (SELECT count(*) FROM documents d WHERE d.category_id = c.id AND d.deleted_at IS NULL)
         FROM categories c ORDER BY lower(c.name)",
    )
    .fetch_all(pool)
    .await?;
    let links: Vec<(Uuid, Uuid, bool, Option<i32>)> = sqlx::query_as(
        "SELECT category_id, field_id, required, remind_days FROM category_fields ORDER BY position",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, description, document_count)| Category {
            fields: links
                .iter()
                .filter(|(c, _, _, _)| *c == id)
                .map(|(_, field_id, required, remind_days)| CategoryField {
                    field_id: *field_id,
                    required: *required,
                    remind_days: *remind_days,
                })
                .collect(),
            id,
            name,
            description,
            document_count,
        })
        .collect())
}

pub async fn get_category(pool: &PgPool, id: Uuid) -> Result<Category> {
    list_categories(pool)
        .await?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or(Error::NotFound)
}

async fn set_category_fields(
    tx: &mut Transaction<'_, Postgres>,
    category: Uuid,
    fields: &[CategoryField],
) -> Result<()> {
    sqlx::query("DELETE FROM category_fields WHERE category_id = $1")
        .bind(category)
        .execute(&mut **tx)
        .await?;
    for (pos, f) in fields.iter().enumerate() {
        if f.remind_days.is_some_and(|d| !(0..=365).contains(&d)) {
            return Err(Error::Validation(
                "délai de rappel : de 0 à 365 jours".into(),
            ));
        }
        sqlx::query(
            "INSERT INTO category_fields (category_id, field_id, required, position, remind_days)
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
        )
        .bind(category)
        .bind(f.field_id)
        .bind(f.required)
        .bind(i32::try_from(pos).unwrap_or(i32::MAX))
        .bind(f.remind_days)
        .execute(&mut **tx)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
                Error::Validation("champ inconnu".into())
            }
            _ => e.into(),
        })?;
    }
    Ok(())
}

pub async fn create_category(pool: &PgPool, input: CategoryInput) -> Result<Category> {
    let name = clean_name(&input.name, 100, "nom de catégorie")?;
    let description = clean_category_description(input.description.as_deref())?;
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO categories (id, name, description) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(&name)
        .bind(&description)
        .execute(&mut *tx)
        .await
        .map_err(|e| unique_violation(e, "la catégorie", &name))?;
    set_category_fields(&mut tx, id, &input.fields).await?;
    tx.commit().await?;
    get_category(pool, id).await
}

pub async fn update_category(pool: &PgPool, id: Uuid, input: CategoryInput) -> Result<Category> {
    let name = clean_name(&input.name, 100, "nom de catégorie")?;
    let description = clean_category_description(input.description.as_deref())?;
    let mut tx = pool.begin().await?;
    let n = sqlx::query("UPDATE categories SET name = $2, description = $3 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .bind(&description)
        .execute(&mut *tx)
        .await
        .map_err(|e| unique_violation(e, "la catégorie", &name))?
        .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    set_category_fields(&mut tx, id, &input.fields).await?;
    tx.commit().await?;
    // Champs obligatoires peut-être changés : les documents non confirmés de cette
    // catégorie sont recalculés ; les documents confirmés restent tels quels (filtre
    // « champs obligatoires manquants », F-64).
    crate::candidates::enqueue_recompute(pool, &format!("d.category_id = '{id}'")).await?;
    get_category(pool, id).await
}

/// Supprime une catégorie ; ses documents deviennent « sans catégorie » et, s'ils
/// étaient confirmés ou auto-confirmés, repassent « non confirmé » (un document
/// confirmé a une catégorie) ; les autres sont recalculés.
pub async fn delete_category(pool: &PgPool, id: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO jobs (kind, document_id, priority)
         SELECT $2, d.id, $3 FROM documents d
         WHERE d.category_id = $1 AND d.deleted_at IS NULL
         ON CONFLICT (kind, document_id) WHERE status = 'queued' DO NOTHING",
    )
    .bind(id)
    .bind(crate::jobs::RECOMPUTE)
    .bind(crate::jobs::PRIORITY_BACKGROUND)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE documents SET status = 'unconfirmed', confirmed_at = NULL, confirmed_by = NULL,
                confirmed_by_name = NULL, updated_at = now()
         WHERE category_id = $1 AND status <> 'unconfirmed'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let n = sqlx::query("DELETE FROM categories WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    tx.commit().await?;
    Ok(())
}

// --- Correspondants ---------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Correspondent {
    pub id: Uuid,
    pub name: String,
    pub notes: String,
    pub aliases: Vec<String>,
    pub document_count: i64,
    /// Créé par Gedeon (QR-facture, IA) et pas encore revu par un rédacteur.
    pub auto_created: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CorrespondentInput {
    pub name: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

pub async fn list_correspondents(pool: &PgPool) -> Result<Vec<Correspondent>> {
    let rows: Vec<(Uuid, String, String, i64, bool)> = sqlx::query_as(
        "SELECT c.id, c.name, c.notes,
                (SELECT count(*) FROM documents d WHERE d.correspondent_id = c.id AND d.deleted_at IS NULL),
                c.auto_created
         FROM correspondents c ORDER BY lower(c.name)",
    )
    .fetch_all(pool)
    .await?;
    let rows_aliases: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT correspondent_id, alias FROM correspondent_aliases ORDER BY lower(alias)",
    )
    .fetch_all(pool)
    .await?;
    let mut aliases: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (id, alias) in rows_aliases {
        aliases.entry(id).or_default().push(alias);
    }
    Ok(rows
        .into_iter()
        .map(
            |(id, name, notes, document_count, auto_created)| Correspondent {
                aliases: aliases.remove(&id).unwrap_or_default(),
                id,
                name,
                notes,
                document_count,
                auto_created,
            },
        )
        .collect())
}

pub async fn get_correspondent(pool: &PgPool, id: Uuid) -> Result<Correspondent> {
    list_correspondents(pool)
        .await?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or(Error::NotFound)
}

/// Most aliases of a correspondent.
const MAX_ALIASES: usize = 500;

async fn set_aliases(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    aliases: &[String],
) -> Result<()> {
    let former = sqlx::query("DELETE FROM correspondent_aliases WHERE correspondent_id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    // A merge can leave more aliases than that: they can be kept or reduced.
    if aliases.len() > MAX_ALIASES && aliases.len() as u64 > former {
        return Err(Error::Validation(format!("{MAX_ALIASES} alias au plus")));
    }
    let taken = other_names(tx, id).await?;
    for raw in aliases {
        let alias = clean_name(raw, 200, "alias")?;
        if let Some(owner) = taken.get(&name_key(&alias)) {
            return Err(Error::Conflict(format!(
                "l'alias « {alias} » désigne déjà le correspondant « {owner} »"
            )));
        }
        sqlx::query(
            "INSERT INTO correspondent_aliases (id, correspondent_id, alias) VALUES ($1, $2, $3)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(&alias)
        .execute(&mut **tx)
        .await
        .map_err(|e| unique_violation(e, "l'alias", &alias))?;
    }
    Ok(())
}

/// Noms et alias des autres correspondants, par clé de comparaison (sans accents,
/// casse ni espaces) : un alias ne peut pas désigner un autre correspondant, sinon la
/// recherche par nom les confondrait (issue #26).
async fn other_names(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<HashMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.name, c.name FROM correspondents c WHERE c.id <> $1
         UNION ALL
         SELECT a.alias, c.name FROM correspondent_aliases a
           JOIN correspondents c ON c.id = a.correspondent_id
         WHERE a.correspondent_id <> $1",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(n, owner)| (name_key(&n), owner))
        .filter(|(k, _)| !k.is_empty())
        .collect())
}

/// Refuse un nom de correspondant qui reprend, à l'identique (sans accents, casse ni
/// espaces), le nom ou un alias d'un autre : « nom trouvé dans le texte » deviendrait
/// ambigu (issue #71, sens inverse de #26).
async fn ensure_name_free(tx: &mut Transaction<'_, Postgres>, id: Uuid, name: &str) -> Result<()> {
    if let Some(owner) = other_names(tx, id).await?.get(&name_key(name)) {
        return Err(Error::Conflict(format!(
            "« {name} » désigne déjà le correspondant « {owner} » (nom ou alias)"
        )));
    }
    Ok(())
}

pub async fn create_correspondent(
    pool: &PgPool,
    input: CorrespondentInput,
) -> Result<Correspondent> {
    let name = clean_name(&input.name, 200, "nom du correspondant")?;
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO correspondents (id, name, notes) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(&name)
        .bind(input.notes.trim())
        .execute(&mut *tx)
        .await
        .map_err(|e| unique_violation(e, "le correspondant", &name))?;
    ensure_name_free(&mut tx, id, &name).await?;
    set_aliases(&mut tx, id, &input.aliases).await?;
    tx.commit().await?;
    get_correspondent(pool, id).await
}

/// Clé de comparaison « à l'identique » d'un nom : sans accents, casse ni espaces.
pub fn name_key(name: &str) -> String {
    fold(name).chars().filter(|c| !c.is_whitespace()).collect()
}

/// Correspondant dont le nom ou un alias est identique à `name` (sans accents,
/// casse ni espaces).
pub async fn find_correspondent_by_name(pool: &PgPool, name: &str) -> Result<Option<Uuid>> {
    let key = name_key(name);
    if key.is_empty() {
        return Ok(None);
    }
    Ok(list_correspondents(pool)
        .await?
        .into_iter()
        .find(|c| {
            std::iter::once(&c.name)
                .chain(&c.aliases)
                .any(|n| name_key(n) == key)
        })
        .map(|c| c.id))
}

/// Retrouve ou crée le correspondant `name` (QR-facture, IA) : un correspondant
/// créé porte la marque « créé automatiquement » et la création est journalisée.
pub async fn ensure_correspondent(
    pool: &PgPool,
    name: &str,
    aliases: &[String],
    origin: &str,
) -> Result<Uuid> {
    if let Some(id) = find_correspondent_by_name(pool, name).await? {
        return Ok(id);
    }
    let name = clean_name(name, 200, "nom du correspondant")?;
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    let created = sqlx::query(
        "INSERT INTO correspondents (id, name, auto_created) VALUES ($1, $2, true)
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(&name)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !created {
        // Créé entre-temps (même nom à la casse près).
        tx.rollback().await?;
        return sqlx::query_scalar("SELECT id FROM correspondents WHERE lower(name) = lower($1)")
            .bind(&name)
            .fetch_one(pool)
            .await
            .map_err(Into::into);
    }
    // Alias qui désignent déjà un autre correspondant (nom ou alias) : ignorés.
    let taken = other_names(&mut tx, id).await?;
    for raw in aliases {
        let Ok(alias) = clean_name(raw, 200, "alias") else {
            continue;
        };
        if taken.contains_key(&name_key(&alias)) {
            continue;
        }
        sqlx::query(
            "INSERT INTO correspondent_aliases (id, correspondent_id, alias) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(&alias)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    crate::audit::record(
        pool,
        &crate::audit::Actor::default(),
        "correspondent.auto_created",
        Some(&id.to_string()),
        serde_json::json!({ "name": name, "origin": origin }),
    )
    .await?;
    Ok(id)
}

pub async fn update_correspondent(
    pool: &PgPool,
    id: Uuid,
    input: CorrespondentInput,
) -> Result<Correspondent> {
    let name = clean_name(&input.name, 200, "nom du correspondant")?;
    let mut tx = pool.begin().await?;
    let n = sqlx::query(
        "UPDATE correspondents SET name = $2, notes = $3, auto_created = false WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(input.notes.trim())
    .execute(&mut *tx)
    .await
    .map_err(|e| unique_violation(e, "le correspondant", &name))?
    .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    ensure_name_free(&mut tx, id, &name).await?;
    set_aliases(&mut tx, id, &input.aliases).await?;
    tx.commit().await?;
    get_correspondent(pool, id).await
}

pub async fn delete_correspondent(pool: &PgPool, id: Uuid) -> Result<()> {
    let n = sqlx::query("DELETE FROM correspondents WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 { Err(Error::NotFound) } else { Ok(()) }
}

/// Fusionne `source` dans `target` : les documents sont réattribués, le nom
/// et les alias de `source` deviennent des alias de `target`.
pub async fn merge_correspondents(
    pool: &PgPool,
    source: Uuid,
    target: Uuid,
) -> Result<Correspondent> {
    if source == target {
        return Err(Error::Validation(
            "impossible de fusionner un correspondant avec lui-même".into(),
        ));
    }
    let src = get_correspondent(pool, source).await?;
    get_correspondent(pool, target).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE documents SET correspondent_id = $2, updated_at = now() WHERE correspondent_id = $1")
        .bind(source)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    // Candidats réattribués aussi, sans toucher à l'état des documents (F-64).
    sqlx::query("UPDATE document_candidates SET correspondent_id = $2 WHERE correspondent_id = $1")
        .bind(source)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE correspondent_aliases SET correspondent_id = $2 WHERE correspondent_id = $1",
    )
    .bind(source)
    .bind(target)
    .execute(&mut *tx)
    .await?;
    crate::sampling::replace_correspondent(&mut tx, source, target).await?;
    // Règles de classement : elles proposent désormais la cible (issue #153).
    sqlx::query("UPDATE rules SET correspondent_id = $2 WHERE correspondent_id = $1")
        .bind(source)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM correspondents WHERE id = $1")
        .bind(source)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO correspondent_aliases (id, correspondent_id, alias) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(target)
    .bind(&src.name)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_correspondent(pool, target).await
}

// --- Étiquettes -------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Tag {
    pub id: Uuid,
    pub name: String,
    pub color: Option<String>,
    /// Étiquette technique (provenance d'un import…) : le garde-fou de
    /// l'auto-confirmation ne la mesure pas (issue #88).
    pub technical: bool,
    /// Famille déduite du nom (partie avant « : »).
    pub family: Option<String>,
    pub document_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TagInput {
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    /// Absente : inchangée (création : non).
    #[serde(default)]
    pub technical: Option<bool>,
}

pub fn tag_family(name: &str) -> Option<String> {
    name.split_once(':')
        .map(|(f, _)| f.trim())
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
}

fn clean_tag(input: &TagInput) -> Result<(String, Option<String>)> {
    // Pas d'espaces autour du séparateur de famille : « Impôts : 2025 » → « Impôts:2025 ».
    let name = clean_name(&input.name, 100, "nom d'étiquette")?;
    let name = match name.split_once(':') {
        Some((f, rest)) => format!("{}:{}", f.trim(), rest.trim()),
        None => name,
    };
    let color = match input
        .color
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        None => None,
        Some(c)
            if c.len() == 7
                && c.starts_with('#')
                && c[1..].bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Some(c.to_lowercase())
        }
        Some(_) => return Err(Error::Validation("couleur : format #rrggbb".into())),
    };
    Ok((name, color))
}

pub async fn list_tags(pool: &PgPool) -> Result<Vec<Tag>> {
    let rows: Vec<(Uuid, String, Option<String>, bool, i64)> = sqlx::query_as(
        "SELECT t.id, t.name, t.color, t.technical,
                (SELECT count(*) FROM document_tags dt JOIN documents d ON d.id = dt.document_id
                 WHERE dt.tag_id = t.id AND d.deleted_at IS NULL)
         FROM tags t ORDER BY lower(t.name)",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, color, technical, document_count)| Tag {
            family: tag_family(&name),
            id,
            name,
            color,
            technical,
            document_count,
        })
        .collect())
}

pub async fn get_tag(pool: &PgPool, id: Uuid) -> Result<Tag> {
    list_tags(pool)
        .await?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or(Error::NotFound)
}

pub async fn create_tag(pool: &PgPool, input: TagInput) -> Result<Tag> {
    let (name, color) = clean_tag(&input)?;
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO tags (id, name, color, technical) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(&name)
        .bind(color)
        .bind(input.technical.unwrap_or(false))
        .execute(pool)
        .await
        .map_err(|e| unique_violation(e, "l'étiquette", &name))?;
    get_tag(pool, id).await
}

pub async fn update_tag(pool: &PgPool, id: Uuid, input: TagInput) -> Result<Tag> {
    let (name, color) = clean_tag(&input)?;
    let n = sqlx::query(
        "UPDATE tags SET name = $2, color = $3, technical = coalesce($4, technical)
         WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(color)
    .bind(input.technical)
    .execute(pool)
    .await
    .map_err(|e| unique_violation(e, "l'étiquette", &name))?
    .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    get_tag(pool, id).await
}

pub async fn delete_tag(pool: &PgPool, id: Uuid) -> Result<()> {
    let n = sqlx::query("DELETE FROM tags WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 { Err(Error::NotFound) } else { Ok(()) }
}

/// Fusionne l'étiquette `source` dans `target` (les documents reçoivent `target`).
pub async fn merge_tags(pool: &PgPool, source: Uuid, target: Uuid) -> Result<Tag> {
    if source == target {
        return Err(Error::Validation(
            "impossible de fusionner une étiquette avec elle-même".into(),
        ));
    }
    get_tag(pool, source).await?;
    get_tag(pool, target).await?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO document_tags (document_id, tag_id)
         SELECT document_id, $2 FROM document_tags WHERE tag_id = $1 ON CONFLICT DO NOTHING",
    )
    .bind(source)
    .bind(target)
    .execute(&mut *tx)
    .await?;
    // Un refus de l'étiquette source ne dit rien de la cible : il disparaît avec elle
    // (issue #155).
    sqlx::query(
        "UPDATE document_candidates SET tag_id = $2
         WHERE tag_id = $1 AND value IS DISTINCT FROM 'false'::jsonb",
    )
    .bind(source)
    .bind(target)
    .execute(&mut *tx)
    .await?;
    crate::sampling::replace_tag(&mut tx, source, target).await?;
    sqlx::query("DELETE FROM tags WHERE id = $1")
        .bind(source)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    get_tag(pool, target).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_de_categorie() {
        assert_eq!(clean_category_description(None).unwrap(), None);
        assert_eq!(clean_category_description(Some("  \n ")).unwrap(), None);
        assert_eq!(
            clean_category_description(Some(" Communication\ncollective,  non nominative "))
                .unwrap(),
            Some("Communication collective, non nominative".into())
        );
        // 300 caractères (et non octets) au plus, après réduction des espaces.
        let max = "é".repeat(CATEGORY_DESCRIPTION_MAX);
        assert_eq!(
            clean_category_description(Some(&format!(" {max}  "))).unwrap(),
            Some(max.clone())
        );
        assert!(matches!(
            clean_category_description(Some(&format!("{max}x"))),
            Err(Error::Validation(_))
        ));
    }

    fn field(kind: FieldKind, options: Value) -> Field {
        Field {
            id: Uuid::nil(),
            name: "Champ".into(),
            kind,
            options,
        }
    }

    #[test]
    fn montants() {
        let f = field(FieldKind::Monetary, json!({"currency": "CHF"}));
        assert_eq!(
            validate_value(&f, &json!("1'234,5")).unwrap(),
            json!("1234.50")
        );
        assert_eq!(validate_value(&f, &json!(12)).unwrap(), json!("12.00"));
        assert_eq!(validate_value(&f, &json!("-0.05")).unwrap(), json!("-0.05"));
        assert_eq!(validate_value(&f, &json!("007.1")).unwrap(), json!("7.10"));
        assert!(validate_value(&f, &json!("12.345")).is_err());
        assert!(validate_value(&f, &json!("abc")).is_err());
        assert_eq!(validate_value(&f, &json!("")).unwrap(), Value::Null);
    }

    #[test]
    fn dates_choix_textes() {
        let d = field(FieldKind::Date, json!({}));
        assert!(validate_value(&d, &json!("2025-02-30")).is_err());
        assert_eq!(
            validate_value(&d, &json!("2025-02-28")).unwrap(),
            json!("2025-02-28")
        );
        let s = field(FieldKind::Select, json!({"choices": ["A", "B"]}));
        assert!(validate_value(&s, &json!("C")).is_err());
        assert_eq!(validate_value(&s, &json!("A")).unwrap(), json!("A"));
        let t = field(FieldKind::Text, json!({}));
        assert_eq!(validate_value(&t, &json!("  x ")).unwrap(), json!("x"));
        assert_eq!(validate_value(&t, &json!("   ")).unwrap(), Value::Null);
        assert!(validate_value(&t, &json!(3)).is_err());
    }

    #[test]
    fn options_des_champs() {
        assert!(normalize_options(FieldKind::Select, &json!({"choices": []})).is_err());
        assert!(normalize_options(FieldKind::Select, &json!({"choices": ["a", "a"]})).is_err());
        assert!(
            normalize_options(FieldKind::Select, &json!({"choices": ["a", "b", "a"]})).is_err()
        );
        assert_eq!(
            normalize_options(FieldKind::Monetary, &json!({})).unwrap(),
            json!({"currency": "CHF"})
        );
        assert!(normalize_options(FieldKind::Monetary, &json!({"currency": "euro"})).is_err());
        assert_eq!(
            normalize_options(FieldKind::Date, &json!({"remind_days": 3})).unwrap(),
            json!({})
        );
        assert_eq!(
            normalize_options(FieldKind::Date, &json!({"deadline": true})).unwrap(),
            json!({"deadline": true, "remind_days": 7})
        );
        assert_eq!(
            normalize_options(
                FieldKind::Date,
                &json!({"deadline": true, "remind_days": 60})
            )
            .unwrap(),
            json!({"deadline": true, "remind_days": 60})
        );
        for bad in [json!(-1), json!(366), json!("7"), json!(1.5)] {
            assert!(
                normalize_options(
                    FieldKind::Date,
                    &json!({"deadline": true, "remind_days": bad})
                )
                .is_err()
            );
        }
    }

    #[test]
    fn familles_d_etiquettes() {
        assert_eq!(tag_family("Impôts:2025").as_deref(), Some("Impôts"));
        assert_eq!(tag_family("Vacances"), None);
        let (n, _) = clean_tag(&TagInput {
            technical: None,
            name: " Impôts : 2025 ".into(),
            color: None,
        })
        .unwrap();
        assert_eq!(n, "Impôts:2025");
        assert!(
            clean_tag(&TagInput {
                technical: None,
                name: "x".into(),
                color: Some("red".into())
            })
            .is_err()
        );
    }
}
