//! Sauvegarde : une archive `tar.zst` chiffrée avec age par sauvegarde.
//!
//! Contenu de l'archive (dans cet ordre) :
//!
//! ```text
//! manifest.json            format, version, migrations, tables, compteurs
//! secret_key               clé maîtresse (secrets TOTP et IMAP chiffrés en base)
//! config/gedeon.toml       fichier de configuration, s'il existe
//! db/<table>.copy          export de chaque table (format texte de COPY)
//! data/documents/…         fichiers originaux, versions OCR, metadata.json
//! data/cache/thumbnails/…  miniatures
//! ```
//!
//! L'archive n'est lisible qu'avec la clé privée age, qui n'est jamais sur le serveur.
//! La base est exportée en premier, dans un instantané cohérent : un document
//! ajouté pendant la copie des fichiers n'a pas de ligne en base (il reste
//! récupérable par `gedeon rebuild`), jamais l'inverse sauf purge simultanée.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, NaiveDateTime, NaiveTime, TimeZone, Utc};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tokio::io::AsyncWriteExt;

use crate::config::{BackupConfig, Config};
use crate::storage::Storage;
use crate::{Error, Result};

pub const FORMAT: &str = "gedeon-backup/1";
/// Tables dont le contenu n'est pas sauvegardé (sessions ouvertes, appareils connus,
/// échecs de connexion).
pub const SKIPPED_TABLES: &[&str] = &["sessions", "known_devices", "login_failures"];
/// Verrou consultatif : une seule sauvegarde à la fois.
const LOCK_KEY: i64 = 0x6765_6465_6f6e_0001;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub created_at: DateTime<Utc>,
    pub gedeon_version: String,
    /// Migrations appliquées à la base sauvegardée.
    pub migrations: Vec<i64>,
    pub tables: Vec<TableInfo>,
    pub documents: i64,
    pub files: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableInfo {
    pub name: String,
    pub rows: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub archive: PathBuf,
    pub size: u64,
    pub documents: i64,
    pub files_archived: u64,
    /// Fichiers disparus pendant la sauvegarde (purge simultanée).
    pub files_vanished: u64,
    pub pruned: Vec<String>,
    /// Empreinte SHA-256 de l'archive chiffrée, en hexadécimal : journalisée, elle se
    /// compare à celle qu'affiche `gedeon restore` (issue #70).
    pub sha256: String,
}

/// Archive présente dans le dossier des sauvegardes.
#[derive(Debug, Clone, Serialize)]
pub struct ArchiveInfo {
    pub name: String,
    pub size: u64,
    pub created_at: DateTime<Utc>,
    /// Des fichiers de documents manquaient sur le disque (issue #148).
    pub incomplete: bool,
    /// Nombre de fichiers manquants ; inconnu pour une archive de la 0.0.6.
    pub missing_files: Option<u32>,
}

/// Clés publiques age configurées.
pub fn recipients(cfg: &BackupConfig) -> Result<Vec<Box<dyn age::Recipient + Send>>> {
    if cfg.recipients.is_empty() {
        return Err(Error::Config(
            "backup.recipients : indiquez au moins une clé publique age (age1pq1… ou age1…)".into(),
        ));
    }
    cfg.recipients
        .iter()
        .map(|r| {
            crate::config::parse_age_recipient(r)
                .map(|(r, _)| r)
                .ok_or_else(|| {
                    Error::Config(format!("backup.recipients : clé invalide « {} »", r.trim()))
                })
        })
        .collect()
}

/// Texte secret (clé privée), effacé de la mémoire à sa libération.
pub type SecretText = age::secrecy::SecretString;

/// Accès explicite au texte secret.
pub fn expose(s: &SecretText) -> &str {
    use age::secrecy::ExposeSecret;
    s.expose_secret()
}

/// Nouvelle clé age post-quantique pour les sauvegardes (`gedeon backup keygen`).
pub struct GeneratedKey {
    /// Contenu du fichier d'identité, au format de `age-keygen` : commentaires
    /// (date, clé publique) puis la clé privée `AGE-SECRET-KEY-PQ-1…`.
    pub identity_file: SecretText,
    /// Clé publique `age1pq1…`, à placer dans `backup.recipients`.
    pub public_key: String,
}

/// Génère une identité age post-quantique (ML-KEM-768 + X25519), comme `age-keygen -pq`.
pub fn generate_key() -> GeneratedKey {
    use age::secrecy::ExposeSecret;
    let identity = age::pq::Identity::generate();
    let public_key = identity.to_public().to_string();
    let identity_file = format!(
        "# created: {}\n# public key: {public_key}\n{}\n",
        Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
        identity.to_string().expose_secret()
    );
    GeneratedKey {
        identity_file: identity_file.into(),
        public_key,
    }
}

/// Nom d'une archive : `gedeon-AAAAMMJJ-HHMMSS.tar.zst.age` (heure UTC).
pub fn archive_name(at: DateTime<Utc>) -> String {
    format!("gedeon-{}.tar.zst.age", at.format("%Y%m%d-%H%M%S"))
}

pub fn parse_archive_name(name: &str) -> Option<DateTime<Utc>> {
    let stamp = name.strip_prefix("gedeon-")?.strip_suffix(".tar.zst.age")?;
    let naive = NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
    Some(Utc.from_utc_datetime(&naive))
}

/// Supprime les archives inachevées (`.part`) laissées par un arrêt brutal.
pub async fn clean_partial(dir: &Path) -> Result<()> {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    while let Some(e) = entries.next_entry().await? {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("gedeon-") && name.ends_with(".tar.zst.age.part") {
            tokio::fs::remove_file(e.path()).await?;
        }
    }
    Ok(())
}

const EXTENSION: &str = ".tar.zst.age";
/// Suivi du nombre de fichiers manquants : `gedeon-…-incomplete-12.tar.zst.age`.
const INCOMPLETE: &str = "-incomplete";

/// Date et nombre de fichiers manquants d'une archive incomplète.
fn parse_incomplete_name(name: &str) -> Option<(DateTime<Utc>, Option<u32>)> {
    let (stamp, missing) = name.strip_suffix(EXTENSION)?.split_once(INCOMPLETE)?;
    let missing = match missing {
        "" => None,
        n => Some(n.strip_prefix('-')?.parse().ok()?),
    };
    Some((parse_archive_name(&format!("{stamp}{EXTENSION}"))?, missing))
}

/// Renomme une archive incomplète : hors rétention, elle ne prend jamais la place d'une
/// bonne archive. Restent la dernière, et celle à qui il manque le moins de fichiers :
/// une archive plus abîmée ne la remplace pas (issue #231).
async fn set_incomplete(dir: &Path, name: &str, missing: usize) -> Result<String> {
    let new = name.replace(EXTENSION, &format!("{INCOMPLETE}-{missing}{EXTENSION}"));
    tokio::fs::rename(dir.join(name), dir.join(&new)).await?;
    let old = list_incomplete(dir).await?;
    // Nombre inconnu : dans le doute, tenue pour la meilleure.
    let best = old
        .iter()
        .min_by_key(|a| {
            (
                a.missing_files.unwrap_or(0),
                std::cmp::Reverse(a.created_at),
            )
        })
        .map(|a| a.name.clone());
    for a in old {
        if a.name != new && Some(&a.name) != best.as_ref() {
            tokio::fs::remove_file(dir.join(&a.name)).await?;
        }
    }
    Ok(new)
}

/// Retour à la normale : les archives incomplètes ne servent plus.
async fn remove_incomplete(dir: &Path) -> Result<()> {
    for a in list_incomplete(dir).await? {
        tokio::fs::remove_file(dir.join(&a.name)).await?;
    }
    Ok(())
}

/// Archives complètes du dossier, de la plus récente à la plus ancienne.
pub async fn list(dir: &Path) -> Result<Vec<ArchiveInfo>> {
    let mut all = list_all(dir).await?;
    all.retain(|a| !a.incomplete);
    Ok(all)
}

async fn list_incomplete(dir: &Path) -> Result<Vec<ArchiveInfo>> {
    let mut all = list_all(dir).await?;
    all.retain(|a| a.incomplete);
    Ok(all)
}

/// Toutes les archives du dossier, incomplètes comprises, de la plus récente à la plus
/// ancienne.
pub async fn list_all(dir: &Path) -> Result<Vec<ArchiveInfo>> {
    let mut out = Vec::new();
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    while let Some(e) = entries.next_entry().await? {
        let name = e.file_name().to_string_lossy().into_owned();
        let (created_at, incomplete, missing_files) = match parse_archive_name(&name) {
            Some(at) => (at, false, None),
            None => match parse_incomplete_name(&name) {
                Some((at, missing)) => (at, true, missing),
                None => continue,
            },
        };
        let meta = e.metadata().await?;
        if meta.is_file() {
            out.push(ArchiveInfo {
                name,
                size: meta.len(),
                created_at,
                incomplete,
                missing_files,
            });
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    Ok(out)
}

/// Archives à conserver : la plus récente de chacun des `daily` derniers jours,
/// des `weekly` dernières semaines ISO et des `monthly` derniers mois.
pub fn retained(
    dates: &[DateTime<Utc>],
    daily: u32,
    weekly: u32,
    monthly: u32,
) -> HashSet<DateTime<Utc>> {
    let mut sorted = dates.to_vec();
    sorted.sort_by_key(|d| std::cmp::Reverse(*d));
    let mut keep = HashSet::new();
    if let Some(newest) = sorted.first() {
        keep.insert(*newest);
    }
    let mut bucket = |limit: u32, key: &dyn Fn(&DateTime<Utc>) -> (i32, u32)| {
        let mut seen = HashSet::new();
        for d in &sorted {
            if seen.len() >= limit as usize {
                break;
            }
            if seen.insert(key(d)) {
                keep.insert(*d);
            }
        }
    };
    bucket(daily, &|d| (d.year(), d.ordinal()));
    bucket(weekly, &|d| {
        let w = d.iso_week();
        (w.year(), w.week())
    });
    bucket(monthly, &|d| (d.year(), d.month()));
    keep
}

/// Supprime les archives hors rétention. Renvoie les noms supprimés.
pub async fn prune(cfg: &BackupConfig) -> Result<Vec<String>> {
    let archives = list(&cfg.dir).await?;
    let dates: Vec<_> = archives.iter().map(|a| a.created_at).collect();
    let keep = retained(&dates, cfg.keep_daily, cfg.keep_weekly, cfg.keep_monthly);
    let mut removed = Vec::new();
    for a in archives {
        if !keep.contains(&a.created_at) {
            tokio::fs::remove_file(cfg.dir.join(&a.name)).await?;
            removed.push(a.name);
        }
    }
    Ok(removed)
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Tables du schéma public (hors table des migrations).
pub async fn public_tables(conn: &mut sqlx::PgConnection) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p') AND c.relname <> '_sqlx_migrations'
         ORDER BY c.relname",
    )
    .fetch_all(conn)
    .await?)
}

/// Exporte la base dans `dir` (un fichier par table), dans un instantané cohérent.
/// Export en clair : dossier en 0700, fichiers en 0600.
///
/// Retourne aussi les fichiers attendus dans l'archive (chemins sous `documents/`).
async fn dump_database(
    pool: &PgPool,
    dir: &Path,
    version: &str,
) -> Result<(Manifest, HashSet<String>)> {
    crate::storage::create_private_dir(dir).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let migrations: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&mut *tx)
            .await?;
    let documents: i64 = sqlx::query_scalar("SELECT count(*) FROM documents")
        .fetch_one(&mut *tx)
        .await?;
    let files: i64 = sqlx::query_scalar("SELECT count(*) FROM document_files")
        .fetch_one(&mut *tx)
        .await?;
    let expected = document_paths(&mut *tx).await?;
    let mut tables = Vec::new();
    for name in public_tables(&mut tx).await? {
        if SKIPPED_TABLES.contains(&name.as_str()) {
            continue;
        }
        let path = dir.join(format!("{name}.copy"));
        let file = tokio::fs::File::from_std(crate::storage::create_private_file(&path)?);
        let mut out = tokio::io::BufWriter::new(file);
        let mut rows = 0u64;
        {
            let mut stream = tx
                .copy_out_raw(&format!("COPY public.{} TO STDOUT", quote_ident(&name)))
                .await?;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                rows += chunk.iter().filter(|b| **b == b'\n').count() as u64;
                out.write_all(&chunk).await?;
            }
        }
        out.flush().await?;
        tables.push(TableInfo { name, rows });
    }
    tx.commit().await?;
    let manifest = Manifest {
        format: FORMAT.into(),
        created_at: Utc::now(),
        gedeon_version: version.into(),
        migrations,
        tables,
        documents,
        files,
    };
    Ok((manifest, expected))
}

/// Fichiers (originaux et versions OCR) enregistrés en base : chemins sous `documents/`.
async fn document_paths<'e>(db: impl sqlx::PgExecutor<'e>) -> Result<HashSet<String>> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT d.storage_path || '/' || n FROM document_files f
         JOIN documents d ON d.id = f.document_id
         CROSS JOIN LATERAL unnest(ARRAY[f.stored_name, f.ocr_name]) AS n
         WHERE n IS NOT NULL",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .collect())
}

struct ArchiveInput {
    target: PathBuf,
    recipients: Vec<Box<dyn age::Recipient + Send>>,
    manifest: Vec<u8>,
    secret_key: String,
    config_file: Option<PathBuf>,
    db_dir: PathBuf,
    tables: Vec<String>,
    data_dir: PathBuf,
    /// Fichiers attendus, chemins sous `documents/`.
    expected: HashSet<String>,
}

/// Contenu archivé.
struct Written {
    archived: u64,
    vanished: u64,
    sha256: String,
    /// Fichiers attendus, absents du disque.
    missing: HashSet<String>,
}

/// Crée une sauvegarde puis applique la rétention. Si des fichiers de documents manquent
/// sur le disque, la sauvegarde est en échec : l'archive est gardée à part et aucune bonne
/// archive n'est supprimée (issue #148).
pub async fn create(
    pool: &PgPool,
    storage: &Storage,
    config: &Config,
    config_file: Option<&Path>,
    version: &str,
) -> Result<Report> {
    let recipients = recipients(&config.backup)?;
    let dir = &config.backup.dir;
    tokio::fs::create_dir_all(dir).await?;
    let data_dir = &config.storage.data_dir;
    if dir.starts_with(data_dir.join("documents")) {
        return Err(Error::Config(
            "backup.dir ne doit pas se trouver dans le dossier des documents".into(),
        ));
    }

    let mut lock = pool.acquire().await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_KEY)
        .fetch_one(&mut *lock)
        .await?;
    if !locked {
        return Err(Error::Conflict("une sauvegarde est déjà en cours".into()));
    }

    // Le verrou est lié à la connexion, qui retourne ensuite dans le pool : il doit
    // être libéré dans tous les cas, y compris si le dossier de travail est inaccessible.
    let work = match storage.work_dir().await {
        Ok(w) => w,
        Err(e) => {
            let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
                .bind(LOCK_KEY)
                .execute(&mut *lock)
                .await;
            return Err(e);
        }
    };
    let result = async {
        let db_dir = work.join("db");
        let (manifest, expected) = dump_database(pool, &db_dir, version).await?;
        let documents = manifest.documents;
        let name = archive_name(manifest.created_at);
        let target = dir.join(&name);
        let input = ArchiveInput {
            target: target.clone(),
            recipients,
            manifest: serde_json::to_vec_pretty(&manifest)
                .map_err(|e| Error::Io(std::io::Error::other(e)))?,
            secret_key: config.security.secret_key_text()?,
            config_file: config_file.filter(|p| p.is_file()).map(Path::to_path_buf),
            db_dir,
            tables: manifest.tables.iter().map(|t| t.name.clone()).collect(),
            data_dir: data_dir.clone(),
            expected,
        };
        let written = tokio::task::spawn_blocking(move || write_archive(&input)).await??;
        if !written.missing.is_empty() {
            // Purgés ou remplacés pendant la sauvegarde : absents de la base aussi.
            let now = document_paths(pool).await?;
            let mut lost: Vec<&String> = written.missing.intersection(&now).collect();
            lost.sort();
            if let Some(first) = lost.first() {
                let name = set_incomplete(dir, &name, lost.len()).await?;
                return Err(Error::Processing(format!(
                    "sauvegarde incomplète : {} fichier(s) de documents absents du disque \
                     (par exemple {first}). L'archive {name} est gardée, les précédentes \
                     aussi : vérifiez le dossier de données",
                    lost.len()
                )));
            }
        }
        let size = tokio::fs::metadata(&target).await?.len();
        let pruned = prune(&config.backup).await?;
        remove_incomplete(dir).await?;
        // Planifiée ou lancée à la main : l'empreinte est toujours journalisée (issue #172).
        tracing::info!(
            archive = %target.display(),
            octets = size,
            documents,
            supprimees = pruned.len(),
            sha256 = %written.sha256,
            "sauvegarde terminée"
        );
        Ok(Report {
            archive: target,
            size,
            documents,
            files_archived: written.archived,
            files_vanished: written.vanished,
            pruned,
            sha256: written.sha256,
        })
    }
    .await;
    storage.remove_work_dir(&work).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_KEY)
        .execute(&mut *lock)
        .await;
    result
}

fn header(size: u64, mode: u32) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_size(size);
    h.set_mode(mode);
    h.set_mtime(Utc::now().timestamp().max(0) as u64);
    h.set_entry_type(tar::EntryType::Regular);
    h
}

/// Fichier dont l'empreinte SHA-256 est calculée au fil de l'écriture.
struct HashingWriter<W> {
    inner: W,
    hasher: sha2::Sha256,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Écrit l'archive chiffrée dans un fichier temporaire, puis la renomme. Retourne les
/// fichiers archivés, disparus et manquants, et l'empreinte SHA-256 de l'archive.
fn write_archive(input: &ArchiveInput) -> Result<Written> {
    use std::os::unix::fs::OpenOptionsExt;
    let part = input.target.with_extension("age.part");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    let result = (|| -> Result<Written> {
        let encryptor = age::Encryptor::with_recipients(
            input
                .recipients
                .iter()
                .map(|r| r.as_ref() as &dyn age::Recipient),
        )
        .map_err(|e| Error::Crypto(e.to_string()))?;
        let hashed = HashingWriter {
            inner: file,
            hasher: sha2::Digest::new(),
        };
        let encrypted = encryptor.wrap_output(BufWriter::with_capacity(1 << 20, hashed))?;
        let compressed = zstd::Encoder::new(encrypted, 3)?;
        let mut tar = tar::Builder::new(compressed);
        tar.follow_symlinks(false);

        tar.append_data(
            &mut header(input.manifest.len() as u64, 0o600),
            "manifest.json",
            input.manifest.as_slice(),
        )?;
        let key = format!("{}\n", input.secret_key);
        tar.append_data(
            &mut header(key.len() as u64, 0o600),
            "secret_key",
            key.as_bytes(),
        )?;
        if let Some(cfg) = &input.config_file {
            let data = std::fs::read(cfg)?;
            tar.append_data(
                &mut header(data.len() as u64, 0o600),
                "config/gedeon.toml",
                data.as_slice(),
            )?;
        }
        for t in &input.tables {
            let path = input.db_dir.join(format!("{t}.copy"));
            let mut f = std::fs::File::open(&path)?;
            let len = f.metadata()?.len();
            tar.append_data(&mut header(len, 0o600), format!("db/{t}.copy"), &mut f)?;
        }
        let mut archived = 0;
        let mut vanished = 0;
        let mut missing = input.expected.clone();
        for sub in ["documents", "cache/thumbnails"] {
            let root = input.data_dir.join(sub);
            if root.is_dir() {
                append_tree(
                    &mut tar,
                    &root,
                    &format!("data/{sub}"),
                    &mut archived,
                    &mut vanished,
                    &mut missing,
                )?;
            }
        }
        let compressed = tar.into_inner()?;
        let encrypted = compressed.finish()?;
        let buffered = encrypted.finish()?;
        let hashed = buffered
            .into_inner()
            .map_err(|e| Error::Io(e.into_error()))?;
        hashed.inner.sync_all()?;
        let digest = sha2::Digest::finalize(hashed.hasher);
        let sha256 = digest.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Written {
            archived,
            vanished,
            sha256,
            missing,
        })
    })();
    match result {
        Ok(counts) => {
            std::fs::rename(&part, &input.target)?;
            if let Some(dir) = input.target.parent() {
                std::fs::File::open(dir)?.sync_all()?;
            }
            Ok(counts)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// Ajoute récursivement les fichiers ordinaires de `root` (liens symboliques ignorés) ;
/// ceux de `missing` (chemins sous `documents/`) en sont retirés une fois archivés.
fn append_tree<W: Write>(
    tar: &mut tar::Builder<W>,
    root: &Path,
    prefix: &str,
    archived: &mut u64,
    vanished: &mut u64,
    missing: &mut HashSet<String>,
) -> Result<()> {
    let mut stack = vec![(root.to_path_buf(), prefix.to_owned())];
    while let Some((dir, name)) = stack.pop() {
        let mut entries: Vec<_> = match std::fs::read_dir(&dir) {
            Ok(e) => e.collect::<std::io::Result<_>>()?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Some(file_name) = e.file_name().to_str().map(str::to_owned) else {
                tracing::warn!(chemin = %e.path().display(), "nom de fichier non UTF-8 ignoré");
                continue;
            };
            let path = e.path();
            let entry_name = format!("{name}/{file_name}");
            let ft = match e.file_type() {
                Ok(ft) => ft,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            if ft.is_dir() {
                stack.push((path, entry_name));
            } else if ft.is_file() {
                if file_name.ends_with(".tmp") {
                    continue;
                }
                match std::fs::File::open(&path) {
                    Ok(mut f) => {
                        let len = f.metadata()?.len();
                        tar.append_data(&mut header(len, 0o644), &entry_name, &mut f)?;
                        *archived += 1;
                        if let Some(rel) = entry_name.strip_prefix("data/documents/") {
                            missing.remove(rel);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => *vanished += 1,
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
    Ok(())
}

// --- État et planification ----------------------------------------------------------

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct State {
    pub run_requested: bool,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_archive: Option<String>,
    pub last_size: Option<i64>,
    /// Tentative commencée et pas terminée.
    pub running_since: Option<DateTime<Utc>>,
    /// Première tentative.
    pub first_run_at: Option<DateTime<Utc>>,
}

pub async fn state(pool: &PgPool) -> Result<State> {
    Ok(sqlx::query_as::<_, State>(
        "SELECT run_requested, last_run_at, last_ok_at, last_error, last_archive, last_size,
                running_since, first_run_at
         FROM backup_state",
    )
    .fetch_one(pool)
    .await?)
}

pub async fn request_run(pool: &PgPool) -> Result<()> {
    sqlx::query("UPDATE backup_state SET run_requested = true")
        .execute(pool)
        .await?;
    Ok(())
}

/// Dernier horaire planifié atteint (heure locale), en UTC.
pub fn last_slot(now: DateTime<chrono::Local>, at: NaiveTime) -> Option<DateTime<Utc>> {
    let today = now.date_naive().and_time(at);
    let slot = chrono::Local.from_local_datetime(&today).earliest()?;
    let slot = if slot <= now {
        slot
    } else {
        let yesterday = today - chrono::Duration::days(1);
        chrono::Local.from_local_datetime(&yesterday).earliest()?
    };
    Some(slot.with_timezone(&Utc))
}

/// Tentative commencée et jamais terminée (worker tué, machine arrêtée) : enregistrée comme
/// un échec, donc signalée (issue #171). Pas de nouvel essai avant l'échéance suivante :
/// une sauvegarde qui épuise la mémoire ferait redémarrer le worker en boucle. Retourne
/// vrai si une tentative interrompue a été constatée.
async fn close_interrupted(pool: &PgPool, started: DateTime<Utc>) -> Result<bool> {
    let mut lock = pool.acquire().await?;
    // Verrou pris : une sauvegarde est réellement en cours ailleurs.
    let free: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_KEY)
        .fetch_one(&mut *lock)
        .await?;
    if !free {
        return Ok(false);
    }
    let done = sqlx::query(
        "UPDATE backup_state SET running_since = NULL, last_error = $2 WHERE running_since = $1",
    )
    .bind(started)
    .bind(format!(
        "sauvegarde commencée le {} et interrompue avant la fin (worker arrêté : mémoire \
         insuffisante, redémarrage ?). Relancez-la depuis Paramètres, Sauvegardes",
        started.format("%Y-%m-%d %H:%M UTC")
    ))
    .execute(&mut *lock)
    .await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_KEY)
        .execute(&mut *lock)
        .await;
    Ok(done?.rows_affected() > 0)
}

/// Lance la sauvegarde si elle est demandée ou si l'horaire est passé depuis la
/// dernière tentative. Appelé périodiquement par le worker.
pub async fn run_if_due(
    pool: &PgPool,
    storage: &Storage,
    config: &Config,
    config_file: Option<&Path>,
    version: &str,
) -> Result<Option<Report>> {
    let st = state(pool).await?;
    if let Some(started) = st.running_since
        && close_interrupted(pool, started).await?
    {
        tracing::error!(debut = %started, "sauvegarde interrompue avant la fin");
    }
    let schedule = config.backup.schedule()?;
    let due_by_schedule = match (
        schedule,
        last_slot(chrono::Local::now(), schedule.unwrap_or_default()),
    ) {
        (Some(_), Some(slot)) => st.last_run_at.is_none_or(|last| last < slot),
        _ => false,
    };
    if !st.run_requested && !due_by_schedule {
        return Ok(None);
    }
    sqlx::query(
        "UPDATE backup_state SET run_requested = false, last_run_at = now(),
             running_since = now(), first_run_at = coalesce(first_run_at, now())",
    )
    .execute(pool)
    .await?;
    match create(pool, storage, config, config_file, version).await {
        Ok(report) => {
            sqlx::query(
                "UPDATE backup_state SET last_ok_at = now(), last_error = NULL,
                 running_since = NULL,
                 last_archive = $1, last_size = $2",
            )
            .bind(
                report
                    .archive
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned()),
            )
            .bind(i64::try_from(report.size).unwrap_or(i64::MAX))
            .execute(pool)
            .await?;
            Ok(Some(report))
        }
        Err(e) => {
            sqlx::query("UPDATE backup_state SET last_error = $1, running_since = NULL")
                .bind(e.to_string())
                .execute(pool)
                .await?;
            Err(e)
        }
    }
}

/// Résumé lisible des tables d'un manifeste (pour les rapports).
pub fn table_counts(m: &Manifest) -> BTreeMap<String, u64> {
    m.tables.iter().map(|t| (t.name.clone(), t.rows)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn cle_generee_dechiffre_ce_qui_est_chiffre_vers_sa_cle_publique() {
        use age::secrecy::ExposeSecret;
        let key = generate_key();
        assert!(key.public_key.starts_with("age1pq1"));
        let text = key.identity_file.expose_secret();
        assert!(text.contains(&format!("# public key: {}\n", key.public_key)));
        assert!(text.contains("\nAGE-SECRET-KEY-PQ-1"));
        // La clé publique est acceptée par la configuration des sauvegardes.
        let cfg = BackupConfig {
            recipients: vec![key.public_key.clone()],
            ..BackupConfig::default()
        };
        let recipients = recipients(&cfg).unwrap();
        let mut out = Vec::new();
        let mut w = age::Encryptor::with_recipients(recipients.iter().map(|r| r.as_ref() as _))
            .unwrap()
            .wrap_output(&mut out)
            .unwrap();
        w.write_all(b"archive").unwrap();
        w.finish().unwrap();
        // Le fichier d'identité se relit comme le fait `gedeon restore`.
        let identities = age::IdentityFile::from_buffer(text.as_bytes())
            .unwrap()
            .into_identities()
            .unwrap();
        let mut r = age::Decryptor::new(&out[..])
            .unwrap()
            .decrypt(identities.iter().map(|i| i.as_ref() as &dyn age::Identity))
            .unwrap();
        let mut plain = Vec::new();
        std::io::Read::read_to_end(&mut r, &mut plain).unwrap();
        assert_eq!(plain, b"archive");
    }

    #[test]
    fn noms_d_archive() {
        let d = at("2026-12-12T03:00:05Z");
        let n = archive_name(d);
        assert_eq!(n, "gedeon-20261212-030005.tar.zst.age");
        assert_eq!(parse_archive_name(&n), Some(d));
        assert_eq!(parse_archive_name("autre.tar.zst.age"), None);
        assert_eq!(
            parse_archive_name("gedeon-20261212-030005.tar.zst.age.part"),
            None
        );
    }

    #[test]
    fn retention() {
        // Une sauvegarde par jour pendant 120 jours, plus une seconde le dernier jour.
        let start = at("2026-08-15T03:00:00Z");
        let mut dates: Vec<_> = (0..120)
            .map(|i| start + chrono::Duration::days(i))
            .collect();
        let last = *dates.last().unwrap() + chrono::Duration::hours(6);
        dates.push(last);
        let keep = retained(&dates, 7, 4, 12);
        assert!(keep.contains(&last));
        // 7 jours (dont le dernier, avec sa sauvegarde la plus récente seulement),
        // + semaines et mois plus anciens.
        let last_day_first = last - chrono::Duration::hours(6);
        assert!(!keep.contains(&last_day_first));
        let daily = dates
            .iter()
            .filter(|d| **d > last - chrono::Duration::days(7) && keep.contains(d))
            .count();
        assert_eq!(daily, 7);
        // Mois : août à décembre (5 mois couverts), la plus récente de chacun.
        assert!(keep.contains(&at("2026-08-31T03:00:00Z")));
        assert!(!keep.contains(&at("2026-08-30T03:00:00Z")));
        assert!(keep.len() <= 7 + 4 + 12);
        // Une seule archive : toujours conservée.
        assert_eq!(retained(&[start], 1, 0, 0).len(), 1);
    }

    #[test]
    fn creneau_planifie() {
        use chrono::Local;
        let at3 = NaiveTime::from_hms_opt(3, 0, 0).unwrap();
        let morning = Local.with_ymd_and_hms(2026, 12, 12, 9, 0, 0).unwrap();
        let night = Local.with_ymd_and_hms(2026, 12, 12, 1, 0, 0).unwrap();
        assert_eq!(
            last_slot(morning, at3).unwrap(),
            Local
                .with_ymd_and_hms(2026, 12, 12, 3, 0, 0)
                .unwrap()
                .with_timezone(&Utc)
        );
        assert_eq!(
            last_slot(night, at3).unwrap(),
            Local
                .with_ymd_and_hms(2026, 12, 11, 3, 0, 0)
                .unwrap()
                .with_timezone(&Utc)
        );
    }
}
