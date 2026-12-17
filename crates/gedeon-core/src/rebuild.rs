//! Reconstruction de la base à partir de l'arborescence des documents
//! (`documents/AAAA/MM/<id>/metadata.json`), en cas de perte de la base sans
//! sauvegarde exploitable.
//!
//! Sont reconstruits : documents, fichiers, catégories, correspondants, étiquettes,
//! champs et leurs valeurs, dossiers (titre seulement), envois, liens, identifiants d'origine. Sont perdus : comptes
//! (à recréer), alias, règles, sources, couleurs d'étiquettes, champs requis par
//! catégorie, dates et notes des dossiers, journal. Le texte est réextrait en tâche
//! de fond.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::storage::Storage;
use crate::{Error, Result, candidates, jobs};

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub documents: u64,
    pub files: u64,
    pub categories: u64,
    pub correspondents: u64,
    pub tags: u64,
    pub fields: u64,
    pub folders: u64,
    pub links: u64,
    /// Problèmes rencontrés (dossier ignoré, fichier manquant…).
    pub warnings: Vec<String>,
}

#[derive(Deserialize)]
struct Meta {
    format: String,
    id: Uuid,
    title: String,
    status: String,
    category: Option<String>,
    correspondent: Option<String>,
    document_date: Option<NaiveDate>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    fields: Vec<MetaField>,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    folders: Vec<MetaFolder>,
    /// Envoi (issue #4) ; absent des fichiers écrits avant.
    #[serde(default)]
    shipment: Option<Uuid>,
    #[serde(default)]
    links: Vec<MetaLink>,
    files: Vec<MetaFile>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    external_refs: Vec<crate::documents::ExternalRef>,
    /// Origine du titre (issue #91) ; absente des fichiers écrits avant.
    #[serde(default)]
    title_source: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
    /// Confirmation humaine (F-64) ; absente des fichiers écrits avant.
    #[serde(default)]
    confirmed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    confirmed_by: Option<String>,
    /// Origine et score de chaque valeur retenue.
    #[serde(default)]
    values: MetaValues,
}

#[derive(Deserialize, Default)]
struct MetaValues {
    category: Option<Provenance>,
    correspondent: Option<Provenance>,
    document_date: Option<Provenance>,
    #[serde(default)]
    tags: HashMap<String, Provenance>,
    #[serde(default)]
    fields: HashMap<String, Provenance>,
}

#[derive(Deserialize, Clone)]
struct Provenance {
    origin: String,
    score: f64,
}

/// Candidat reconstitué d'une valeur retenue : son origine et son score, sinon
/// `fallback` (fichier écrit avant F-64).
fn candidate(
    key: candidates::Key,
    value: candidates::Val,
    p: Option<&Provenance>,
    fallback: (candidates::Source, f32),
) -> candidates::New {
    let (source, confidence) = p
        .and_then(|p| {
            #[allow(clippy::cast_possible_truncation)]
            let c = (p.score / 100.0).clamp(0.0, 1.0) as f32;
            candidates::Source::from_origin(&p.origin).map(|s| (s, c))
        })
        .unwrap_or(fallback);
    candidates::New::new(key, value, source, "rebuild", confidence)
}

#[derive(Deserialize)]
struct MetaField {
    name: String,
    kind: String,
    value: Value,
}

#[derive(Deserialize)]
struct MetaFolder {
    id: Uuid,
    title: String,
}

#[derive(Deserialize)]
struct MetaLink {
    document_id: Uuid,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
struct MetaFile {
    id: Option<Uuid>,
    name: String,
    ocr_name: Option<String>,
    page_count: Option<i32>,
    original_name: String,
    mime_type: String,
    size: i64,
    sha256: String,
    /// Texte relu par l'IA et validé, par numéro de page du fichier.
    #[serde(default)]
    reread: BTreeMap<String, Value>,
}

/// Texte relu restauré : numéros de page valides et textes seulement (au plus la
/// taille d'une page relue raisonnable), le reste est ignoré.
fn reread_of(f: &MetaFile) -> (Value, usize) {
    let mut out = serde_json::Map::new();
    let mut dropped = 0;
    for (page, text) in &f.reread {
        let valid_page = page.parse::<u32>().is_ok_and(|n| {
            n >= 1
                && f.page_count.is_none_or(|c| i64::from(n) <= i64::from(c))
                && *page == n.to_string()
        });
        match text.as_str() {
            Some(t) if valid_page && t.len() <= 200_000 => {
                out.insert(page.clone(), Value::String(t.to_owned()));
            }
            _ => dropped += 1,
        }
    }
    (Value::Object(out), dropped)
}

/// États reconnus, et anciens états (avant F-64) convertis.
fn status_of(s: &str) -> &'static str {
    match s {
        "confirmed" | "filed" => "confirmed",
        "auto" => "auto",
        "sample" => "sample",
        _ => "unconfirmed",
    }
}
const FIELD_KINDS: &[&str] = &["text", "number", "monetary", "date", "select", "boolean"];

/// Catalogue reconstruit au fil des documents (noms insensibles à la casse).
#[derive(Default)]
struct Catalog {
    categories: HashMap<String, Uuid>,
    correspondents: HashMap<String, Uuid>,
    tags: HashMap<String, Uuid>,
    fields: HashMap<String, (Uuid, String)>,
    choices: HashMap<Uuid, Vec<String>>,
    folders: HashMap<Uuid, ()>,
    shipments: std::collections::HashSet<Uuid>,
}

async fn named(
    tx: &mut Transaction<'_, Postgres>,
    map: &mut HashMap<String, Uuid>,
    table: &str,
    name: &str,
    counter: &mut u64,
) -> Result<Uuid> {
    let key = name.to_lowercase();
    if let Some(id) = map.get(&key) {
        return Ok(*id);
    }
    let id = Uuid::now_v7();
    sqlx::query(&format!("INSERT INTO {table} (id, name) VALUES ($1, $2)"))
        .bind(id)
        .bind(name)
        .execute(&mut **tx)
        .await?;
    map.insert(key, id);
    *counter += 1;
    Ok(id)
}

fn hex(s: &str) -> Option<Vec<u8>> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    (0..32)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

/// Dossiers `AAAA/MM/<uuid>` présents sous `documents/`.
fn document_dirs(root: &Path) -> Result<Vec<(String, Uuid)>> {
    let mut out = Vec::new();
    let read = |p: &Path| -> Result<Vec<std::fs::DirEntry>> {
        let mut v: Vec<_> = std::fs::read_dir(p)?.filter_map(|e| e.ok()).collect();
        v.sort_by_key(|e| e.file_name());
        Ok(v)
    };
    if !root.is_dir() {
        return Ok(out);
    }
    for y in read(root)? {
        let yn = y.file_name().to_string_lossy().into_owned();
        if yn.len() != 4 || !yn.bytes().all(|b| b.is_ascii_digit()) || !y.path().is_dir() {
            continue;
        }
        for m in read(&y.path())? {
            let mn = m.file_name().to_string_lossy().into_owned();
            if mn.len() != 2 || !mn.bytes().all(|b| b.is_ascii_digit()) || !m.path().is_dir() {
                continue;
            }
            for d in read(&m.path())? {
                let dn = d.file_name().to_string_lossy().into_owned();
                if let (Ok(id), true) = (Uuid::parse_str(&dn), d.path().is_dir()) {
                    out.push((format!("{yn}/{mn}/{dn}"), id));
                }
            }
        }
    }
    Ok(out)
}

/// Reconstruit la base depuis l'arborescence. La base ne doit contenir ni document
/// ni dossier (un compte administrateur et le catalogue initial peuvent exister).
pub async fn rebuild(pool: &PgPool, storage: &Storage, data_dir: &Path) -> Result<Report> {
    // Valeurs importées sans origine connue : confiance réglée de l'import.
    let import_conf = candidates::pct(candidates::settings(pool).await?.conf_import);
    for t in ["documents", "folders"] {
        let used: bool = sqlx::query_scalar(&format!("SELECT EXISTS (SELECT 1 FROM {t})"))
            .fetch_one(pool)
            .await?;
        if used {
            return Err(Error::Validation(format!(
                "la base contient déjà des données (table {t}) : la reconstruction se fait dans une base neuve"
            )));
        }
    }
    let root = data_dir.join("documents");
    let dirs = tokio::task::spawn_blocking(move || document_dirs(&root)).await??;

    let mut report = Report::default();
    // Catalogue existant (catalogue initial, éléments créés à la main) : réutilisé.
    let mut cat = Catalog::default();
    for (table, map) in [
        ("categories", &mut cat.categories),
        ("correspondents", &mut cat.correspondents),
        ("tags", &mut cat.tags),
    ] {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(&format!("SELECT id, name FROM {table}"))
            .fetch_all(pool)
            .await?;
        map.extend(rows.into_iter().map(|(id, n)| (n.to_lowercase(), id)));
    }
    let rows: Vec<(Uuid, String, String)> =
        sqlx::query_as("SELECT id, name, kind::text FROM custom_fields")
            .fetch_all(pool)
            .await?;
    cat.fields.extend(
        rows.into_iter()
            .map(|(id, n, k)| (n.to_lowercase(), (id, k))),
    );
    let choices: Vec<(Uuid, Option<Value>)> =
        sqlx::query_as("SELECT id, options -> 'choices' FROM custom_fields WHERE kind = 'select'")
            .fetch_all(pool)
            .await?;
    for (id, v) in choices {
        let list: Vec<String> = v
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        cat.choices.insert(id, list);
    }
    let mut links: Vec<(Uuid, Uuid, String)> = Vec::new();
    let mut tx = pool.begin().await?;
    for (rel, dir_id) in dirs {
        let dir = storage.document_dir(&rel)?;
        let raw = match tokio::fs::read(dir.join("metadata.json")).await {
            Ok(r) => r,
            Err(_) => {
                report
                    .warnings
                    .push(format!("{rel} : metadata.json absent, dossier ignoré"));
                continue;
            }
        };
        let meta: Meta = match serde_json::from_slice(&raw) {
            Ok(m) => m,
            Err(e) => {
                report.warnings.push(format!(
                    "{rel} : metadata.json illisible ({e}), dossier ignoré"
                ));
                continue;
            }
        };
        if meta.format != "gedeon-metadata/1" || meta.id != dir_id {
            report
                .warnings
                .push(format!("{rel} : métadonnées incohérentes, dossier ignoré"));
            continue;
        }
        let status = status_of(&meta.status);
        // Valeurs sans origine connue (fichier antérieur à F-64) : humaines si le
        // document est confirmé ou n'a pas été importé, importées sinon.
        let fallback = if status != "confirmed" && !meta.external_refs.is_empty() {
            (candidates::Source::Import, import_conf)
        } else {
            (candidates::Source::Human, 1.0)
        };
        let mut found: Vec<candidates::New> = Vec::new();
        let title: String = meta.title.trim().chars().take(300).collect();
        let title = if title.is_empty() {
            "Document".to_owned()
        } else {
            title
        };
        let category = match meta
            .category
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            Some(n) => Some(
                named(
                    &mut tx,
                    &mut cat.categories,
                    "categories",
                    n,
                    &mut report.categories,
                )
                .await?,
            ),
            None => None,
        };
        let correspondent = match meta
            .correspondent
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            Some(n) => Some(
                named(
                    &mut tx,
                    &mut cat.correspondents,
                    "correspondents",
                    n,
                    &mut report.correspondents,
                )
                .await?,
            ),
            None => None,
        };

        // Fichiers présents sur disque uniquement.
        let mut files = Vec::new();
        for f in &meta.files {
            let ok_name = |n: &str| !n.is_empty() && !n.contains('/') && !n.starts_with('.');
            if !ok_name(&f.name) {
                report
                    .warnings
                    .push(format!("{rel} : nom de fichier refusé « {} »", f.name));
                continue;
            }
            let Some(sha) = hex(&f.sha256) else {
                report
                    .warnings
                    .push(format!("{rel}/{} : empreinte invalide", f.name));
                continue;
            };
            if !tokio::fs::try_exists(dir.join(&f.name))
                .await
                .unwrap_or(false)
            {
                report
                    .warnings
                    .push(format!("{rel}/{} : fichier manquant", f.name));
                continue;
            }
            // Type redétecté d'après le contenu : celui de metadata.json n'est pas cru
            // sur parole (fichier modifié, archive forgée).
            let Some((mime, charset)) = sniff(&dir.join(&f.name), &f.original_name).await else {
                report.warnings.push(format!(
                    "{rel}/{} : type de fichier non reconnu, fichier ignoré",
                    f.name
                ));
                continue;
            };
            if mime != f.mime_type {
                report.warnings.push(format!(
                    "{rel}/{} : type « {} » corrigé en « {mime} » d'après le contenu",
                    f.name, f.mime_type
                ));
            }
            let ocr = match &f.ocr_name {
                Some(o)
                    if ok_name(o) && tokio::fs::try_exists(dir.join(o)).await.unwrap_or(false) =>
                {
                    Some(o.clone())
                }
                _ => None,
            };
            files.push((f, sha, ocr, mime, charset));
        }
        if files.is_empty() {
            report
                .warnings
                .push(format!("{rel} : aucun fichier, document ignoré"));
            continue;
        }

        // Origine du titre : celle du fichier, sinon déduite avec prudence.
        let title_source = meta
            .title_source
            .as_deref()
            .and_then(crate::titles::Source::parse)
            .unwrap_or_else(|| {
                crate::titles::infer(
                    &title,
                    meta.files.first().map(|f| f.original_name.as_str()),
                    meta.source.as_deref() == Some("mayan") || !meta.external_refs.is_empty(),
                )
            });
        sqlx::query(
            "INSERT INTO documents (id, title, category_id, correspondent_id, document_date, notes,
                status, storage_path, source, created_at, updated_at, deleted_at, title_source)
             VALUES ($1, $2, $3, $4, $5, $6, $7::document_status, $8, $9, $10, $11, $12, $13)",
        )
        .bind(meta.id)
        .bind(&title)
        .bind(category)
        .bind(correspondent)
        .bind(meta.document_date)
        .bind(&meta.notes)
        .bind(status)
        .bind(&rel)
        .bind(meta.source.as_deref().unwrap_or("upload"))
        .bind(meta.created_at)
        .bind(meta.updated_at)
        .bind(meta.deleted_at)
        .bind(title_source.as_str())
        .execute(&mut *tx)
        .await?;
        report.documents += 1;
        if status == "confirmed" {
            sqlx::query(
                "UPDATE documents SET confirmed_at = coalesce($2, updated_at), confirmed_by_name = $3,
                     confirmed_by = (SELECT id FROM users WHERE lower(username) = lower($3))
                 WHERE id = $1",
            )
            .bind(meta.id)
            .bind(meta.confirmed_at)
            .bind(meta.confirmed_by.as_deref())
            .execute(&mut *tx)
            .await?;
        }
        if let Some(c) = category {
            found.push(candidate(
                candidates::Key::Category,
                candidates::Val::Id(c),
                meta.values.category.as_ref(),
                fallback,
            ));
        }
        if let Some(c) = correspondent {
            found.push(candidate(
                candidates::Key::Correspondent,
                candidates::Val::Id(c),
                meta.values.correspondent.as_ref(),
                fallback,
            ));
        }
        if let Some(d) = meta.document_date {
            found.push(candidate(
                candidates::Key::Date,
                candidates::Val::Date(d),
                meta.values.document_date.as_ref(),
                fallback,
            ));
        }
        if let Some(sh) = meta.shipment {
            if cat.shipments.insert(sh) {
                sqlx::query("INSERT INTO shipments (id) VALUES ($1)")
                    .bind(sh)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("UPDATE documents SET shipment_id = $2 WHERE id = $1")
                .bind(meta.id)
                .bind(sh)
                .execute(&mut *tx)
                .await?;
        }
        for r in &meta.external_refs {
            sqlx::query(
                "INSERT INTO document_external_refs (system, external_id, document_id, imported_at)
                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(&r.system)
            .bind(&r.external_id)
            .bind(meta.id)
            .bind(meta.created_at)
            .execute(&mut *tx)
            .await?;
        }

        for (pos, (f, sha, ocr, mime, charset)) in files.into_iter().enumerate() {
            let id = f.id.unwrap_or_else(Uuid::now_v7);
            let thumb = tokio::fs::try_exists(storage.thumbnail_path(id))
                .await
                .unwrap_or(false);
            let (reread, dropped) = reread_of(f);
            if dropped > 0 {
                report.warnings.push(format!(
                    "{rel}/{} : {dropped} page(s) relue(s) illisible(s), ignorée(s)",
                    f.name
                ));
            }
            sqlx::query(
                "INSERT INTO document_files (id, document_id, position, original_name, stored_name,
                    mime_type, size, sha256, created_at, ocr_name, page_count, has_thumbnail, reread,
                    charset)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
            )
            .bind(id)
            .bind(meta.id)
            .bind(i32::try_from(pos).unwrap_or(i32::MAX))
            .bind(&f.original_name)
            .bind(&f.name)
            .bind(mime)
            .bind(f.size)
            .bind(sha)
            .bind(meta.created_at)
            .bind(ocr)
            .bind(f.page_count)
            .bind(thumb)
            .bind(reread)
            .bind(charset)
            .execute(&mut *tx)
            .await?;
            report.files += 1;
        }

        for t in meta.tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            let id = named(&mut tx, &mut cat.tags, "tags", t, &mut report.tags).await?;
            sqlx::query("INSERT INTO document_tags (document_id, tag_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(meta.id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            found.push(candidate(
                candidates::Key::Tag(id),
                candidates::Val::Tag(true),
                meta.values.tags.get(t),
                fallback,
            ));
        }

        for f in &meta.fields {
            let name = f.name.trim();
            if name.is_empty() || !FIELD_KINDS.contains(&f.kind.as_str()) {
                continue;
            }
            let key = name.to_lowercase();
            let field_id = match cat.fields.get(&key) {
                Some((id, kind)) if *kind == f.kind => *id,
                Some(_) => {
                    report.warnings.push(format!(
                        "{rel} : champ « {name} » de type différent, valeur ignorée"
                    ));
                    continue;
                }
                None => {
                    let id = Uuid::now_v7();
                    let options = if f.kind == "monetary" {
                        json!({ "currency": "CHF" })
                    } else {
                        json!({})
                    };
                    sqlx::query("INSERT INTO custom_fields (id, name, kind, options) VALUES ($1, $2, $3::field_kind, $4)")
                        .bind(id)
                        .bind(name)
                        .bind(&f.kind)
                        .bind(options)
                        .execute(&mut *tx)
                        .await?;
                    cat.fields.insert(key, (id, f.kind.clone()));
                    report.fields += 1;
                    id
                }
            };
            if f.kind == "select"
                && let Some(v) = f.value.as_str()
            {
                let c = cat.choices.entry(field_id).or_default();
                if !c.iter().any(|x| x == v) {
                    c.push(v.to_owned());
                }
            }
            sqlx::query("INSERT INTO document_field_values (document_id, field_id, value) VALUES ($1, $2, $3)")
                .bind(meta.id)
                .bind(field_id)
                .bind(&f.value)
                .execute(&mut *tx)
                .await?;
            found.push(candidate(
                candidates::Key::Custom(field_id),
                candidates::Val::Json(f.value.clone()),
                meta.values.fields.get(name),
                fallback,
            ));
        }
        // Valeurs retenues : seuls candidats conservés dans metadata.json (F-64).
        candidates::add(&mut tx, meta.id, &found).await?;

        for (pos, folder) in meta.folders.iter().enumerate() {
            if let std::collections::hash_map::Entry::Vacant(e) = cat.folders.entry(folder.id) {
                let title: String = folder.title.trim().chars().take(300).collect();
                sqlx::query("INSERT INTO folders (id, title) VALUES ($1, $2)")
                    .bind(folder.id)
                    .bind(if title.is_empty() {
                        "Dossier".to_owned()
                    } else {
                        title
                    })
                    .execute(&mut *tx)
                    .await?;
                e.insert(());
                report.folders += 1;
            }
            sqlx::query("INSERT INTO folder_documents (folder_id, document_id, position) VALUES ($1, $2, $3)")
                .bind(folder.id)
                .bind(meta.id)
                .bind(i32::try_from(pos).unwrap_or(0))
                .execute(&mut *tx)
                .await?;
        }

        for l in &meta.links {
            if l.document_id != meta.id {
                let (a, b) = if meta.id < l.document_id {
                    (meta.id, l.document_id)
                } else {
                    (l.document_id, meta.id)
                };
                links.push((a, b, l.note.clone()));
            }
        }
    }

    for (field, choices) in &cat.choices {
        sqlx::query("UPDATE custom_fields SET options = $2 WHERE id = $1")
            .bind(field)
            .bind(json!({ "choices": choices }))
            .execute(&mut *tx)
            .await?;
    }
    for (a, b, note) in links {
        let n = sqlx::query(
            "INSERT INTO document_links (a_id, b_id, note)
             SELECT $1, $2, $3 WHERE EXISTS (SELECT 1 FROM documents WHERE id = $1)
               AND EXISTS (SELECT 1 FROM documents WHERE id = $2)
             ON CONFLICT DO NOTHING",
        )
        .bind(a)
        .bind(b)
        .bind(note)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        report.links += n;
    }
    // Texte, candidats de Gedeon, état et index : recalculés en tâche de fond.
    sqlx::query("INSERT INTO jobs (kind, document_id, priority) SELECT $1, id, $2 FROM documents")
        .bind(jobs::PROCESS_DOCUMENT)
        .bind(jobs::PRIORITY_BACKGROUND)
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT gedeon_search_refresh(id) FROM documents")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(report)
}

/// Type MIME d'un fichier stocké, d'après ses premiers octets (types acceptés au dépôt).
async fn sniff(
    path: &std::path::Path,
    original_name: &str,
) -> Option<(&'static str, Option<&'static str>)> {
    use tokio::io::AsyncReadExt;
    let file = tokio::fs::File::open(path).await.ok()?;
    // Le fichier entier (5 Mo au plus) départage un texte d'un fichier binaire ; le
    // début suffit pour les autres types.
    let mut bytes = Vec::new();
    file.take(crate::plaintext::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    let text = if bytes.len() > crate::plaintext::MAX_BYTES {
        None
    } else {
        crate::plaintext::charset(&bytes)
    };
    let head = &bytes[..bytes.len().min(8192)];
    let (mime, _) = crate::storage::detect_mime(head, text, original_name)?;
    Some((
        mime,
        (mime == "text/plain")
            .then_some(text)
            .flatten()
            .map(crate::plaintext::Charset::name),
    ))
}
