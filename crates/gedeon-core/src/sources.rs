//! Sources automatiques : dossier surveillé (F-02) et boîte IMAP (F-03).
//!
//! Les sources sont paramétrées en base par un administrateur ; le worker les
//! relève à intervalle régulier. Le mot de passe IMAP est chiffré avec la clé
//! maîtresse et n'est jamais renvoyé par l'API ni écrit dans les journaux.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::config::SourcesConfig;
use crate::crypto::{Redacted, SecretBox, Slot};
use crate::documents::{self, Incoming, IngestOptions};
use crate::shipments;
use crate::storage::Storage;
use crate::{Error, Result};

/// Priorité des documents reçus automatiquement (entre interactif et rattrapage).
const PRIORITY_SOURCE: i16 = 50;
/// Nombre maximal d'éléments (fichiers, messages) traités par relève.
const MAX_PER_RUN: usize = 100;
/// Images plus petites ignorées dans les courriels (logos de signature).
const MIN_INLINE_IMAGE: usize = 15 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "source_kind", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Folder,
    Imap,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FolderSettings {
    /// Sous-dossier de `sources.watch_root`.
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AfterImport {
    /// Déplacer le message dans `move_to`.
    #[default]
    Move,
    Delete,
    MarkRead,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImapSettings {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    #[serde(default = "default_mailbox")]
    pub mailbox: String,
    /// Adresses (`nom@domaine.ch`) ou domaines (`@domaine.ch`) autorisés.
    pub allowed_senders: Vec<String>,
    #[serde(default)]
    pub after: AfterImport,
    #[serde(default = "default_move_to")]
    pub move_to: String,
    /// Conserver le texte du message, en fichier texte joint au document.
    #[serde(default)]
    pub keep_body: bool,
}

fn default_port() -> u16 {
    993
}
fn default_mailbox() -> String {
    "INBOX".into()
}
fn default_move_to() -> String {
    "Gedeon".into()
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Source {
    pub id: Uuid,
    pub kind: SourceKind,
    pub name: String,
    pub enabled: bool,
    pub settings: Value,
    #[serde(skip)]
    pub secret: Option<Vec<u8>>,
    #[sqlx(skip)]
    pub has_password: bool,
    pub tag_ids: Vec<Uuid>,
    pub interval_secs: i32,
    pub run_requested: bool,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_report: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Deserialize)]
pub struct SourceInput {
    pub kind: SourceKind,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub settings: Value,
    /// Mot de passe IMAP : absent = inchangé.
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub tag_ids: Vec<Uuid>,
    pub interval_secs: Option<i32>,
}

// Écrit à la main : le mot de passe n'apparaît jamais dans une trace.
impl std::fmt::Debug for SourceInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceInput")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("settings", &self.settings)
            .field("password", &Redacted(&self.password))
            .field("tag_ids", &self.tag_ids)
            .field("interval_secs", &self.interval_secs)
            .finish()
    }
}

fn yes() -> bool {
    true
}

/// Compte rendu d'une relève.
#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub imported: u32,
    pub duplicates: u32,
    pub rejected: u32,
    pub ignored: u32,
    /// Détail des événements notables (50 au plus).
    pub events: Vec<String>,
}

impl Report {
    fn event(&mut self, text: impl Into<String>) {
        if self.events.len() < 50 {
            self.events.push(text.into());
        }
    }

    fn record(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Imported(_) => self.imported += 1,
            Outcome::Duplicate(why) => {
                self.duplicates += 1;
                self.event(why);
            }
            Outcome::Rejected(why) => {
                self.rejected += 1;
                self.event(why);
            }
        }
    }
}

// --- Validation ---------------------------------------------------------------------

fn valid_subdir(path: &str) -> Result<PathBuf> {
    let p = Path::new(path.trim());
    let ok = !path.trim().is_empty()
        && path.len() <= 200
        && p.components().all(|c| match c {
            Component::Normal(s) => !s.to_string_lossy().starts_with('.'),
            _ => false,
        });
    if !ok {
        return Err(Error::Validation(
            "dossier invalide : chemin relatif à la racine des dossiers surveillés, sans « .. »"
                .into(),
        ));
    }
    Ok(p.to_path_buf())
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !host.starts_with(['-', '.'])
}

fn valid_mailbox(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 200
        && !name
            .chars()
            .any(|c| c.is_control() || c == '"' || c == '\\')
}

/// Vérifie et normalise les paramètres d'une source.
fn normalize(kind: SourceKind, settings: &Value) -> Result<Value> {
    let bad = |e: serde_json::Error| Error::Validation(format!("paramètres invalides : {e}"));
    match kind {
        SourceKind::Folder => {
            let mut s: FolderSettings = serde_json::from_value(settings.clone()).map_err(bad)?;
            s.path = valid_subdir(&s.path)?.to_string_lossy().into_owned();
            Ok(serde_json::to_value(s).map_err(json)?)
        }
        SourceKind::Imap => {
            let mut s: ImapSettings = serde_json::from_value(settings.clone()).map_err(bad)?;
            s.host = s.host.trim().to_ascii_lowercase();
            if !valid_host(&s.host) {
                return Err(Error::Validation("serveur IMAP invalide".into()));
            }
            if s.port == 0 {
                return Err(Error::Validation("port invalide".into()));
            }
            s.username = s.username.trim().to_owned();
            if s.username.is_empty() || s.username.chars().count() > 200 {
                return Err(Error::Validation("identifiant IMAP invalide".into()));
            }
            s.mailbox = s.mailbox.trim().to_owned();
            s.move_to = s.move_to.trim().to_owned();
            if !valid_mailbox(&s.mailbox)
                || (s.after == AfterImport::Move && !valid_mailbox(&s.move_to))
            {
                return Err(Error::Validation("nom de dossier IMAP invalide".into()));
            }
            if s.after == AfterImport::Move && s.move_to.eq_ignore_ascii_case(&s.mailbox) {
                return Err(Error::Validation(
                    "le dossier de destination doit différer du dossier relevé".into(),
                ));
            }
            let mut senders = Vec::new();
            for a in &s.allowed_senders {
                let a = a.trim().to_lowercase();
                if a.is_empty() {
                    continue;
                }
                let at = a.find('@');
                let ok = a.len() <= 254
                    && at.is_some_and(|i| a[i + 1..].contains('.'))
                    && a.matches('@').count() == 1
                    && !a.chars().any(|c| c.is_whitespace() || c == ',');
                if !ok {
                    return Err(Error::Validation(format!(
                        "expéditeur invalide : « {a} » (adresse complète ou @domaine)"
                    )));
                }
                if !senders.contains(&a) {
                    senders.push(a);
                }
            }
            if senders.is_empty() || senders.len() > 100 {
                return Err(Error::Validation(
                    "indiquez de 1 à 100 expéditeurs autorisés".into(),
                ));
            }
            s.allowed_senders = senders;
            Ok(serde_json::to_value(s).map_err(json)?)
        }
    }
}

async fn check_tags(pool: &PgPool, tags: &[Uuid]) -> Result<()> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE id = ANY($1)")
        .bind(tags)
        .fetch_one(pool)
        .await?;
    if n as usize != tags.len() {
        return Err(Error::Validation("étiquette inconnue".into()));
    }
    Ok(())
}

// --- CRUD ----------------------------------------------------------------------------

const SELECT: &str = "SELECT id, kind, name, enabled, settings, secret, tag_ids, interval_secs,
    run_requested, last_run_at, last_ok_at, last_error, last_report, created_at FROM sources";

fn finish(mut s: Source) -> Source {
    s.has_password = s.secret.is_some();
    s
}

pub async fn list(pool: &PgPool) -> Result<Vec<Source>> {
    let rows: Vec<Source> = sqlx::query_as(&format!("{SELECT} ORDER BY lower(name)"))
        .fetch_all(pool)
        .await?;
    Ok(rows.into_iter().map(finish).collect())
}

pub async fn get(pool: &PgPool, id: Uuid) -> Result<Source> {
    let s: Source = sqlx::query_as(&format!("{SELECT} WHERE id = $1"))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(Error::NotFound)?;
    Ok(finish(s))
}

fn conflict(e: sqlx::Error, name: &str) -> Error {
    match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            Error::Conflict(format!("une source « {name} » existe déjà"))
        }
        e => e.into(),
    }
}

fn prepare(input: &SourceInput) -> Result<(String, Value, i32)> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Error::Validation(
            "le nom doit compter de 1 à 100 caractères".into(),
        ));
    }
    let settings = normalize(input.kind, &input.settings)?;
    let default = if input.kind == SourceKind::Folder {
        60
    } else {
        300
    };
    let interval = input.interval_secs.unwrap_or(default);
    if !(30..=86_400).contains(&interval) {
        return Err(Error::Validation(
            "intervalle : de 30 secondes à 24 heures".into(),
        ));
    }
    if input.tag_ids.len() > 20 {
        return Err(Error::Validation("20 étiquettes au plus".into()));
    }
    Ok((name, settings, interval))
}

fn seal_password(secrets: &SecretBox, id: Uuid, password: &str) -> Result<Vec<u8>> {
    if password.is_empty() || password.len() > 1000 {
        return Err(Error::Validation("mot de passe IMAP invalide".into()));
    }
    secrets.seal(password.as_bytes(), Slot::SourcePassword(id))
}

pub async fn create(pool: &PgPool, secrets: &SecretBox, input: &SourceInput) -> Result<Source> {
    let (name, settings, interval) = prepare(input)?;
    check_tags(pool, &input.tag_ids).await?;
    let id = Uuid::now_v7();
    let secret = match (input.kind, input.password.as_deref()) {
        (SourceKind::Imap, Some(p)) => Some(seal_password(secrets, id, p)?),
        (SourceKind::Imap, None) => {
            return Err(Error::Validation("mot de passe IMAP requis".into()));
        }
        (SourceKind::Folder, _) => None,
    };
    sqlx::query(
        "INSERT INTO sources (id, kind, name, enabled, settings, secret, tag_ids, interval_secs)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(input.kind)
    .bind(&name)
    .bind(input.enabled)
    .bind(&settings)
    .bind(secret)
    .bind(&input.tag_ids)
    .bind(interval)
    .execute(pool)
    .await
    .map_err(|e| conflict(e, &name))?;
    get(pool, id).await
}

pub async fn update(
    pool: &PgPool,
    secrets: &SecretBox,
    id: Uuid,
    input: &SourceInput,
) -> Result<Source> {
    let current = get(pool, id).await?;
    if current.kind != input.kind {
        return Err(Error::Validation(
            "le type d'une source ne peut pas changer".into(),
        ));
    }
    let (name, settings, interval) = prepare(input)?;
    check_tags(pool, &input.tag_ids).await?;
    let secret = match (input.kind, input.password.as_deref()) {
        (SourceKind::Imap, Some(p)) => Some(seal_password(secrets, id, p)?),
        _ => current.secret,
    };
    sqlx::query(
        "UPDATE sources SET name = $2, enabled = $3, settings = $4, secret = $5, tag_ids = $6,
         interval_secs = $7 WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(input.enabled)
    .bind(&settings)
    .bind(secret)
    .bind(&input.tag_ids)
    .bind(interval)
    .execute(pool)
    .await
    .map_err(|e| conflict(e, &name))?;
    get(pool, id).await
}

pub async fn delete(pool: &PgPool, id: Uuid) -> Result<()> {
    let r = sqlx::query("DELETE FROM sources WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

/// Demande une relève au prochain passage du worker.
pub async fn request_run(pool: &PgPool, id: Uuid) -> Result<()> {
    let r = sqlx::query("UPDATE sources SET run_requested = true WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

/// Retire une étiquette supprimée des sources (ou la remplace après fusion).
pub async fn forget_tag(pool: &PgPool, tag: Uuid, replacement: Option<Uuid>) -> Result<()> {
    sqlx::query(
        "UPDATE sources SET tag_ids = ARRAY(SELECT DISTINCT x FROM unnest(
             array_replace(tag_ids, $1, $2)) AS x WHERE x IS NOT NULL)
         WHERE $1 = ANY(tag_ids)",
    )
    .bind(tag)
    .bind(replacement)
    .execute(pool)
    .await?;
    Ok(())
}

// --- Relève --------------------------------------------------------------------------

/// Résultat de l'intégration d'un fichier reçu.
enum Outcome {
    Imported(Uuid),
    Duplicate(String),
    Rejected(String),
}

pub struct Runner {
    pool: PgPool,
    storage: Storage,
    secrets: SecretBox,
    config: SourcesConfig,
    max_file_bytes: u64,
}

impl Runner {
    pub fn new(
        pool: PgPool,
        storage: Storage,
        secrets: SecretBox,
        config: SourcesConfig,
        max_file_bytes: u64,
    ) -> Self {
        Self {
            pool,
            storage,
            secrets,
            config,
            max_file_bytes,
        }
    }

    /// Relève les sources actives arrivées à échéance (ou demandées).
    pub async fn run_due(&self) -> Result<usize> {
        let due: Vec<Source> = sqlx::query_as(&format!(
            "{SELECT} WHERE enabled AND (run_requested OR last_run_at IS NULL
                 OR last_run_at + make_interval(secs => interval_secs) <= now())
             ORDER BY last_run_at NULLS FIRST LIMIT 10"
        ))
        .fetch_all(&self.pool)
        .await?;
        let n = due.len();
        for src in due {
            sqlx::query(
                "UPDATE sources SET run_requested = false, last_run_at = now() WHERE id = $1",
            )
            .bind(src.id)
            .execute(&self.pool)
            .await?;
            let started = std::time::Instant::now();
            let result = tokio::time::timeout(Duration::from_secs(900), self.run(&src))
                .await
                .unwrap_or_else(|_| {
                    Err(Error::Processing(
                        "relève interrompue (plus de 15 minutes)".into(),
                    ))
                });
            match result {
                Ok(report) => {
                    if report.imported + report.duplicates + report.rejected + report.ignored > 0 {
                        tracing::info!(
                            source = %src.name,
                            importes = report.imported,
                            doublons = report.duplicates,
                            refuses = report.rejected,
                            ignores = report.ignored,
                            duree_ms = started.elapsed().as_millis() as u64,
                            "relève terminée"
                        );
                    }
                    sqlx::query(
                        "UPDATE sources SET last_ok_at = now(), last_error = NULL, last_report = $2 WHERE id = $1",
                    )
                    .bind(src.id)
                    .bind(serde_json::to_value(&report).map_err(json)?)
                    .execute(&self.pool)
                    .await?;
                }
                Err(e) => {
                    let msg: String = e.to_string().chars().take(500).collect();
                    tracing::warn!(source = %src.name, erreur = %msg, "échec de la relève");
                    sqlx::query("UPDATE sources SET last_error = $2 WHERE id = $1")
                        .bind(src.id)
                        .bind(msg)
                        .execute(&self.pool)
                        .await?;
                }
            }
        }
        Ok(n)
    }

    pub async fn run(&self, src: &Source) -> Result<Report> {
        match src.kind {
            SourceKind::Folder => {
                let s: FolderSettings =
                    serde_json::from_value(src.settings.clone()).map_err(json)?;
                let dir = self.config.watch_root.join(valid_subdir(&s.path)?);
                self.run_folder(src, &dir).await
            }
            SourceKind::Imap => {
                let s: ImapSettings = serde_json::from_value(src.settings.clone()).map_err(json)?;
                let secret = src
                    .secret
                    .as_deref()
                    .ok_or_else(|| Error::Processing("mot de passe IMAP manquant".into()))?;
                let password =
                    String::from_utf8(self.secrets.open(secret, Slot::SourcePassword(src.id))?)
                        .map_err(|_| Error::Processing("mot de passe IMAP illisible".into()))?;
                self.run_imap(src, &s, &password).await
            }
        }
    }

    /// Intègre un fichier en zone de dépôt comme nouveau document « à classer ».
    async fn integrate(
        &self,
        src: &Source,
        incoming: Incoming,
        companions: Vec<Incoming>,
        source_label: &str,
        notes: &str,
    ) -> Result<Outcome> {
        let name = incoming.original_name.clone();
        let ingested = documents::ingest_with_companions(
            &self.pool,
            &self.storage,
            vec![incoming],
            companions,
            IngestOptions {
                title: None,
                source: source_label,
                created_by: None,
                allow_duplicates: false,
                priority: PRIORITY_SOURCE,
            },
        )
        .await?;
        if let Some(doc) = ingested.document {
            let id = doc.summary.id;
            if !src.tag_ids.is_empty() {
                sqlx::query(
                    "INSERT INTO document_tags (document_id, tag_id)
                     SELECT $1, unnest($2::uuid[]) ON CONFLICT DO NOTHING",
                )
                .bind(id)
                .bind(&src.tag_ids)
                .execute(&self.pool)
                .await?;
                // Étiquettes fixées par la source d'arrivée : candidats (F-06, F-64),
                // à la confiance réglée.
                let arrival = crate::candidates::pct(
                    crate::candidates::settings(&self.pool).await?.conf_arrival,
                );
                let new: Vec<_> = src
                    .tag_ids
                    .iter()
                    .map(|t| {
                        crate::candidates::New::new(
                            crate::candidates::Key::Tag(*t),
                            crate::candidates::Val::Tag(true),
                            crate::candidates::Source::Import,
                            "arrival",
                            arrival,
                        )
                        .because(format!("source « {} »", src.name))
                    })
                    .collect();
                let mut conn = self.pool.acquire().await?;
                crate::candidates::add(&mut conn, id, &new).await?;
            }
            if !notes.is_empty() {
                sqlx::query("UPDATE documents SET notes = $2 WHERE id = $1")
                    .bind(id)
                    .bind(notes)
                    .execute(&self.pool)
                    .await?;
            }
            documents::sync_metadata(&self.pool, &self.storage, id).await?;
            return Ok(Outcome::Imported(id));
        }
        if let Some(d) = ingested.duplicates.first() {
            return Ok(Outcome::Duplicate(format!(
                "{name} : déjà présent dans « {} »",
                d.title
            )));
        }
        let reason = ingested
            .rejected
            .first()
            .map(|r| r.reason.clone())
            .unwrap_or_else(|| "refusé".into());
        Ok(Outcome::Rejected(format!("{name} : {reason}")))
    }

    // --- Dossier surveillé ---

    async fn run_folder(&self, src: &Source, dir: &Path) -> Result<Report> {
        let mut report = Report::default();
        if !tokio::fs::try_exists(dir).await.unwrap_or(false) {
            return Err(Error::Processing(format!(
                "dossier introuvable : {}",
                dir.display()
            )));
        }
        // 1. Fichiers candidats, avec taille et date de modification.
        let mut candidates = Vec::new();
        let mut entries = tokio::fs::read_dir(dir).await?;
        while let Some(e) = entries.next_entry().await? {
            let name = e.file_name().to_string_lossy().into_owned();
            if ignored_name(&name) {
                continue;
            }
            // Pas de lien symbolique : il pourrait désigner un fichier hors du dossier.
            let meta = tokio::fs::symlink_metadata(e.path()).await?;
            if !meta.is_file() {
                continue;
            }
            candidates.push((e.path(), name, meta.len(), meta.modified().ok()));
            if candidates.len() >= MAX_PER_RUN {
                break;
            }
        }
        if candidates.is_empty() {
            return Ok(report);
        }
        // 2. Fichier complet : taille et date inchangées après quelques secondes.
        tokio::time::sleep(Duration::from_secs(3)).await;
        for (path, name, len, mtime) in candidates {
            let Ok(meta) = tokio::fs::symlink_metadata(&path).await else {
                continue;
            };
            let recent = meta
                .modified()
                .ok()
                .and_then(|m| SystemTime::now().duration_since(m).ok())
                .is_none_or(|age| age < Duration::from_secs(5));
            if meta.len() != len || meta.modified().ok() != mtime || recent || len == 0 {
                continue; // encore en cours d'écriture : prochaine relève
            }
            if len > self.max_file_bytes {
                report.rejected += 1;
                let why = format!("{name} : fichier trop volumineux");
                set_aside(dir, &path, &name, "erreurs", &why).await;
                report.event(why);
                continue;
            }
            let staged = self.storage.stage_copy(&path).await?;
            let outcome = self
                .integrate(
                    src,
                    Incoming {
                        original_name: name.clone(),
                        staged,
                    },
                    Vec::new(),
                    "folder",
                    "",
                )
                .await?;
            match outcome {
                Outcome::Imported(_) => {
                    report.imported += 1;
                    if let Err(e) = tokio::fs::remove_file(&path).await {
                        report.event(format!("{name} : importé mais non retiré du dossier ({e})"));
                    }
                }
                Outcome::Duplicate(why) => {
                    report.duplicates += 1;
                    set_aside(dir, &path, &name, "doublons", &why).await;
                    report.event(why);
                }
                Outcome::Rejected(why) => {
                    report.rejected += 1;
                    set_aside(dir, &path, &name, "erreurs", &why).await;
                    report.event(why);
                }
            }
        }
        Ok(report)
    }

    // --- Boîte IMAP ---

    async fn run_imap(&self, src: &Source, s: &ImapSettings, password: &str) -> Result<Report> {
        use futures_util::TryStreamExt;

        let mut report = Report::default();
        let tls = self.connect_tls(&s.host, s.port).await?;
        let mut client = async_imap::Client::new(tls);
        client
            .read_response()
            .await
            .map_err(imap_io)?
            .ok_or_else(|| {
                Error::Processing("IMAP : pas de message d'accueil du serveur".into())
            })?;
        let mut session = client
            .login(&s.username, password)
            .await
            .map_err(|(e, _)| Error::Processing(format!("IMAP : connexion refusée ({e})")))?;
        session.select(&s.mailbox).await.map_err(imap)?;
        let mut uids: Vec<u32> = session
            .uid_search("UNSEEN")
            .await
            .map_err(imap)?
            .into_iter()
            .collect();
        uids.sort_unstable();
        uids.truncate(MAX_PER_RUN);
        // UID EXPUNGE (UIDPLUS) n'efface que les messages traités ; sans lui, les
        // messages sont seulement marqués supprimés (un EXPUNGE général effacerait
        // aussi ceux marqués par un autre logiciel de messagerie).
        let uidplus = !uids.is_empty()
            && session
                .capabilities()
                .await
                .map_err(imap)?
                .has_str("UIDPLUS");
        if s.after == AfterImport::Move && !uids.is_empty() {
            // Création du dossier de destination s'il n'existe pas (erreur ignorée s'il existe).
            let _ = session.create(&s.move_to).await;
        }
        let limit = self
            .max_file_bytes
            .saturating_mul(2)
            .min(u64::from(u32::MAX));

        for uid in uids {
            let set = uid.to_string();
            // Taille d'abord : un message démesuré n'est pas téléchargé.
            let sizes: Vec<_> = session
                .uid_fetch(&set, "RFC822.SIZE")
                .await
                .map_err(imap)?
                .try_collect()
                .await
                .map_err(imap)?;
            let size = sizes.first().and_then(|f| f.size).unwrap_or(0);
            if u64::from(size) > limit {
                report.rejected += 1;
                report.event(format!(
                    "message {uid} trop volumineux ({} Mo)",
                    size / 1_048_576
                ));
                mark_seen(&mut session, &set).await?;
                continue;
            }
            let fetched: Vec<_> = session
                .uid_fetch(&set, "BODY.PEEK[]")
                .await
                .map_err(imap)?
                .try_collect()
                .await
                .map_err(imap)?;
            let Some(raw) = fetched.first().and_then(|f| f.body()).map(<[u8]>::to_vec) else {
                continue;
            };
            drop(fetched);
            if !self.import_message(src, s, &raw, &mut report).await? {
                // Message ignoré (expéditeur) : marqué lu, laissé en place.
                mark_seen(&mut session, &set).await?;
                continue;
            }
            // Message traité : rangé selon la configuration.
            match s.after {
                AfterImport::MarkRead => mark_seen(&mut session, &set).await?,
                AfterImport::Delete => {
                    mark_seen(&mut session, &set).await?;
                    remove_message(&mut session, &set, uidplus).await?;
                }
                AfterImport::Move => {
                    mark_seen(&mut session, &set).await?;
                    if session.uid_mv(&set, &s.move_to).await.is_err() {
                        // Serveur sans MOVE : copie puis suppression.
                        session.uid_copy(&set, &s.move_to).await.map_err(imap)?;
                        remove_message(&mut session, &set, uidplus).await?;
                    }
                }
            }
        }
        let _ = session.logout().await;
        Ok(report)
    }

    /// Intègre un message reçu : pièces jointes et, si demandé, son texte.
    /// Retourne `false` si le message est ignoré (expéditeur refusé).
    pub async fn import_message(
        &self,
        src: &Source,
        s: &ImapSettings,
        raw: &[u8],
        report: &mut Report,
    ) -> Result<bool> {
        let mail = parse_mail(raw);
        let sender = mail.from.clone().unwrap_or_default();
        if let Some(why) = &mail.spoofed {
            // L'adresse « From » se falsifie : le verdict du serveur de réception prime.
            report.ignored += 1;
            report.event(format!(
                "message de « {} » ignoré (authentification de l'expéditeur en échec : {why}) : {}",
                if sender.is_empty() { "?" } else { &sender },
                mail.subject
            ));
            return Ok(false);
        }
        if !sender_allowed(&sender, &s.allowed_senders) {
            report.ignored += 1;
            report.event(format!(
                "message de « {} » ignoré (expéditeur non autorisé) : {}",
                if sender.is_empty() { "?" } else { &sender },
                mail.subject
            ));
            return Ok(false);
        }
        let notes = format!(
            "Reçu par e-mail de {sender}{}\nObjet : {}",
            mail.date
                .as_deref()
                .map(|d| format!(" le {d}"))
                .unwrap_or_default(),
            mail.subject
        );
        // Texte du message : fichier joint au document issu de la pièce jointe.
        let body = (s.keep_body && !mail.body.trim().is_empty()).then(|| mail.body.into_bytes());
        let mut items: Vec<(String, Vec<u8>, bool)> = mail
            .attachments
            .into_iter()
            .map(|(name, data)| (name, data, false))
            .collect();
        let body_alone = match (&body, items.len()) {
            (Some(_), 0) => true,
            (Some(_), n) => body_placement(n) == BodyPlacement::Separate,
            (None, _) => false,
        };
        if body_alone && let Some(b) = &body {
            // Sans pièce jointe : le texte du message devient le document.
            let title = safe_name(&mail.subject, "message");
            items.push((format!("{title}.txt"), b.clone(), true));
        }
        if items.is_empty() {
            report.ignored += 1;
            report.event(format!(
                "« {} » : aucune pièce jointe exploitable",
                mail.subject
            ));
        }
        let attached_count = items.iter().filter(|i| !i.2).count();
        // Documents créés depuis ce courriel : un envoi s'il y en a plusieurs.
        let mut created = Vec::new();
        for (index, (name, data, is_body)) in items.into_iter().enumerate() {
            if data.len() as u64 > self.max_file_bytes {
                report.rejected += 1;
                report.event(format!("{name} : fichier trop volumineux"));
                continue;
            }
            let staged = self.storage.stage_bytes(&data, self.max_file_bytes).await?;
            let mut companions = Vec::new();
            if !is_body
                && let Some(b) = &body
                && body_joined(body_placement(attached_count), index)
                && b.len() as u64 <= self.max_file_bytes
            {
                companions.push(Incoming {
                    original_name: BODY_FILE_NAME.into(),
                    staged: self.storage.stage_bytes(b, self.max_file_bytes).await?,
                });
            }
            let joined = !companions.is_empty();
            let outcome = self
                .integrate(
                    src,
                    Incoming {
                        original_name: name,
                        staged,
                    },
                    companions,
                    "email",
                    &notes,
                )
                .await?;
            let rejected = matches!(outcome, Outcome::Rejected(_));
            if let Outcome::Imported(id) = outcome {
                created.push(id);
            }
            report.record(outcome);
            // Pièce jointe refusée (type non pris en charge…) : le texte du message
            // est conservé seul plutôt que perdu.
            if rejected
                && joined
                && let Some(b) = &body
            {
                let title = safe_name(&mail.subject, "message");
                let staged = self.storage.stage_bytes(b, self.max_file_bytes).await?;
                let outcome = self
                    .integrate(
                        src,
                        Incoming {
                            original_name: format!("{title}.txt"),
                            staged,
                        },
                        Vec::new(),
                        "email",
                        &notes,
                    )
                    .await?;
                if let Outcome::Imported(id) = outcome {
                    created.push(id);
                }
                report.record(outcome);
            }
        }
        shipments::group(&self.pool, &self.storage, &created).await?;
        Ok(true)
    }

    async fn connect_tls(
        &self,
        host: &str,
        port: u16,
    ) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
        use tokio_rustls::rustls::{ClientConfig, RootCertStore};

        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        if let Some(ca) = &self.config.imap_ca_file {
            use rustls_pki_types::pem::PemObject;
            let pem = tokio::fs::read(ca).await?;
            for cert in rustls_pki_types::CertificateDer::pem_slice_iter(&pem) {
                let cert = cert.map_err(|e| {
                    Error::Processing(format!("sources.imap_ca_file illisible : {e}"))
                })?;
                roots
                    .add(cert)
                    .map_err(|e| Error::Processing(format!("sources.imap_ca_file refusé : {e}")))?;
            }
        }
        // ring : même fournisseur que sqlx (pas d'aws-lc à compiler).
        #[allow(deprecated)]
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::Processing(format!("TLS : {e}")))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let server_name = rustls_pki_types::ServerName::try_from(host.to_owned())
            .map_err(|_| Error::Processing("serveur IMAP invalide".into()))?;
        let tcp = tokio::time::timeout(
            Duration::from_secs(30),
            tokio::net::TcpStream::connect((host, port)),
        )
        .await
        .map_err(|_| Error::Processing(format!("IMAP : délai dépassé pour {host}:{port}")))?
        .map_err(|e| {
            Error::Processing(format!("IMAP : connexion à {host}:{port} impossible ({e})"))
        })?;
        tokio::time::timeout(Duration::from_secs(30), connector.connect(server_name, tcp))
            .await
            .map_err(|_| Error::Processing("TLS : délai dépassé".into()))?
            .map_err(|e| Error::Processing(format!("TLS : {e}")))
    }
}

fn json(e: serde_json::Error) -> Error {
    Error::Processing(format!("paramètres de source illisibles : {e}"))
}

fn imap(e: async_imap::error::Error) -> Error {
    Error::Processing(format!("IMAP : {e}"))
}

fn imap_io(e: std::io::Error) -> Error {
    Error::Processing(format!("IMAP : {e}"))
}

async fn drain<S, T>(stream: S) -> Result<()>
where
    S: futures_util::Stream<Item = async_imap::error::Result<T>>,
{
    use futures_util::TryStreamExt;
    let _: Vec<T> = stream.try_collect().await.map_err(imap)?;
    Ok(())
}

async fn mark_seen<T>(session: &mut async_imap::Session<T>, set: &str) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    drain(
        session
            .uid_store(set, "+FLAGS.SILENT (\\Seen)")
            .await
            .map_err(imap)?,
    )
    .await
}

/// Supprime un message (par son UID) sans toucher aux autres messages marqués supprimés.
async fn remove_message<T>(
    session: &mut async_imap::Session<T>,
    set: &str,
    uidplus: bool,
) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    drain(
        session
            .uid_store(set, "+FLAGS.SILENT (\\Deleted)")
            .await
            .map_err(imap)?,
    )
    .await?;
    if uidplus {
        drain(session.uid_expunge(set).await.map_err(imap)?).await?;
    }
    Ok(())
}

/// Nom du fichier texte portant le corps d'un e-mail, joint au document.
const BODY_FILE_NAME: &str = "message.txt";

/// Où placer le texte d'un message selon son nombre de pièces jointes retenues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyPlacement {
    /// Fichier texte joint à chaque document issu d'une pièce jointe.
    Joined,
    /// Document à part (message sans pièce jointe).
    Separate,
}

fn body_placement(attachments: usize) -> BodyPlacement {
    if attachments == 0 {
        BodyPlacement::Separate
    } else {
        BodyPlacement::Joined
    }
}

/// Le texte du message accompagne-t-il chaque pièce jointe ? Décision : oui,
/// chacun des documents issus d'un même message reçoit sa copie du texte.
fn body_joined(placement: BodyPlacement, _index: usize) -> bool {
    placement == BodyPlacement::Joined
}

fn ignored_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.starts_with('.')
        || name.starts_with('~')
        || name.ends_with('~')
        || [
            ".part",
            ".tmp",
            ".crdownload",
            ".partial",
            ".filepart",
            ".erreur.txt",
        ]
        .iter()
        .any(|s| lower.ends_with(s))
}

/// Met un fichier de côté (sous-dossier), avec un fichier texte expliquant pourquoi.
async fn set_aside(dir: &Path, path: &Path, name: &str, sub: &str, why: &str) {
    let target_dir = dir.join(sub);
    if tokio::fs::create_dir_all(&target_dir).await.is_err() {
        return;
    }
    let mut target = target_dir.join(name);
    if tokio::fs::try_exists(&target).await.unwrap_or(false) {
        target = target_dir.join(format!("{}-{name}", Utc::now().format("%Y%m%d-%H%M%S")));
    }
    if tokio::fs::rename(path, &target).await.is_ok() {
        let mut note = target.clone().into_os_string();
        note.push(".erreur.txt");
        let _ = tokio::fs::write(note, format!("{why}\n")).await;
    }
}

fn sender_allowed(sender: &str, allowed: &[String]) -> bool {
    let sender = sender.trim().to_lowercase();
    if sender.is_empty() {
        return false;
    }
    allowed.iter().any(|a| {
        if a.starts_with('@') {
            sender.ends_with(a.as_str())
        } else {
            sender == *a
        }
    })
}

/// Nom de fichier sûr (sans séparateur ni caractère de contrôle).
fn safe_name(name: &str, fallback: &str) -> String {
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
    let cleaned = cleaned
        .trim()
        .trim_matches('.')
        .chars()
        .take(150)
        .collect::<String>();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

/// Message analysé : expéditeur, objet, date, texte et pièces jointes retenues.
struct Mail {
    from: Option<String>,
    /// Échec d'authentification signalé par le serveur de réception (DMARC, SPF).
    spoofed: Option<String>,
    subject: String,
    date: Option<String>,
    body: String,
    attachments: Vec<(String, Vec<u8>)>,
}

fn parse_mail(raw: &[u8]) -> Mail {
    use mail_parser::{MessageParser, MimeHeaders};

    let Some(msg) = MessageParser::default().parse(raw) else {
        return Mail {
            from: None,
            spoofed: None,
            subject: "(message illisible)".into(),
            date: None,
            body: String::new(),
            attachments: Vec::new(),
        };
    };
    let from = msg
        .from()
        .and_then(|a| a.first())
        .and_then(|a| a.address())
        .map(str::to_lowercase);
    let results: Vec<String> = msg
        .header_values("Authentication-Results")
        .filter_map(|v| v.as_text().map(str::to_lowercase))
        .collect();
    let spoofed = authentication_failure(&results);
    let subject: String = msg
        .subject()
        .unwrap_or("(sans objet)")
        .chars()
        .take(300)
        .collect();
    let date = msg
        .date()
        .map(|d| format!("{:04}-{:02}-{:02}", d.year, d.month, d.day));
    let body = msg.body_text(0).map(|b| b.into_owned()).unwrap_or_default();
    let mut attachments = Vec::new();
    for (i, part) in msg.attachments().enumerate() {
        if part.is_message() {
            continue; // message transféré en pièce jointe : non traité
        }
        let inline = part
            .content_disposition()
            .is_some_and(|d| d.ctype().eq_ignore_ascii_case("inline"));
        let ctype = part
            .content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("")).to_lowercase())
            .unwrap_or_default();
        let data = part.contents();
        // Logos et images de signature : petites images insérées dans le message.
        if ctype.starts_with("image/")
            && (inline || part.attachment_name().is_none())
            && data.len() < MIN_INLINE_IMAGE
        {
            continue;
        }
        if inline && !ctype.starts_with("image/") && ctype != "application/pdf" {
            continue;
        }
        let name = part
            .attachment_name()
            .map(|n| safe_name(n, "piece-jointe"))
            .unwrap_or_else(|| format!("piece-jointe-{}", i + 1));
        attachments.push((name, data.to_vec()));
    }
    Mail {
        from,
        spoofed,
        subject,
        date,
        body,
        attachments,
    }
}

/// Verdict des en-têtes `Authentication-Results` (RFC 8601) ajoutés par le serveur
/// de réception. Un expéditeur peut en insérer de faux, mais pas effacer ceux du
/// serveur : seul un échec est donc pris en compte. Sans en-tête, pas de verdict.
fn authentication_failure(results: &[String]) -> Option<String> {
    let has = |needle: &str| results.iter().any(|r| r.contains(needle));
    if has("dmarc=fail") {
        return Some("DMARC".into());
    }
    if (has("spf=fail") || has("spf=softfail")) && !has("dkim=pass") {
        return Some("SPF, sans signature DKIM valide".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentification_de_l_expediteur() {
        let r = |v: &[&str]| v.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>();
        assert_eq!(authentication_failure(&[]), None);
        assert_eq!(
            authentication_failure(&r(&[
                "mx.example.org; dkim=pass header.d=banque.ch; spf=pass; dmarc=pass"
            ])),
            None
        );
        assert!(authentication_failure(&r(&["mx.example.org; spf=fail; dmarc=fail"])).is_some());
        // Faux en-tête « pass » ajouté par l'expéditeur : l'échec du serveur l'emporte.
        assert!(
            authentication_failure(&r(&["mx.example.org; spf=softfail", "faux; dmarc=pass"]))
                .is_some()
        );
        // SPF en échec (transfert) mais signature DKIM valide : accepté.
        assert_eq!(
            authentication_failure(&r(&["mx.example.org; spf=fail; dkim=pass"])),
            None
        );
        let raw = concat!(
            "Authentication-Results: mx.example.org; spf=fail smtp.mailfrom=banque.ch; dmarc=fail\r\n",
            "From: Banque <releve@banque.ch>\r\n",
            "Subject: Relevé\r\n\r\nCorps\r\n"
        );
        assert_eq!(parse_mail(raw.as_bytes()).spoofed.as_deref(), Some("DMARC"));
    }

    #[test]
    fn validation_des_parametres() {
        assert!(
            normalize(
                SourceKind::Folder,
                &serde_json::json!({ "path": "scanner" })
            )
            .is_ok()
        );
        assert!(normalize(SourceKind::Folder, &serde_json::json!({ "path": "a/b" })).is_ok());
        for bad in ["../etc", "/etc", "", ".cache", "a/../b"] {
            assert!(
                normalize(SourceKind::Folder, &serde_json::json!({ "path": bad })).is_err(),
                "{bad}"
            );
        }
        let ok = serde_json::json!({ "host": "IMAP.Example.org", "username": "ged", "allowed_senders": ["Scan@Example.org", "@banque.ch"] });
        let v = normalize(SourceKind::Imap, &ok).unwrap();
        assert_eq!(v["host"], "imap.example.org");
        assert_eq!(v["port"], 993);
        assert_eq!(v["allowed_senders"][0], "scan@example.org");
        let no_senders = serde_json::json!({ "host": "imap.example.org", "username": "ged", "allowed_senders": [] });
        assert!(normalize(SourceKind::Imap, &no_senders).is_err());
        let bad_host = serde_json::json!({ "host": "imap example", "username": "ged", "allowed_senders": ["a@b.ch"] });
        assert!(normalize(SourceKind::Imap, &bad_host).is_err());
        let extra = serde_json::json!({ "host": "a.ch", "username": "g", "allowed_senders": ["a@b.ch"], "tls": false });
        assert!(normalize(SourceKind::Imap, &extra).is_err());
    }

    #[test]
    fn expediteurs_autorises() {
        let allowed = vec!["scan@example.org".to_owned(), "@banque.ch".to_owned()];
        assert!(sender_allowed("Scan@Example.org", &allowed));
        assert!(sender_allowed("releve@banque.ch", &allowed));
        assert!(!sender_allowed("releve@fausse-banque.ch.evil", &allowed));
        assert!(!sender_allowed("autre@example.org", &allowed));
        assert!(!sender_allowed("", &allowed));
    }

    #[test]
    fn analyse_d_un_courriel() {
        let raw = concat!(
            "From: Scanner <scan@example.org>\r\n",
            "Subject: Facture =?utf-8?q?=C3=A9lectricit=C3=A9?=\r\n",
            "Date: Fri, 14 Mar 2025 10:00:00 +0100\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n",
            "--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nVoici la facture.\r\n",
            "--b\r\nContent-Type: image/png\r\nContent-Disposition: inline; filename=\"logo.png\"\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n",
            "--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"../facture 03/2025.pdf\"\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n",
            "--b--\r\n"
        );
        let m = parse_mail(raw.as_bytes());
        assert_eq!(m.from.as_deref(), Some("scan@example.org"));
        assert_eq!(m.subject, "Facture électricité");
        assert_eq!(m.date.as_deref(), Some("2025-03-14"));
        assert!(m.body.contains("Voici la facture"));
        assert_eq!(m.attachments.len(), 1, "le logo est ignoré");
        assert_eq!(m.attachments[0].0, "_facture 03_2025.pdf");
        assert!(m.attachments[0].1.starts_with(b"%PDF"));
    }

    #[test]
    fn place_du_texte_des_messages() {
        assert_eq!(body_placement(0), BodyPlacement::Separate);
        assert_eq!(body_placement(1), BodyPlacement::Joined);
        assert_eq!(body_placement(3), BodyPlacement::Joined);
        assert!(body_joined(BodyPlacement::Joined, 0));
        assert!(body_joined(BodyPlacement::Joined, 2));
        assert!(!body_joined(BodyPlacement::Separate, 0));
    }

    #[test]
    fn noms_ignores() {
        for n in [
            ".DS_Store",
            "scan.pdf.part",
            "~lock",
            "a.tmp",
            "x.pdf.erreur.txt",
        ] {
            assert!(ignored_name(n), "{n}");
        }
        assert!(!ignored_name("scan-001.pdf"));
    }
}
