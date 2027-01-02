//! Écriture dans Gedeon : catalogue, documents, références d'origine.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, anyhow, bail};
use chrono::Utc;
use gedeon_core::candidates::{self, Key, New, Source, Val};
use gedeon_core::catalog::{self, Field, FieldKind};
use gedeon_core::storage::{self, StagedFile, Storage};
use gedeon_core::text::fold;
use gedeon_core::{documents, jobs};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::config::CategoryRule;
use crate::mapping::{Folder, Origin};
use crate::plan::{Note, NoteField, Planned};

/// Système d'origine enregistré dans `document_external_refs`.
pub const SYSTEM: &str = "mayan";
/// Provenance des documents importés (colonne `documents.source`).
pub const SOURCE: &str = "mayan";

#[derive(Debug, Default, Clone, Serialize)]
pub struct CatalogCounts {
    pub categories: usize,
    /// Descriptions de catégorie écrites (section `[categories]`).
    pub descriptions: usize,
    pub correspondents: usize,
    pub aliases: usize,
    pub tags: usize,
    pub fields: usize,
    pub folders: usize,
}

/// Gedeon catalogue, by folded name (case and accents ignored). Correspondents are also found
/// by their aliases, with the key of the catalogue (`name_key`), which ignores the spaces too.
#[derive(Default)]
pub struct Catalog {
    pub categories: HashMap<String, Uuid>,
    pub correspondents: HashMap<String, Uuid>,
    pub tags: HashMap<String, Uuid>,
    pub fields: HashMap<String, Field>,
    pub folders: HashMap<String, Uuid>,
    /// Catégories ayant déjà une description.
    pub described: std::collections::HashSet<Uuid>,
}

type NameKey = fn(&str) -> String;

/// How the names of a table of the catalogue are compared.
fn key_of(table: &str) -> NameKey {
    match table {
        "correspondents" => catalog::name_key,
        _ => fold,
    }
}

impl Catalog {
    pub async fn load(pool: &PgPool) -> anyhow::Result<Self> {
        let mut c = Self::default();
        for (table, col, map) in [
            ("categories", "name", &mut c.categories),
            ("correspondents", "name", &mut c.correspondents),
            ("tags", "name", &mut c.tags),
            ("folders", "title", &mut c.folders),
        ] {
            let rows: Vec<(Uuid, String)> = sqlx::query_as(&format!(
                "SELECT id, {col} FROM {table} ORDER BY created_at"
            ))
            .fetch_all(pool)
            .await?;
            let key = key_of(table);
            for (id, name) in rows {
                map.entry(key(&name)).or_insert(id);
            }
        }
        // A correspondent merged into another one is an alias of it: not created again (#403).
        let aliases: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT correspondent_id, alias FROM correspondent_aliases ORDER BY alias",
        )
        .fetch_all(pool)
        .await?;
        for (id, alias) in aliases {
            c.correspondents
                .entry(catalog::name_key(&alias))
                .or_insert(id);
        }
        for f in catalog::list_fields(pool).await? {
            c.fields.entry(fold(&f.name)).or_insert(f);
        }
        c.described = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM categories WHERE description IS NOT NULL",
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        Ok(c)
    }

    /// Éléments du catalogue nécessaires aux documents planifiés et absents de Gedeon,
    /// catégories déclarées dans `[categories]` comprises (avec leur description, si
    /// la catégorie n'en a pas encore).
    pub fn missing(
        &self,
        plans: &[&Planned],
        aliases: &BTreeMap<String, Vec<String>>,
        categories: &BTreeMap<String, CategoryRule>,
    ) -> Missing {
        let mut m = Missing::default();
        let add =
            |list: &mut Vec<String>, map: &HashMap<String, Uuid>, name: &str, key: NameKey| {
                if !map.contains_key(&key(name)) && !list.iter().any(|x| key(x) == key(name)) {
                    list.push(name.to_owned());
                }
            };
        let push = |list: &mut Vec<String>, map: &HashMap<String, Uuid>, name: &str| {
            add(list, map, name, fold);
        };
        for p in plans {
            if let Some(c) = &p.category {
                push(&mut m.categories, &self.categories, c);
            }
            if let Some(c) = &p.correspondent {
                add(
                    &mut m.correspondents,
                    &self.correspondents,
                    c,
                    catalog::name_key,
                );
            }
            for t in &p.tags {
                push(&mut m.tags, &self.tags, t);
            }
            for f in &p.folders {
                if !self.folders.contains_key(&fold(&f.title))
                    && !m.folders.iter().any(|x| fold(&x.title) == fold(&f.title))
                {
                    m.folders.push(f.clone());
                }
            }
            for f in &p.fields {
                if !self.fields.contains_key(&fold(&f.name))
                    && !m.fields.iter().any(|(n, _)| fold(n) == fold(&f.name))
                {
                    m.fields.push((f.name.clone(), f.kind));
                }
            }
            for n in &p.review {
                if n.field == NoteField::Category
                    && let Some(c) = &n.proposed
                {
                    push(&mut m.categories, &self.categories, c);
                }
                if n.field == NoteField::Correspondent
                    && let Some(c) = &n.proposed
                {
                    add(
                        &mut m.correspondents,
                        &self.correspondents,
                        c,
                        catalog::name_key,
                    );
                }
            }
        }
        for (name, rule) in categories {
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            push(&mut m.categories, &self.categories, &name);
            // Description déjà validée au chargement du fichier.
            let description = catalog::clean_category_description(rule.description.as_deref())
                .ok()
                .flatten();
            let described = self
                .categories
                .get(&fold(&name))
                .is_some_and(|id| self.described.contains(id));
            if let Some(d) = description
                && !described
            {
                m.descriptions.push((name, d));
            }
        }
        for (canonical, variants) in aliases {
            for v in variants {
                if fold(v) != fold(canonical) {
                    m.aliases.push((canonical.clone(), v.clone()));
                }
            }
        }
        m
    }

    /// Crée les éléments manquants (une seule transaction).
    pub async fn create(&mut self, pool: &PgPool, m: &Missing) -> anyhow::Result<CatalogCounts> {
        let mut counts = CatalogCounts::default();
        let mut tx = pool.begin().await?;
        for (table, list, map, counter) in [
            (
                "categories",
                &m.categories,
                &mut self.categories,
                &mut counts.categories,
            ),
            (
                "correspondents",
                &m.correspondents,
                &mut self.correspondents,
                &mut counts.correspondents,
            ),
            ("tags", &m.tags, &mut self.tags, &mut counts.tags),
        ] {
            let key = key_of(table);
            for name in list {
                let id = Uuid::now_v7();
                let inserted = sqlx::query(&format!(
                    "INSERT INTO {table} (id, name) VALUES ($1, $2) ON CONFLICT DO NOTHING"
                ))
                .bind(id)
                .bind(name)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                let id = if inserted == 1 {
                    *counter += 1;
                    id
                } else {
                    sqlx::query_scalar(&format!(
                        "SELECT id FROM {table} WHERE lower(name) = lower($1)"
                    ))
                    .bind(name)
                    .fetch_one(&mut *tx)
                    .await?
                };
                map.insert(key(name), id);
            }
        }
        // Description écrite seulement là où il n'y en a pas encore : celle saisie dans
        // Gedeon l'emporte, et une nouvelle exécution ne change rien.
        for (name, description) in &m.descriptions {
            let Some(id) = self.categories.get(&fold(name)).copied() else {
                continue;
            };
            let n = sqlx::query(
                "UPDATE categories SET description = $2 WHERE id = $1 AND description IS NULL",
            )
            .bind(id)
            .bind(description)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if n == 1 {
                self.described.insert(id);
                counts.descriptions += 1;
            }
        }
        for f in &m.folders {
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO folders (id, title, folder_date) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(&f.title)
                .bind(f.date)
                .execute(&mut *tx)
                .await?;
            self.folders.insert(fold(&f.title), id);
            counts.folders += 1;
        }
        for (name, kind) in &m.fields {
            let id = Uuid::now_v7();
            let options = if *kind == FieldKind::Monetary {
                json!({ "currency": "CHF" })
            } else {
                json!({})
            };
            sqlx::query(
                "INSERT INTO custom_fields (id, name, kind, options) VALUES ($1, $2, $3, $4)",
            )
            .bind(id)
            .bind(name)
            .bind(kind)
            .bind(&options)
            .execute(&mut *tx)
            .await?;
            self.fields.insert(
                fold(name),
                Field {
                    id,
                    name: name.clone(),
                    kind: *kind,
                    options,
                },
            );
            counts.fields += 1;
        }
        // Noms et alias existants, par clé de comparaison (sans accents, casse ni
        // espaces) : un alias qui désigne déjà un correspondant est ignoré, comme dans
        // le catalogue (issue #71).
        let existing: Vec<(String, Uuid)> = sqlx::query_as(
            "SELECT name, id FROM correspondents
             UNION ALL SELECT alias, correspondent_id FROM correspondent_aliases",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut taken: HashMap<String, Uuid> = existing
            .into_iter()
            .map(|(n, id)| (catalog::name_key(&n), id))
            .collect();
        for (canonical, alias) in &m.aliases {
            let Some(cid) = self
                .correspondents
                .get(&catalog::name_key(canonical))
                .copied()
            else {
                continue;
            };
            let key = catalog::name_key(alias);
            if key.is_empty() || taken.contains_key(&key) {
                continue;
            }
            taken.insert(key, cid);
            let n = sqlx::query(
                "INSERT INTO correspondent_aliases (id, correspondent_id, alias)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(Uuid::now_v7())
            .bind(cid)
            .bind(alias)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            counts.aliases += usize::try_from(n).unwrap_or(0);
        }
        tx.commit().await?;
        Ok(counts)
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Missing {
    pub categories: Vec<String>,
    pub correspondents: Vec<String>,
    pub tags: Vec<String>,
    pub folders: Vec<Folder>,
    pub fields: Vec<(String, FieldKind)>,
    #[serde(skip)]
    pub aliases: Vec<(String, String)>,
    /// Catégorie → description à écrire.
    #[serde(skip)]
    pub descriptions: Vec<(String, String)>,
}

impl Missing {
    pub fn counts(&self) -> CatalogCounts {
        CatalogCounts {
            categories: self.categories.len(),
            descriptions: self.descriptions.len(),
            correspondents: self.correspondents.len(),
            aliases: self.aliases.len(),
            tags: self.tags.len(),
            fields: self.fields.len(),
            folders: self.folders.len(),
        }
    }
}

/// État d'un groupe Mayan vis-à-vis de Gedeon.
pub enum Existing {
    /// Rien n'a encore été importé.
    New,
    /// Tous les documents du groupe sont déjà importés.
    Done,
    /// Une partie est importée (ou le fichier est déjà dans Gedeon) : on complète.
    Complete(Uuid),
    /// Importé puis supprimé définitivement dans Gedeon : ignoré.
    Deleted,
}

/// Références déjà enregistrées : identifiant Mayan → document Gedeon (None : purgé).
pub async fn known_refs(pool: &PgPool) -> anyhow::Result<HashMap<i64, Option<Uuid>>> {
    let rows: Vec<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT external_id, document_id FROM document_external_refs WHERE system = $1",
    )
    .bind(SYSTEM)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, doc)| id.parse().ok().map(|id| (id, doc)))
        .collect())
}

pub async fn existing(
    pool: &PgPool,
    refs: &HashMap<i64, Option<Uuid>>,
    p: &Planned,
) -> anyhow::Result<Existing> {
    let known: Vec<Option<Uuid>> = p
        .mayan_ids
        .iter()
        .filter_map(|id| refs.get(id).copied())
        .collect();
    if let Some(doc) = known.iter().flatten().next() {
        return Ok(if known.len() == p.mayan_ids.len() {
            Existing::Done
        } else {
            Existing::Complete(*doc)
        });
    }
    if !known.is_empty() {
        return Ok(Existing::Deleted);
    }
    let sha = hex(&p.checksum).ok_or_else(|| anyhow!("empreinte invalide"))?;
    // Not a document in the trash: the Mayan document would disappear with it when the trash is
    // purged, and later runs would ignore it (#332).
    let doc: Option<Uuid> = sqlx::query_scalar(
        "SELECT f.document_id FROM document_files f JOIN documents d ON d.id = f.document_id
         WHERE f.sha256 = $1 AND d.deleted_at IS NULL ORDER BY d.created_at LIMIT 1",
    )
    .bind(&sha)
    .fetch_optional(pool)
    .await?;
    Ok(doc.map_or(Existing::New, Existing::Complete))
}

pub fn hex(s: &str) -> Option<Vec<u8>> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    (0..32)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

async fn add_refs(
    tx: &mut Transaction<'_, Postgres>,
    document_id: Uuid,
    ids: &[i64],
) -> anyhow::Result<()> {
    for id in ids {
        sqlx::query(
            "INSERT INTO document_external_refs (system, external_id, document_id)
             VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
        )
        .bind(SYSTEM)
        .bind(id.to_string())
        .bind(document_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn add_tags_and_folders(
    tx: &mut Transaction<'_, Postgres>,
    cat: &Catalog,
    document_id: Uuid,
    p: &Planned,
) -> anyhow::Result<()> {
    for t in &p.tags {
        if let Some(tag) = cat.tags.get(&fold(t)) {
            sqlx::query("INSERT INTO document_tags (document_id, tag_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(document_id)
                .bind(tag)
                .execute(&mut **tx)
                .await?;
        }
    }
    for f in &p.folders {
        if let Some(folder) = cat.folders.get(&fold(&f.title)) {
            sqlx::query(
                "INSERT INTO folder_documents (folder_id, document_id, position)
                 SELECT $1, $2, coalesce(max(position) + 1, 0) FROM folder_documents WHERE folder_id = $1
                 ON CONFLICT DO NOTHING",
            )
            .bind(folder)
            .bind(document_id)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

/// Complète un document existant : références, étiquettes et dossiers.
pub async fn complete(
    pool: &PgPool,
    storage: &Storage,
    cat: &Catalog,
    document_id: Uuid,
    p: &Planned,
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    add_refs(&mut tx, document_id, &p.mayan_ids).await?;
    add_tags_and_folders(&mut tx, cat, document_id, p).await?;
    let status: documents::Status =
        sqlx::query_scalar("SELECT status FROM documents WHERE id = $1")
            .bind(document_id)
            .fetch_one(&mut *tx)
            .await?;
    if status != documents::Status::Confirmed {
        let confidence = import_confidence(pool).await?;
        candidates::add(
            &mut tx,
            document_id,
            &tag_candidates(cat, p, Source::Import, confidence),
        )
        .await?;
    }
    tx.commit().await?;
    documents::sync_metadata(pool, storage, document_id).await?;
    Ok(())
}

/// Confiance des valeurs de Mayan : celle de l'import, réglée dans Gedeon (75 % par
/// défaut, F-64).
async fn import_confidence(pool: &PgPool) -> anyhow::Result<f32> {
    Ok(candidates::pct(
        candidates::settings(pool).await?.conf_import,
    ))
}

/// Confiance de la date de création Mayan (`date_fallback = "created"`), plus faible
/// que celle des autres valeurs importées : elle concorde souvent avec la date du
/// document, mais pas toujours (imports en masse). Elle confirme une date lue dans le
/// texte sans la bloquer (F-64).
const CREATED_DATE_CONFIDENCE: f32 = 0.5;

/// Confiance d'une date importée selon sa provenance ; jamais au-dessus de l'import.
fn date_confidence(origin: Option<Origin>, import: f32) -> f32 {
    match origin {
        Some(Origin::Created) => import.min(CREATED_DATE_CONFIDENCE),
        _ => import,
    }
}

fn tag_candidates(cat: &Catalog, p: &Planned, source: Source, confidence: f32) -> Vec<New> {
    p.tags
        .iter()
        .filter_map(|t| cat.tags.get(&fold(t)))
        .map(|tag| {
            New::new(
                Key::Tag(*tag),
                Val::Tag(true),
                source,
                "migration",
                confidence,
            )
        })
        .collect()
}

/// Valeur proposée d'un écart : candidat importé.
fn review_candidate(note: &Value, confidence: f32) -> Option<New> {
    let proposed = note.get("proposed")?;
    let message = note.get("message").and_then(Value::as_str).unwrap_or("");
    let (key, value) = match note.get("field")?.as_str()? {
        "category_id" => (Key::Category, Val::Id(proposed.as_str()?.parse().ok()?)),
        "correspondent_id" => (
            Key::Correspondent,
            Val::Id(proposed.as_str()?.parse().ok()?),
        ),
        "document_date" => (Key::Date, Val::Date(proposed.as_str()?.parse().ok()?)),
        _ => return None,
    };
    Some(New::new(key, value, Source::Import, "migration", confidence).because(message))
}

/// Conflit au format des candidats (identifiants plutôt que noms).
fn review_json(cat: &Catalog, n: &Note) -> Value {
    let id_of = |map: &HashMap<String, Uuid>, v: &Option<String>, key: NameKey| {
        v.as_ref()
            .and_then(|v| map.get(&key(v)))
            .map(|id| json!(id))
            .unwrap_or(Value::Null)
    };
    match n.field {
        NoteField::Category => json!({
            "field": "category_id",
            "current": id_of(&cat.categories, &n.current, fold),
            "proposed": id_of(&cat.categories, &n.proposed, fold),
            "message": n.message,
        }),
        NoteField::Correspondent => json!({
            "field": "correspondent_id",
            "current": id_of(&cat.correspondents, &n.current, catalog::name_key),
            "proposed": id_of(&cat.correspondents, &n.proposed, catalog::name_key),
            "message": n.message,
        }),
        NoteField::Date => json!({
            "field": "document_date",
            "current": n.current,
            "proposed": n.proposed,
            "message": n.message,
        }),
        NoteField::Info => json!({ "field": "migration", "message": n.message }),
    }
}

/// Crée le document Gedeon à partir du fichier téléchargé et du plan.
pub async fn create(
    pool: &PgPool,
    storage: &Storage,
    cat: &Catalog,
    p: &mut Planned,
    staged: StagedFile,
    text: &str,
) -> anyhow::Result<Uuid> {
    let file = p.primary.file.clone().context("aucun fichier")?;
    if to_hex(&staged.sha256) != p.checksum {
        staged.discard().await;
        bail!("le fichier reçu ne correspond pas à l'empreinte annoncée par Mayan");
    }
    if staged.size == 0 {
        staged.discard().await;
        bail!("fichier vide");
    }
    let name = if file.filename.trim().is_empty() {
        format!("mayan-{}", p.primary.id)
    } else {
        file.filename.clone()
    };
    let Some((mime, ext)) = storage::detect_mime(&staged.head, staged.text, &name) else {
        staged.discard().await;
        bail!("type de fichier non pris en charge ({})", file.mimetype);
    };
    if let Err(reason) = storage::check_type_size(mime, staged.size) {
        staged.discard().await;
        bail!("{reason}");
    }

    // Champs : valeurs validées avant toute écriture (les refus deviennent des écarts).
    let mut values = Vec::new();
    for f in &p.fields {
        let Some(field) = cat.fields.get(&fold(&f.name)) else {
            continue;
        };
        match catalog::validate_value(field, &json!(f.value)) {
            Ok(Value::Null) => {}
            Ok(v) => values.push((field.id, v)),
            Err(e) => p.review.push(Note {
                field: NoteField::Info,
                current: None,
                proposed: None,
                message: format!("valeur « {} » refusée : {e}", f.value),
            }),
        }
    }
    let confidence = import_confidence(pool).await?;
    let review: Vec<Value> = p.review.iter().map(|n| review_json(cat, n)).collect();
    // Remarques sans valeur proposée (date aberrante, valeur refusée…) : gardées dans
    // les notes du document (plus d'écran des écarts, F-64).
    let info: Vec<&str> = p
        .review
        .iter()
        .filter(|n| n.field == NoteField::Info)
        .map(|n| n.message.as_str())
        .collect();
    let notes = if info.is_empty() {
        p.notes.clone()
    } else {
        [p.notes.trim(), &format!("Migration : {}", info.join(" ; "))]
            .into_iter()
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    };

    let id = Uuid::now_v7();
    let created = p.primary.created;
    let rel = Storage::document_rel_dir(id, created);
    let stored = storage::stored_name(0, &name, ext);
    let size = i64::try_from(staged.size).unwrap_or(i64::MAX);
    let sha = staged.sha256;
    let charset = (mime == "text/plain")
        .then_some(staged.text)
        .flatten()
        .map(gedeon_core::plaintext::Charset::name);
    let category = p
        .category
        .as_ref()
        .and_then(|c| cat.categories.get(&fold(c)));
    let correspondent = p
        .correspondent
        .as_ref()
        .and_then(|c| cat.correspondents.get(&catalog::name_key(c)));

    storage.commit(staged, &rel, &stored).await?;
    let result = async {
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO documents (id, title, category_id, correspondent_id, document_date, notes,
                status, content, storage_path, source, created_at, updated_at, title_source)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 'import')",
        )
        .bind(id)
        .bind(&p.title)
        .bind(category)
        .bind(correspondent)
        .bind(p.date)
        .bind(&notes)
        .bind(documents::Status::Unconfirmed)
        .bind(text)
        .bind(&rel)
        .bind(SOURCE)
        .bind(created)
        .bind(Utc::now())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO document_files (id, document_id, position, original_name, stored_name,
                mime_type, size, sha256, text_content, created_at, charset)
             VALUES ($1, $2, 0, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(name.chars().take(255).collect::<String>())
        .bind(&stored)
        .bind(mime)
        .bind(size)
        .bind(sha.as_slice())
        .bind(text)
        .bind(created)
        .bind(charset)
        .execute(&mut *tx)
        .await?;
        for (field_id, value) in &values {
            sqlx::query("INSERT INTO document_field_values (document_id, field_id, value) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(field_id)
                .bind(value)
                .execute(&mut *tx)
                .await?;
        }
        add_tags_and_folders(&mut tx, cat, id, p).await?;
        add_refs(&mut tx, id, &p.mayan_ids).await?;
        // Valeurs de Mayan : candidats importés (F-64), valeurs en conflit comprises.
        // L'état du document est calculé après sa lecture par Gedeon (OCR, règles,
        // IA par l'appel direct, comme toute arrivée).
        let source = Source::Import;
        let mut found = Vec::new();
        if let Some(c) = category {
            found.push(New::new(Key::Category, Val::Id(*c), source, "migration", confidence));
        }
        if let Some(c) = correspondent {
            found.push(New::new(Key::Correspondent, Val::Id(*c), source, "migration", confidence));
        }
        if let Some(d) = p.date {
            let conf = date_confidence(p.date_origin, confidence);
            found.push(New::new(Key::Date, Val::Date(d), source, "migration", conf));
        }
        for (field_id, value) in &values {
            found.push(New::new(
                Key::Custom(*field_id),
                Val::Json(value.clone()),
                source,
                "migration",
                confidence,
            ));
        }
        found.extend(tag_candidates(cat, p, source, confidence));
        found.extend(review.iter().filter_map(|n| review_candidate(n, confidence)));
        candidates::add(&mut tx, id, &found).await?;
        // Ré-OCR en tâche de fond : le texte de Gedeon remplacera celui de Mayan.
        jobs::enqueue(&mut *tx, jobs::PROCESS_DOCUMENT, id, jobs::PRIORITY_BACKGROUND).await?;
        tx.commit().await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = result {
        documents::discard_failed_creation(pool, storage, id, &rel)
            .await
            .ok();
        return Err(e);
    }
    documents::sync_metadata(pool, storage, id).await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_de_creation_a_confiance_reduite() {
        assert_eq!(date_confidence(Some(Origin::Created), 0.75), 0.5);
        assert_eq!(date_confidence(Some(Origin::Title), 0.75), 0.75);
        assert_eq!(date_confidence(Some(Origin::Metadata), 0.75), 0.75);
        assert_eq!(date_confidence(None, 0.75), 0.75);
        // Jamais au-dessus de la confiance de l'import.
        assert_eq!(date_confidence(Some(Origin::Created), 0.4), 0.4);
    }
}
