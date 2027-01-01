//! Restauration d'une sauvegarde dans une installation vide.
//!
//! Étapes : déchiffrement (clé privée age), contrôle du manifeste et de la clé
//! maîtresse, extraction des fichiers, schéma amené au niveau de la sauvegarde,
//! import des tables, migrations restantes, contrôle des empreintes.
//!
//! La restauration refuse toute cible non vide : elle n'écrase jamais de données.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::migrate::Migrate;
use sqlx::{Connection, PgPool};

use crate::backup::{self, FORMAT, Manifest};
use crate::storage::Storage;
use crate::{Error, Result};

#[derive(Debug, Default)]
pub struct Options {
    pub archive: PathBuf,
    pub identity: PathBuf,
    /// Où écrire la clé maîtresse de la sauvegarde si elle diffère de la clé configurée.
    pub key_out: Option<PathBuf>,
    /// Où écrire le fichier de configuration sauvegardé.
    pub config_out: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub gedeon_version: String,
    pub documents: i64,
    pub files_restored: u64,
    pub rows: u64,
    pub key_written: Option<PathBuf>,
    pub config_written: Option<PathBuf>,
    /// Fichiers manquants ou dont l'empreinte diffère (chemins relatifs).
    pub damaged: Vec<String>,
    /// Empreinte SHA-256 de l'archive, en hexadécimal.
    pub archive_sha256: String,
}

/// Taille maximale du fichier de configuration sauvegardé.
const MAX_CONFIG_BYTES: u64 = 1 << 20;
/// Place laissée libre sur le disque après l'extraction.
const SPACE_MARGIN: u64 = 64 * 1024 * 1024;

/// Texte venu de l'archive, affichable sans danger dans un terminal : caractères de
/// contrôle (séquences ANSI, retours à la ligne) et de format invisibles (inversion du
/// sens d'écriture) remplacés, longueur bornée (issue #70).
pub fn printable(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_control() || crate::ai::prompt::is_format(c) {
                '?'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    clean
}

/// Tables qui doivent être vides pour accepter une restauration.
const USER_TABLES: &[&str] = &[
    "users",
    "documents",
    "folders",
    "sources",
    "saved_searches",
    "audit_log",
];

fn invalid(msg: impl Into<String>) -> Error {
    Error::Validation(msg.into())
}

/// Chemin relatif sûr (composants ordinaires uniquement).
fn safe_relative(p: &Path) -> bool {
    !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// La cible doit être vide : aucune donnée en base, aucun document sur disque.
async fn ensure_empty(pool: &PgPool, data_dir: &Path) -> Result<()> {
    let docs = data_dir.join("documents");
    if let Ok(mut rd) = tokio::fs::read_dir(&docs).await
        && rd.next_entry().await?.is_some()
    {
        return Err(invalid(format!(
            "{} n'est pas vide : la restauration se fait dans une installation neuve",
            docs.display()
        )));
    }
    // Le catalogue initial créé par les migrations n'est pas une donnée : seules
    // ces tables doivent être vides.
    let mut conn = pool.acquire().await?;
    let existing = backup::public_tables(&mut conn).await?;
    for t in USER_TABLES
        .iter()
        .filter(|t| existing.iter().any(|e| e == *t))
    {
        let used: bool = sqlx::query_scalar(&format!("SELECT EXISTS (SELECT 1 FROM public.{t})"))
            .fetch_one(&mut *conn)
            .await?;
        if used {
            return Err(invalid(format!(
                "la base contient déjà des données (table {t}) : la restauration se fait dans une base neuve"
            )));
        }
    }
    Ok(())
}

struct Extracted {
    manifest: Manifest,
    files: u64,
    /// Clé maîtresse et configuration à écrire après la confirmation (`--key-out`,
    /// `--config-out`) : rien n'est écrit hors de la cible avant (issue #70).
    key: Option<(PathBuf, String)>,
    config: Option<(PathBuf, Vec<u8>)>,
    archive_sha256: String,
}

/// Empreinte SHA-256 d'un fichier, en hexadécimal.
fn file_sha256(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Place disponible pour un utilisateur ordinaire sur le système de fichiers de `dir`.
fn available_space(dir: &Path) -> Result<u64> {
    let st = rustix::fs::statvfs(dir).map_err(std::io::Error::from)?;
    Ok(st.f_bavail.saturating_mul(st.f_frsize))
}

/// Refuse un chemin de sortie déjà occupé, avant toute extraction : il est écrit après
/// la confirmation, quand la base est déjà restaurée.
fn ensure_free(path: Option<&PathBuf>) -> Result<()> {
    if let Some(p) = path
        && std::fs::symlink_metadata(p).is_ok()
    {
        return Err(invalid(format!(
            "{} existe déjà : indiquez un autre fichier",
            p.display()
        )));
    }
    Ok(())
}

/// Déchiffre et extrait l'archive : tables dans `db_dir`, fichiers dans `data_dir`.
fn extract(opts: &Options, current_key: &str, db_dir: &Path, data_dir: &Path) -> Result<Extracted> {
    let identities = age::IdentityFile::from_file(opts.identity.to_string_lossy().into_owned())
        .map_err(|e| invalid(format!("fichier d'identité age illisible : {e}")))?
        .into_identities()
        .map_err(|e| invalid(format!("fichier d'identité age invalide : {e}")))?;
    let file = std::fs::File::open(&opts.archive)?;
    let decryptor = age::Decryptor::new(BufReader::with_capacity(1 << 20, file))
        .map_err(|e| invalid(format!("archive illisible : {e}")))?;
    let reader = decryptor
        .decrypt(identities.iter().map(|i| i.as_ref() as &dyn age::Identity))
        .map_err(|e| invalid(format!("déchiffrement impossible (mauvaise clé ?) : {e}")))?;
    let mut tar = tar::Archive::new(zstd::Decoder::new(reader)?);

    let mut manifest: Option<Manifest> = None;
    let mut key_checked = false;
    let mut key = None;
    let mut config = None;
    let mut files = 0u64;
    // The extracted volume is limited to the free space (data and work directories), from the
    // size of each entry: the disk is not filled before the confirmation.
    let mut budget = available_space(data_dir)?
        .min(available_space(db_dir.parent().unwrap_or(db_dir))?)
        .saturating_sub(SPACE_MARGIN);
    {
        use std::os::unix::fs::DirBuilderExt;
        // Export de la base en clair : dossier en 0700, fichiers en 0600.
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(db_dir)?;
    }
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if !safe_relative(&path) {
            return Err(invalid(format!(
                "chemin refusé dans l'archive : {}",
                path.display()
            )));
        }
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        budget = budget
            .checked_sub(entry.size())
            .ok_or_else(|| invalid("espace disque insuffisant pour extraire la sauvegarde"))?;
        if !kind.is_file() {
            return Err(invalid(format!(
                "entrée non ordinaire refusée : {}",
                path.display()
            )));
        }
        let name = path.to_string_lossy().into_owned();
        if manifest.is_none() {
            if name != "manifest.json" {
                return Err(invalid("archive Gedeon invalide : manifeste absent"));
            }
            let mut buf = Vec::new();
            entry.by_ref().take(1 << 20).read_to_end(&mut buf)?;
            let m: Manifest = serde_json::from_slice(&buf)
                .map_err(|e| invalid(format!("manifeste invalide : {e}")))?;
            if m.format != FORMAT {
                return Err(invalid(format!(
                    "format de sauvegarde non pris en charge : {}",
                    m.format
                )));
            }
            manifest = Some(m);
            continue;
        }
        if name == "secret_key" {
            let mut text = String::new();
            entry.by_ref().take(4096).read_to_string(&mut text)?;
            let text = text.trim();
            crate::crypto::SecretBox::from_base64(text)?;
            if text != current_key.trim() {
                let Some(out) = &opts.key_out else {
                    return Err(invalid(
                        "la clé maîtresse de la sauvegarde diffère de la clé configurée : \
                         relancez avec --key-out <fichier> pour l'extraire, puis installez-la \
                         à la place de la clé actuelle",
                    ));
                };
                key = Some((out.clone(), format!("{text}\n")));
            }
            key_checked = true;
            continue;
        }
        if !key_checked {
            return Err(invalid("archive Gedeon invalide : clé maîtresse absente"));
        }
        if name == "config/gedeon.toml" {
            if let Some(out) = &opts.config_out {
                let mut buf = Vec::new();
                entry
                    .by_ref()
                    .take(MAX_CONFIG_BYTES + 1)
                    .read_to_end(&mut buf)?;
                if buf.len() as u64 > MAX_CONFIG_BYTES {
                    return Err(invalid(
                        "fichier de configuration de la sauvegarde trop gros",
                    ));
                }
                config = Some((out.clone(), buf));
            }
            continue;
        }
        if let Some(table) = name
            .strip_prefix("db/")
            .and_then(|n| n.strip_suffix(".copy"))
        {
            if table.contains('/') {
                return Err(invalid(format!("entrée inattendue : {name}")));
            }
            let mut out =
                crate::storage::create_private_file(&db_dir.join(format!("{table}.copy")))?;
            std::io::copy(&mut entry, &mut out)?;
            continue;
        }
        let rel = path
            .strip_prefix("data")
            .map_err(|_| invalid(format!("entrée inattendue : {name}")))?;
        if !(rel.starts_with("documents") || rel.starts_with("cache/thumbnails")) {
            return Err(invalid(format!("entrée inattendue : {name}")));
        }
        let target = data_dir.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)?;
        std::io::copy(&mut entry, &mut out)?;
        files += 1;
    }
    let manifest = manifest.ok_or_else(|| invalid("archive vide"))?;
    if !key_checked {
        return Err(invalid("archive Gedeon invalide : clé maîtresse absente"));
    }
    Ok(Extracted {
        manifest,
        files,
        key,
        config,
        archive_sha256: String::new(),
    })
}

fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| invalid(format!("impossible de créer {} : {e}", path.display())))?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(())
}

/// Essaie d'écrire les fichiers de sortie, puis les retire : après la validation de
/// l'import, il serait trop tard (issue #149). Tous existent en même temps pendant l'essai :
/// deux écritures du même chemin (`cle` et `./cle`, lien symbolique…) sont reconnues par le
/// système de fichiers lui-même (issue #236).
fn try_outputs(outputs: &[Option<&Path>]) -> Result<()> {
    let mut created: Vec<&Path> = Vec::new();
    let mut result = Ok(());
    for out in outputs.iter().copied().flatten() {
        // `ensure_free` l'a trouvé libre : s'il existe, l'essai vient de le créer.
        if !created.is_empty() && std::fs::symlink_metadata(out).is_ok() {
            result = Err(invalid(
                "--key-out et --config-out désignent le même fichier",
            ));
            break;
        }
        if let Err(e) = write_private(out, b"") {
            result = Err(e);
            break;
        }
        created.push(out);
    }
    for out in created {
        std::fs::remove_file(out)?;
    }
    result
}

/// Ordre d'import : une table après celles qu'elle référence.
async fn import_order(conn: &mut sqlx::PgConnection, tables: &[String]) -> Result<Vec<String>> {
    let edges: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.relname::text, r.relname::text FROM pg_constraint k
         JOIN pg_class c ON c.oid = k.conrelid JOIN pg_class r ON r.oid = k.confrelid
         JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE k.contype = 'f' AND n.nspname = 'public' AND k.conrelid <> k.confrelid",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut deps: HashMap<&str, BTreeSet<&str>> = tables
        .iter()
        .map(|t| (t.as_str(), BTreeSet::new()))
        .collect();
    for (from, to) in &edges {
        if deps.contains_key(to.as_str())
            && let Some(d) = deps.get_mut(from.as_str())
        {
            d.insert(to.as_str());
        }
    }
    let mut order = Vec::new();
    let mut done = BTreeSet::new();
    while order.len() < tables.len() {
        let next: Vec<&str> = tables
            .iter()
            .map(String::as_str)
            .filter(|t| !done.contains(t) && deps[t].iter().all(|d| done.contains(d)))
            .collect();
        if next.is_empty() {
            return Err(invalid("dépendances circulaires entre tables"));
        }
        for t in next {
            done.insert(t);
            order.push(t.to_owned());
        }
    }
    Ok(order)
}

/// Amène le schéma au niveau des migrations de la sauvegarde.
async fn prepare_schema(pool: &PgPool, wanted: &[i64]) -> Result<()> {
    let migrator = sqlx::migrate!("../../migrations");
    let known: BTreeSet<i64> = migrator.iter().map(|m| m.version).collect();
    if let Some(v) = wanted.iter().find(|v| !known.contains(v)) {
        return Err(invalid(format!(
            "la sauvegarde provient d'une version plus récente de Gedeon (migration {v}) : \
             installez au moins cette version pour la restaurer"
        )));
    }
    let max = wanted.iter().copied().max().unwrap_or(0);
    let mut conn = pool.acquire().await?;
    conn.ensure_migrations_table().await?;
    let applied: BTreeSet<i64> = conn
        .list_applied_migrations()
        .await?
        .into_iter()
        .map(|m| m.version)
        .collect();
    if applied.iter().any(|v| *v > max) {
        // Base neuve mais déjà migrée plus loin (démarrage de l'application) : on repart
        // d'un schéma vide. Exige d'être propriétaire du schéma public.
        sqlx::query("DROP SCHEMA public CASCADE")
            .execute(&mut *conn)
            .await?;
        sqlx::query("CREATE SCHEMA public")
            .execute(&mut *conn)
            .await?;
        conn.ensure_migrations_table().await?;
    }
    let applied: BTreeSet<i64> = conn
        .list_applied_migrations()
        .await?
        .into_iter()
        .map(|m| m.version)
        .collect();
    for m in migrator.iter() {
        if m.version <= max
            && !m.migration_type.is_down_migration()
            && !applied.contains(&m.version)
        {
            conn.apply(m).await?;
        }
    }
    Ok(())
}

/// Ce que contient une archive, montré avant de valider la restauration : une archive
/// age ne prouve pas qui l'a produite (quiconque connaît la clé publique peut en
/// fabriquer une), il faut donc pouvoir reconnaître la sienne.
#[derive(Debug, Clone)]
pub struct Summary {
    /// Date et version déclarées par l'archive (version rendue affichable, voir
    /// [`printable`]) : l'auteur de l'archive les choisit.
    pub created_at: DateTime<Utc>,
    pub gedeon_version: String,
    /// Documents réellement importés (et non le nombre déclaré par le manifeste).
    pub documents: i64,
    /// Empreinte SHA-256 de l'archive, à comparer avec celle que le worker a
    /// journalisée à sa création (« sauvegarde terminée »).
    pub archive_sha256: String,
    /// Comptes administrateurs actifs de la sauvegarde : identifiant et date de création.
    pub admins: Vec<(String, DateTime<Utc>)>,
}

/// Décision de restaurer, une fois le résumé de l'archive connu.
pub type Confirm<'a> = &'a (dyn Fn(&Summary) -> bool + Send + Sync);

/// Importe les tables exportées, puis recale les séquences. Rien n'est validé en base
/// avant que `confirm` ait accepté le résumé de l'archive.
async fn import_tables(
    pool: &PgPool,
    db_dir: &Path,
    manifest: &Manifest,
    archive_sha256: &str,
    confirm: Confirm<'_>,
) -> Result<(u64, i64)> {
    let mut conn = pool.acquire().await?;
    let existing = backup::public_tables(&mut conn).await?;
    let names: Vec<String> = manifest.tables.iter().map(|t| t.name.clone()).collect();
    if let Some(missing) = names.iter().find(|t| !existing.contains(t)) {
        return Err(invalid(format!(
            "table inconnue dans la sauvegarde : {missing}"
        )));
    }
    let order = import_order(&mut conn, &names).await?;
    let mut tx = conn.begin().await?;
    // Catalogue initial et état créés par les migrations : remplacés par la sauvegarde.
    let all: Vec<String> = existing
        .iter()
        .map(|t| format!("public.\"{}\"", t.replace('"', "\"\"")))
        .collect();
    if !all.is_empty() {
        sqlx::query(&format!(
            "TRUNCATE {} RESTART IDENTITY CASCADE",
            all.join(", ")
        ))
        .execute(&mut *tx)
        .await?;
    }
    let mut rows = 0;
    for t in &order {
        let file = tokio::fs::File::open(db_dir.join(format!("{t}.copy"))).await?;
        let mut copy = tx
            .copy_in_raw(&format!(
                "COPY public.\"{}\" FROM STDIN",
                t.replace('"', "\"\"")
            ))
            .await?;
        copy.read_from(file).await?;
        rows += copy.finish().await?;
    }
    sqlx::query(
        r#"DO $$
        DECLARE r record;
        BEGIN
            FOR r IN
                SELECT s.relname AS seq, t.relname AS tbl, a.attname AS col
                FROM pg_depend d
                JOIN pg_class s ON s.oid = d.objid AND s.relkind = 'S'
                JOIN pg_class t ON t.oid = d.refobjid
                JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = d.refobjsubid
                JOIN pg_namespace n ON n.oid = t.relnamespace
                WHERE n.nspname = 'public' AND d.deptype IN ('a', 'i')
            LOOP
                EXECUTE format('SELECT setval(%L, coalesce((SELECT max(%I) FROM public.%I), 0) + 1, false)',
                               'public.' || quote_ident(r.seq), r.col, r.tbl);
            END LOOP;
        END $$"#,
    )
    .execute(&mut *tx)
    .await?;
    if sqlx::query_scalar::<_, i64>("SELECT count(*) FROM backup_state")
        .fetch_one(&mut *tx)
        .await?
        == 0
    {
        sqlx::query("INSERT INTO backup_state DEFAULT VALUES")
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE backup_state SET run_requested = false")
        .execute(&mut *tx)
        .await?;
    // Tâches interrompues par la sauvegarde : relancées.
    sqlx::query("UPDATE jobs SET status = 'queued', locked_at = NULL WHERE status = 'running'")
        .execute(&mut *tx)
        .await?;
    let admins: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT username, created_at FROM users WHERE role = 'admin' AND NOT disabled
         ORDER BY username",
    )
    .fetch_all(&mut *tx)
    .await?;
    let documents: i64 = sqlx::query_scalar("SELECT count(*) FROM documents")
        .fetch_one(&mut *tx)
        .await?;
    let summary = Summary {
        created_at: manifest.created_at,
        gedeon_version: printable(&manifest.gedeon_version),
        documents,
        archive_sha256: archive_sha256.to_owned(),
        admins,
    };
    if !confirm(&summary) {
        return Err(Error::Validation("restauration annulée".into()));
    }
    tx.commit().await?;
    Ok((rows, documents))
}

/// Vérifie la présence et l'empreinte de chaque fichier référencé en base.
async fn verify_files(pool: &PgPool, storage: &Storage) -> Result<Vec<String>> {
    let rows: Vec<(String, String, Vec<u8>, Option<String>)> = sqlx::query_as(
        "SELECT d.storage_path, f.stored_name, f.sha256, f.ocr_name
         FROM document_files f JOIN documents d ON d.id = f.document_id ORDER BY d.storage_path, f.position",
    )
    .fetch_all(pool)
    .await?;
    let mut damaged = Vec::new();
    for (rel, name, sha, ocr) in rows {
        let path = storage.file_path(&rel, &name)?;
        let ok = tokio::task::spawn_blocking(move || -> std::io::Result<bool> {
            let mut f = std::fs::File::open(&path)?;
            let mut h = Sha256::new();
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(h.finalize().as_slice() == sha.as_slice())
        })
        .await?;
        if !matches!(ok, Ok(true)) {
            damaged.push(format!("{rel}/{name}"));
        }
        if let Some(ocr) = ocr
            && !tokio::fs::try_exists(storage.file_path(&rel, &ocr)?)
                .await
                .unwrap_or(false)
        {
            damaged.push(format!("{rel}/{ocr}"));
        }
    }
    Ok(damaged)
}

/// Restaure `opts.archive` dans la base `pool` et le dossier `data_dir`, vides.
pub async fn restore(
    pool: &PgPool,
    storage: &Storage,
    data_dir: &Path,
    current_key: &str,
    opts: &Options,
    confirm: Confirm<'_>,
) -> Result<Report> {
    ensure_empty(pool, data_dir).await?;
    ensure_free(opts.key_out.as_ref())?;
    ensure_free(opts.config_out.as_ref())?;
    try_outputs(&[opts.key_out.as_deref(), opts.config_out.as_deref()])?;
    let work = storage.work_dir().await?;
    let db_dir = work.join("db");
    let result = async {
        let extracted = {
            let opts = Options {
                archive: opts.archive.clone(),
                identity: opts.identity.clone(),
                key_out: opts.key_out.clone(),
                config_out: opts.config_out.clone(),
            };
            let key = current_key.to_owned();
            let db = db_dir.clone();
            let data = data_dir.to_path_buf();
            tokio::task::spawn_blocking(move || {
                let sha = file_sha256(&opts.archive)?;
                let mut e = extract(&opts, &key, &db, &data)?;
                e.archive_sha256 = sha;
                Ok::<_, Error>(e)
            })
            .await?
        };
        // Cible vide au départ : en cas d'échec ou de refus, on retire ce qui a pu être
        // extrait (la base, elle, n'est modifiée qu'à la validation de l'import).
        let clean = || async {
            let _ = tokio::fs::remove_dir_all(data_dir.join("documents")).await;
            let _ = tokio::fs::remove_dir_all(data_dir.join("cache").join("thumbnails")).await;
        };
        let extracted = match extracted {
            Ok(e) => e,
            Err(e) => {
                clean().await;
                return Err(e);
            }
        };
        let imported = async {
            prepare_schema(pool, &extracted.manifest.migrations).await?;
            import_tables(
                pool,
                &db_dir,
                &extracted.manifest,
                &extracted.archive_sha256,
                confirm,
            )
            .await
        }
        .await;
        let (rows, documents) = match imported {
            Ok(rows) => rows,
            Err(e) => {
                clean().await;
                return Err(e);
            }
        };
        // Confirmée : la clé maîtresse et la configuration sont écrites maintenant.
        let mut key_written = None;
        if let Some((out, text)) = &extracted.key {
            write_private(out, text.as_bytes())?;
            key_written = Some(out.clone());
        }
        let mut config_written = None;
        if let Some((out, data)) = &extracted.config {
            write_private(out, data)?;
            config_written = Some(out.clone());
        }
        crate::db::migrate(pool).await?;
        let damaged = verify_files(pool, storage).await?;
        Ok(Report {
            created_at: extracted.manifest.created_at,
            gedeon_version: printable(&extracted.manifest.gedeon_version),
            documents,
            files_restored: extracted.files,
            rows,
            key_written,
            config_written,
            damaged,
            archive_sha256: extracted.archive_sha256.clone(),
        })
    }
    .await;
    storage.remove_work_dir(&work).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorties_vers_le_meme_fichier() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sous")).unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("lien")).unwrap();
        let key = dir.path().join("cle");
        for same in ["cle", "./cle", "sous/../cle", "lien/cle"] {
            let config = dir.path().join(same);
            let e = try_outputs(&[Some(&key), Some(&config)]).unwrap_err();
            assert!(e.to_string().contains("même fichier"), "{same} : {e}");
            assert!(!key.exists(), "{same} : essai laissé sur le disque");
        }
        // Second chemin inutilisable : rien ne reste du premier.
        assert!(try_outputs(&[Some(&key), Some(&dir.path().join("absent/x"))]).is_err());
        assert!(!key.exists());
        let config = dir.path().join("gedeon.toml");
        try_outputs(&[Some(&key), Some(&config)]).unwrap();
        try_outputs(&[None, Some(&config)]).unwrap();
        assert!(!key.exists() && !config.exists());
    }

    #[test]
    fn chemins_surs() {
        assert!(safe_relative(Path::new(
            "data/documents/2026/12/x/01-a.pdf"
        )));
        assert!(!safe_relative(Path::new("../etc/passwd")));
        assert!(!safe_relative(Path::new("/etc/passwd")));
        assert!(!safe_relative(Path::new("")));
    }

    #[test]
    fn texte_affichable() {
        // Séquences ANSI, retour en début de ligne, inversion du sens d'écriture.
        assert_eq!(
            printable("0.0.3\x1b[8m\r\nadmin (créé le 2020-01-01)\u{202e}"),
            "0.0.3?[8m??admin (créé le 2020-01-01)?"
        );
        assert_eq!(printable(&"9".repeat(500)).len(), 100);
    }

    /// The size of an entry may be given by an extended header instead of its own one.
    #[test]
    fn space_counts_the_extended_size() {
        use age::secrecy::ExposeSecret;
        let dir = tempfile::tempdir().unwrap();
        let identity = age::pq::Identity::generate();
        let identity_file = dir.path().join("identity");
        std::fs::write(&identity_file, identity.to_string().expose_secret()).unwrap();
        let recipient = identity.to_public();
        let attempt = |size: u64| {
            let archive = dir.path().join("archive");
            let encrypted =
                age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                    .unwrap()
                    .wrap_output(std::fs::File::create(&archive).unwrap())
                    .unwrap();
            let mut tar = tar::Builder::new(zstd::Encoder::new(encrypted, 0).unwrap());
            tar.append_pax_extensions([("size", size.to_string().as_bytes())])
                .unwrap();
            let mut header = tar::Header::new_ustar();
            header.set_size(0);
            header.set_mode(0o600);
            tar.append_data(&mut header, "other", std::io::empty())
                .unwrap();
            let encrypted = tar.into_inner().unwrap().finish().unwrap();
            encrypted.finish().unwrap();
            let opts = Options {
                archive,
                identity: identity_file.clone(),
                key_out: None,
                config_out: None,
            };
            let work = dir.path().join("db");
            extract(&opts, "", &work, dir.path())
                .err()
                .unwrap()
                .to_string()
        };
        assert!(attempt(1 << 50).contains("espace disque insuffisant"));
        // A size that fits goes on to the next check.
        assert!(attempt(0).contains("manifeste absent"));
    }
}
