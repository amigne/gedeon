//! Téléchargement groupé : archive ZIP d'une sélection de documents ou d'un dossier.
//!
//! L'archive est construite dans un dossier de travail (les fichiers sont déjà
//! compressés pour la plupart : ils sont simplement stockés), puis servie et supprimée.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::storage::Storage;
use crate::{Error, Result};

/// Nombre maximal de documents par archive.
pub const MAX_DOCUMENTS: usize = 500;
/// Taille cumulée maximale des fichiers d'une archive.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Version {
    /// Fichiers tels que déposés.
    #[default]
    Original,
    /// PDF OCRisé (texte sélectionnable) lorsqu'il existe, l'original sinon.
    Ocr,
}

/// Archive prête à servir. `work_dir` est à supprimer après ouverture du fichier.
#[derive(Debug)]
pub struct Archive {
    pub path: PathBuf,
    pub work_dir: PathBuf,
    pub entries: usize,
    pub documents: usize,
}

#[derive(FromRow)]
struct Row {
    document_id: Uuid,
    title: String,
    document_date: Option<NaiveDate>,
    created_at: DateTime<Utc>,
    storage_path: String,
    stored_name: String,
    original_name: String,
    ocr_name: Option<String>,
    mime_type: String,
    file_count: i64,
    position: i32,
}

struct Entry {
    name: String,
    source: PathBuf,
    date: NaiveDate,
    time: (u32, u32, u32),
    deflate: bool,
}

/// Fichier retenu pour un envoi : nom présenté, chemin sur disque, taille, type.
#[derive(Debug, Clone)]
pub struct Selected {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub mime: String,
}

/// Fichiers des documents `ids` (dans cet ordre), nommés comme dans une archive.
/// Refuse une sélection vide, un document inconnu ou un total au-delà de `max_bytes`.
pub async fn select(
    pool: &PgPool,
    storage: &Storage,
    ids: &[Uuid],
    version: Version,
    max_bytes: u64,
) -> Result<Vec<Selected>> {
    Ok(collect(pool, storage, ids, version, max_bytes)
        .await?
        .into_iter()
        .map(|(e, size, mime)| Selected {
            name: e.name,
            path: e.source,
            size,
            mime,
        })
        .collect())
}

impl Drop for Archive {
    /// Le dossier de travail disparaît avec l'archive, servie ou non (issue #143).
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.work_dir);
    }
}

/// Construit l'archive des documents `ids`, dans cet ordre. À ne pas abandonner en cours
/// de route (l'écriture continuerait, sans nettoyage) : à lancer dans une tâche.
pub async fn build(
    pool: &PgPool,
    storage: &Storage,
    ids: &[Uuid],
    version: Version,
) -> Result<Archive> {
    let entries: Vec<Entry> = collect(pool, storage, ids, version, MAX_BYTES)
        .await?
        .into_iter()
        .map(|(e, _, _)| e)
        .collect();
    let documents = ids.iter().collect::<HashSet<_>>().len();
    let work_dir = storage.work_dir().await?;
    let path = work_dir.join("archive.zip");
    let target = path.clone();
    let count = entries.len();
    let written = tokio::task::spawn_blocking(move || write_zip(&target, &entries)).await?;
    if let Err(e) = written {
        storage.remove_work_dir(&work_dir).await;
        return Err(e);
    }
    Ok(Archive {
        path,
        work_dir,
        entries: count,
        documents,
    })
}

async fn collect(
    pool: &PgPool,
    storage: &Storage,
    ids: &[Uuid],
    version: Version,
    max_bytes: u64,
) -> Result<Vec<(Entry, u64, String)>> {
    let mut unique = Vec::with_capacity(ids.len());
    let mut seen = HashSet::new();
    for id in ids {
        if seen.insert(*id) {
            unique.push(*id);
        }
    }
    if unique.is_empty() {
        return Err(Error::Validation("aucun document sélectionné".into()));
    }
    if unique.len() > MAX_DOCUMENTS {
        return Err(Error::Validation(format!(
            "{MAX_DOCUMENTS} documents au plus par archive"
        )));
    }
    let rows = sqlx::query_as::<_, Row>(
        "SELECT d.id AS document_id, d.title, d.document_date, d.created_at, d.storage_path,
                f.stored_name, f.original_name, f.ocr_name, f.mime_type, f.position,
                count(*) OVER (PARTITION BY d.id) AS file_count
         FROM documents d JOIN document_files f ON f.document_id = d.id
         WHERE d.id = ANY($1)
         ORDER BY array_position($1, d.id), f.position",
    )
    .bind(&unique)
    .fetch_all(pool)
    .await?;
    let found: HashSet<Uuid> = rows.iter().map(|r| r.document_id).collect();
    if found.len() != unique.len() {
        return Err(Error::NotFound);
    }

    let mut names = HashSet::new();
    let mut entries = Vec::with_capacity(rows.len());
    let mut total: u64 = 0;
    for r in &rows {
        let (stored, ext, mime) = match (version, &r.ocr_name) {
            (Version::Ocr, Some(ocr)) => (ocr.as_str(), "pdf".to_owned(), "application/pdf"),
            _ => (
                r.stored_name.as_str(),
                extension(&r.stored_name, &r.original_name),
                r.mime_type.as_str(),
            ),
        };
        let source = storage.file_path(&r.storage_path, stored)?;
        let size = tokio::fs::metadata(&source)
            .await
            .map_err(|e| {
                tracing::error!(chemin = %source.display(), erreur = %e, "fichier introuvable sur disque");
                Error::NotFound
            })?
            .len();
        total = total.saturating_add(size);
        if total > max_bytes {
            return Err(Error::Validation(if max_bytes >= 1024 * 1024 * 1024 {
                format!(
                    "sélection trop volumineuse (plus de {} Go) : choisissez moins de documents",
                    max_bytes / (1024 * 1024 * 1024)
                )
            } else {
                format!(
                    "sélection trop volumineuse (plus de {} Mo) : choisissez moins de documents",
                    max_bytes / (1024 * 1024)
                )
            }));
        }
        let stem = entry_stem(r);
        let name = unique_name(&mut names, &stem, &ext);
        let date = r.document_date.unwrap_or(r.created_at.date_naive());
        let time = if r.document_date.is_some() {
            (12, 0, 0)
        } else {
            (
                r.created_at.hour(),
                r.created_at.minute(),
                r.created_at.second(),
            )
        };
        entries.push((
            Entry {
                name,
                source,
                date,
                time,
                deflate: matches!(
                    ext.as_str(),
                    "txt" | "csv" | "xml" | "json" | "tif" | "tiff" | "bmp" | "eml"
                ),
            },
            size,
            mime.to_owned(),
        ));
    }
    Ok(entries)
}

fn write_zip(path: &Path, entries: &[Entry]) -> Result<()> {
    use zip::write::SimpleFileOptions;
    let file = std::fs::File::create(path)?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let mut buf = vec![0u8; 256 * 1024];
    for e in entries {
        let method = if e.deflate {
            zip::CompressionMethod::Deflated
        } else {
            zip::CompressionMethod::Stored
        };
        let mut opts = SimpleFileOptions::default()
            .compression_method(method)
            .unix_permissions(0o644)
            .large_file(true);
        if let Ok(dt) = zip::DateTime::from_date_and_time(
            u16::try_from(e.date.year()).unwrap_or(1980),
            u8::try_from(e.date.month()).unwrap_or(1),
            u8::try_from(e.date.day()).unwrap_or(1),
            u8::try_from(e.time.0).unwrap_or(0),
            u8::try_from(e.time.1).unwrap_or(0),
            u8::try_from(e.time.2).unwrap_or(0),
        ) {
            opts = opts.last_modified_time(dt);
        }
        zip.start_file(e.name.as_str(), opts).map_err(zip_error)?;
        let mut src = std::fs::File::open(&e.source)?;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            zip.write_all(&buf[..n])?;
        }
    }
    let mut out = zip.finish().map_err(zip_error)?;
    out.flush()?;
    out.into_inner()
        .map_err(|e| Error::Io(e.into_error()))?
        .sync_all()?;
    Ok(())
}

fn zip_error(e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::Io(e) => Error::Io(e),
        other => Error::Io(std::io::Error::other(other.to_string())),
    }
}

/// Nom d'entrée sans extension : « 2026-03-14 Titre », « (2) » pour les fichiers suivants.
fn entry_stem(r: &Row) -> String {
    let mut stem = match r.document_date {
        Some(d) => format!("{} {}", d.format("%Y-%m-%d"), r.title),
        None => r.title.clone(),
    };
    if r.file_count > 1 {
        stem.push_str(&format!(" ({})", r.position + 1));
    }
    safe_component(&stem, "document")
}

/// Extension en minuscules, tirée du nom stocké ou, à défaut, du nom d'origine.
fn extension(stored: &str, original: &str) -> String {
    [stored, original]
        .iter()
        .filter_map(|n| Path::new(n).extension().and_then(|e| e.to_str()))
        .map(str::to_ascii_lowercase)
        .find(|e| !e.is_empty() && e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "bin".to_owned())
}

/// Composant de nom de fichier sûr : ni séparateur, ni caractère de contrôle,
/// ni nom réservé ou caché, longueur bornée.
pub fn safe_component(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned: String = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches('.')
        .chars()
        .take(120)
        .collect();
    let cleaned = cleaned.trim().to_owned();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

fn unique_name(names: &mut HashSet<String>, stem: &str, ext: &str) -> String {
    let mut candidate = format!("{stem}.{ext}");
    let mut n = 2;
    while !names.insert(candidate.to_lowercase()) {
        candidate = format!("{stem} [{n}].{ext}");
        n += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_surs() {
        assert_eq!(safe_component("../../etc/passwd", "x"), "_.._etc_passwd");
        assert_eq!(safe_component("  Facture\n EDF  ", "x"), "Facture_ EDF");
        assert_eq!(safe_component("...", "document"), "document");
        assert_eq!(safe_component("a:b*c?", "x"), "a_b_c_");
        assert_eq!(safe_component(&"é".repeat(300), "x").chars().count(), 120);
    }

    #[test]
    fn extensions() {
        assert_eq!(extension("abc.PDF", "x"), "pdf");
        assert_eq!(extension("abc", "photo.HEIC"), "heic");
        assert_eq!(extension("abc", "sans"), "bin");
        assert_eq!(extension("abc.p d f", "ok.jpg"), "jpg");
    }

    #[test]
    fn noms_uniques() {
        let mut names = HashSet::new();
        assert_eq!(unique_name(&mut names, "Facture", "pdf"), "Facture.pdf");
        assert_eq!(unique_name(&mut names, "facture", "pdf"), "facture [2].pdf");
        assert_eq!(unique_name(&mut names, "Facture", "pdf"), "Facture [3].pdf");
        assert_eq!(unique_name(&mut names, "Facture", "jpg"), "Facture.jpg");
    }
}
