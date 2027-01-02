//! Sources automatiques : dossier surveillé (F-02) et boîte IMAP (F-03).
//!
//! Les sources sont paramétrées en base par un administrateur ; le worker les
//! relève à intervalle régulier. Le mot de passe IMAP est chiffré avec la clé
//! maîtresse et n'est jamais renvoyé par l'API ni écrit dans les journaux.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::hash::Hash;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::config::SourcesConfig;
use crate::crypto::{Redacted, SecretBox, Slot};
use crate::documents::{self, Incoming, IngestOptions};
use crate::inbox::{self, WatchDir};
use crate::shipments;
use crate::storage::Storage;
use crate::{Error, Result};

/// Priorité des documents reçus automatiquement (entre interactif et rattrapage).
const PRIORITY_SOURCE: i16 = 50;
/// Nombre maximal d'éléments (fichiers, messages) traités par relève.
const MAX_PER_RUN: usize = 100;
/// Nombre maximal de fichiers examinés dans un dossier surveillé.
const MAX_LISTED: usize = 10_000;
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
    /// Panne de la source, sinon première erreur propre à un fichier ou un message.
    pub last_error: Option<String>,
    pub last_report: Value,
    pub created_at: DateTime<Utc>,
    /// Boîte IMAP : identifiant du serveur de réception de confiance (authserv-id,
    /// RFC 8601) dont l'en-tête `Authentication-Results` fait foi.
    pub trusted_authserv_id: Option<String>,
    /// Boîte IMAP : n'importer que les messages dont le serveur de réception authentifie
    /// l'expéditeur (`dmarc=pass` pour le domaine du `From`, ou `spf=pass` / `dkim=pass`
    /// alignés sur ce domaine). `false` : seuls les échecs explicites sont refusés, la
    /// liste des expéditeurs autorisés reste alors la seule barrière contre un `From`
    /// falsifié (issue #61). Réglé par un administrateur, activé par défaut.
    pub require_authenticated_sender: bool,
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
    /// Boîte IMAP : serveur de confiance (authserv-id) ; absent ou vide = aucun.
    #[serde(default)]
    pub trusted_authserv_id: Option<String>,
    /// Boîte IMAP : exiger un expéditeur authentifié ; absent = oui.
    #[serde(default = "yes")]
    pub require_authenticated_sender: bool,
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
    /// Première erreur propre à un fichier ou un message : la relève continue, mais la
    /// source est signalée en erreur.
    #[serde(skip)]
    pub failed: Option<String>,
}

impl Report {
    fn fail(&mut self, text: String) {
        let text = without_nul(&text);
        tracing::warn!(erreur = %text, "relève : élément non importé");
        self.failed.get_or_insert_with(|| text.clone());
        self.event(text);
    }

    fn event(&mut self, text: impl Into<String>) {
        if self.events.len() < 50 {
            self.events.push(without_nul(&text.into()));
        }
    }

    /// Éléments laissés pour la prochaine relève, au-delà de [`MAX_PER_RUN`] : signalés
    /// en tête du rapport et dans l'erreur s'il y en a une.
    fn leave(&mut self, waiting: usize, stuck: usize) {
        if stuck > 0 && self.failed.is_none() {
            self.fail(format!(
                "{stuck} élément(s) déjà en échec, laissé(s) en place"
            ));
        }
        if waiting > 0 {
            let text = format!("{waiting} élément(s) en attente de la prochaine relève");
            if let Some(failed) = &mut self.failed {
                failed.push_str(&format!(" ; {text}"));
            }
            self.events.insert(0, text);
        }
    }

    fn record(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Imported { .. } => self.imported += 1,
            Outcome::Duplicate { why, .. } => {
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
            const MAX_SENDERS: usize = 100;
            let bad_count = || {
                Error::Validation(format!(
                    "indiquez de 1 à {MAX_SENDERS} expéditeurs autorisés"
                ))
            };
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
                if senders.contains(&a) {
                    continue;
                }
                if senders.len() == MAX_SENDERS {
                    return Err(bad_count());
                }
                senders.push(a);
            }
            if senders.is_empty() {
                return Err(bad_count());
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

/// Condition d'une source à relever : active, et demandée ou arrivée à échéance.
const DUE: &str = "enabled AND (run_requested OR last_run_at IS NULL
     OR last_run_at + make_interval(secs => interval_secs) <= now())";

const SELECT: &str = "SELECT id, kind, name, enabled, settings, secret, tag_ids, interval_secs,
    run_requested, last_run_at, last_ok_at,
    coalesce(last_error, item_error) AS last_error, last_report, created_at,
    trusted_authserv_id, require_authenticated_sender FROM sources";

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

/// Identifiant du serveur de confiance (authserv-id) : nom de serveur, sans espace ni
/// caractère réservé de l'en-tête. Vide = aucun ; ignoré pour un dossier surveillé.
fn valid_authserv_id(kind: SourceKind, id: Option<&str>) -> Result<Option<String>> {
    let id = id.map(str::trim).unwrap_or_default().to_lowercase();
    if kind != SourceKind::Imap || id.is_empty() {
        return Ok(None);
    }
    let ok = id.chars().count() <= 253
        && !id
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || ";()\"\\".contains(c));
    if !ok {
        return Err(Error::Validation(
            "serveur de confiance invalide : identifiant écrit au début de l'en-tête \
             Authentication-Results, par ex. mx.example.ch"
                .into(),
        ));
    }
    Ok(Some(id))
}

/// Paramètres vérifiés d'une source : nom, réglages, intervalle, serveur de confiance.
type Prepared = (String, Value, i32, Option<String>);

fn prepare(input: &SourceInput) -> Result<Prepared> {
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
    let trusted = valid_authserv_id(input.kind, input.trusted_authserv_id.as_deref())?;
    Ok((name, settings, interval, trusted))
}

fn seal_password(secrets: &SecretBox, id: Uuid, password: &str) -> Result<Vec<u8>> {
    if password.is_empty() || password.len() > 1000 {
        return Err(Error::Validation("mot de passe IMAP invalide".into()));
    }
    secrets.seal(password.as_bytes(), Slot::SourcePassword(id))
}

pub async fn create(pool: &PgPool, secrets: &SecretBox, input: &SourceInput) -> Result<Source> {
    let (name, settings, interval, trusted) = prepare(input)?;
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
        "INSERT INTO sources (id, kind, name, enabled, settings, secret, tag_ids, interval_secs,
         trusted_authserv_id, require_authenticated_sender)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(input.kind)
    .bind(&name)
    .bind(input.enabled)
    .bind(&settings)
    .bind(secret)
    .bind(&input.tag_ids)
    .bind(interval)
    .bind(&trusted)
    .bind(input.require_authenticated_sender)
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
    let (name, settings, interval, trusted) = prepare(input)?;
    check_tags(pool, &input.tag_ids).await?;
    let secret = match (input.kind, input.password.as_deref()) {
        (SourceKind::Imap, Some(p)) => Some(seal_password(secrets, id, p)?),
        // Le mot de passe enregistré ne suit pas un changement de serveur, de port ou
        // d'identifiant : sinon, il partirait vers un serveur qu'il ne vise pas (issue
        // #66, même règle que pour SMTP).
        (SourceKind::Imap, None) => {
            let server = |v: &serde_json::Value| {
                serde_json::from_value::<ImapSettings>(v.clone())
                    .ok()
                    .map(|s| (s.host.to_lowercase(), s.port, s.username))
            };
            if current.secret.is_some() && server(&current.settings) != server(&settings) {
                return Err(Error::Validation(
                    "serveur, port ou identifiant modifié : ressaisissez le mot de passe IMAP"
                        .into(),
                ));
            }
            current.secret
        }
        _ => current.secret,
    };
    sqlx::query(
        "UPDATE sources SET name = $2, enabled = $3, settings = $4, secret = $5, tag_ids = $6,
         interval_secs = $7, trusted_authserv_id = $8, require_authenticated_sender = $9
         WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(input.enabled)
    .bind(&settings)
    .bind(secret)
    .bind(&input.tag_ids)
    .bind(interval)
    .bind(&trusted)
    .bind(input.require_authenticated_sender)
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
    /// `complete` : fichiers d'accompagnement compris.
    Imported {
        id: Uuid,
        complete: bool,
    },
    Duplicate {
        /// Document that already contains the file.
        id: Uuid,
        why: String,
        /// Le document qui le contient est dans la corbeille : il sera purgé.
        in_trash: bool,
    },
    Rejected(String),
}

/// Sort d'un message reçu, pour savoir s'il peut quitter la boîte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Received {
    /// Expéditeur refusé : rien n'a été lu.
    Ignored,
    /// Une partie au moins n'est pas dans Gedeon (refusée, trop grosse, écartée).
    Partial,
    /// Tout ce que le message contenait est dans Gedeon.
    Complete,
}

/// Éléments déjà essayés et toujours en place, avec l'ordre de leur dernier essai. Ils
/// passent après les autres : des éléments impossibles à traiter ou à retirer n'occupent
/// jamais toute la relève (issues #201 et #232). Gardé en mémoire : après un redémarrage,
/// tout est simplement réessayé.
struct Attempts<K> {
    turn: u64,
    tried: HashMap<K, u64>,
}

impl<K> Default for Attempts<K> {
    fn default() -> Self {
        Self {
            turn: 0,
            tried: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> Attempts<K> {
    /// Range les éléments présents : jamais essayés d'abord, dans l'ordre reçu, puis du
    /// plus ancien essai au plus récent. Oublie ceux qui ont disparu.
    fn order<T>(&mut self, items: &mut [T], key: impl Fn(&T) -> K) {
        let present: HashSet<K> = items.iter().map(&key).collect();
        self.tried.retain(|k, _| present.contains(k));
        items.sort_by_key(|i| self.tried.get(&key(i)).copied().unwrap_or(0));
    }

    fn note(&mut self, key: K) {
        self.turn += 1;
        self.tried.insert(key, self.turn);
    }

    fn contains(&self, key: &K) -> bool {
        self.tried.contains_key(key)
    }
}

/// Fichier du dossier surveillé : modifié ou remplacé, il compte comme nouveau.
type FileKey = (CString, inbox::Snapshot);

pub struct Runner {
    /// Fichiers déjà essayés, par source.
    files: Mutex<HashMap<Uuid, Attempts<FileKey>>>,
    /// Messages (UID) déjà essayés, par source.
    mails: Mutex<HashMap<Uuid, Attempts<u32>>>,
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
            files: Mutex::default(),
            mails: Mutex::default(),
            pool,
            storage,
            secrets,
            config,
            max_file_bytes,
        }
    }

    /// Relève les sources actives arrivées à échéance (ou demandées) et renvoie le
    /// nombre de sources relevées. Avec plusieurs workers, chaque source est relevée
    /// sous un verrou qui lui est propre et réservée de façon atomique : un worker qui
    /// la trouve déjà prise ou déjà relevée passe à la suivante (issue #99).
    pub async fn run_due(&self) -> Result<usize> {
        let due: Vec<Source> = sqlx::query_as(&format!(
            "{SELECT} WHERE {DUE} ORDER BY last_run_at NULLS FIRST LIMIT 10"
        ))
        .fetch_all(&self.pool)
        .await?;
        let mut n = 0;
        for src in due {
            let ran = crate::lock::exclusive_source(&self.pool, src.id, async {
                // Toujours due une fois le verrou pris ? Un autre worker a pu la relever
                // entre la lecture ci-dessus et ce verrou.
                let claimed = sqlx::query(&format!(
                    "UPDATE sources SET run_requested = false, last_run_at = now()
                     WHERE id = $1 AND {DUE}"
                ))
                .bind(src.id)
                .execute(&self.pool)
                .await?
                .rows_affected()
                    > 0;
                if claimed {
                    // Rapport non enregistré : les autres sources sont relevées quand même.
                    if let Err(e) = self.run_and_record(&src).await {
                        tracing::error!(source = %src.name, erreur = %e, "relève non enregistrée");
                    }
                }
                Ok(claimed)
            })
            .await?;
            if ran == Some(true) {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Relève une source réservée et enregistre le rapport ou l'erreur.
    async fn run_and_record(&self, src: &Source) -> Result<()> {
        let started = std::time::Instant::now();
        let result = tokio::time::timeout(Duration::from_secs(900), self.run(src))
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
                    // Un élément en échec n'est pas une panne : la relève, elle, a réussi. Les
                    // deux sont suivis à part, chacun avec son alerte (issue #204).
                    "UPDATE sources SET last_report = $2, last_error = NULL, last_ok_at = now(),
                            item_error = $3,
                            item_error_since = CASE WHEN $3::text IS NOT NULL
                                               THEN coalesce(item_error_since, now()) END
                     WHERE id = $1",
                )
                .bind(src.id)
                .bind(serde_json::to_value(&report).map_err(json)?)
                .bind(
                    report
                        .failed
                        .as_deref()
                        .map(|e| e.chars().take(500).collect::<String>()),
                )
                .execute(&self.pool)
                .await?;
            }
            Err(e) => {
                let msg: String = without_nul(&e.to_string()).chars().take(500).collect();
                tracing::warn!(source = %src.name, erreur = %msg, "échec de la relève");
                sqlx::query("UPDATE sources SET last_error = $2 WHERE id = $1")
                    .bind(src.id)
                    .bind(msg)
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn run(&self, src: &Source) -> Result<Report> {
        match src.kind {
            SourceKind::Folder => {
                let s: FolderSettings =
                    serde_json::from_value(src.settings.clone()).map_err(json)?;
                let sub = valid_subdir(&s.path)?;
                self.run_folder(src, &sub).await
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
                title_source: None,
                arrival: Some(documents::Arrival {
                    source_name: &src.name,
                    tag_ids: &src.tag_ids,
                    notes,
                }),
            },
        )
        .await?;
        if let Some(doc) = ingested.document {
            return Ok(Outcome::Imported {
                id: doc.summary.id,
                complete: ingested.rejected.is_empty(),
            });
        }
        if let Some(d) = ingested.duplicates.first() {
            return Ok(Outcome::Duplicate {
                id: d.document_id,
                why: format!(
                    "{name} : déjà présent dans « {} »{}",
                    d.title,
                    if d.in_trash {
                        ", qui est dans la corbeille"
                    } else {
                        ""
                    }
                ),
                in_trash: d.in_trash,
            });
        }
        let reason = ingested
            .rejected
            .first()
            .map(|r| r.reason.clone())
            .unwrap_or_else(|| "refusé".into());
        Ok(Outcome::Rejected(format!("{name} : {reason}")))
    }

    // --- Dossier surveillé ---

    /// Relève un sous-dossier de `watch_root`. Aucun lien symbolique n'est suivi : ni
    /// le dossier, ni les fichiers, ni `erreurs/` et `doublons/` (voir [`crate::inbox`]).
    async fn run_folder(&self, src: &Source, sub: &Path) -> Result<Report> {
        let mut report = Report::default();
        // 1. Fichiers candidats, avec taille et date de modification.
        let (root, sub) = (self.config.watch_root.clone(), sub.to_path_buf());
        let (dir, listing) = blocking(move || -> Result<_> {
            let dir = WatchDir::open(&root, &sub)?;
            let mut list = dir.list(MAX_LISTED, ignored_name)?;
            // Derniers arrivés d'abord : des fichiers impossibles à retirer ne cachent
            // jamais les nouveaux (issue #195).
            list.entries
                .sort_by_key(|e| std::cmp::Reverse(e.snapshot.changed()));
            Ok((Arc::new(dir), list))
        })
        .await??;
        for (name, e) in listing.unreadable {
            report.fail(format!("{name} : lecture impossible ({e})"));
        }
        if listing.truncated {
            report.event(format!(
                "plus de {MAX_LISTED} fichiers dans le dossier : les autres attendent qu'il se vide"
            ));
        }
        let mut candidates = listing.entries;
        // Un seul fichier essayé ne doit pas priver les autres de leur tour (issue #232).
        let key = |e: &inbox::Entry| (e.name.clone(), e.snapshot);
        lock(&self.files)
            .entry(src.id)
            .or_default()
            .order(&mut candidates, key);
        if candidates.is_empty() {
            return Ok(report);
        }
        // 2. Fichier complet : taille et date inchangées après quelques secondes.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut handled = 0;
        // Laissés pour la prochaine relève : jamais essayés, et déjà essayés en vain.
        let (mut waiting, mut stuck) = (0, 0);
        for entry in candidates {
            if handled == MAX_PER_RUN {
                if lock(&self.files)
                    .entry(src.id)
                    .or_default()
                    .contains(&key(&entry))
                {
                    stuck += 1;
                } else {
                    waiting += 1;
                }
                continue;
            }
            let name = entry.display.clone();
            let before = entry.snapshot;
            let d = dir.clone();
            let n = entry.name.clone();
            let now = match blocking(move || d.snapshot(&n)).await? {
                Ok(Some(now)) => now,
                Ok(None) => continue,
                Err(e) => {
                    report.fail(format!("{name} : lecture impossible ({e})"));
                    continue;
                }
            };
            if now != before || just_written(now.age_secs()) || now.len == 0 {
                continue; // encore en cours d'écriture : prochaine relève
            }
            if now.len > self.max_file_bytes {
                report.rejected += 1;
                let why = format!("{name} : fichier trop volumineux");
                self.set_aside(&dir, &entry, "erreurs", &why, &mut report)
                    .await?;
                report.event(why);
                continue;
            }
            // Ouverture sans suivre de lien, puis contrôle sur le descripteur ouvert :
            // un fichier remplacé depuis le contrôle n'est pas lu.
            let d = dir.clone();
            let n = entry.name.clone();
            let file = match blocking(move || d.open_file(&n, now)).await? {
                Ok(Some(file)) => file,
                Ok(None) => continue,
                Err(e) => {
                    report.fail(format!("{name} : lecture impossible ({e})"));
                    continue;
                }
            };
            let staged = match self.storage.stage_file(file, self.max_file_bytes).await {
                Ok(staged) => staged,
                Err(e) => {
                    let e = match e {
                        e if e.is_infrastructure() => return Err(e),
                        e => e,
                    };
                    report.fail(format!("{name} : lecture impossible ({e})"));
                    continue;
                }
            };
            // Écriture reprise pendant la copie : copie abandonnée, prochaine relève.
            if !unchanged(&dir, &entry, now).await? {
                staged.discard().await;
                continue;
            }
            handled += 1;
            lock(&self.files)
                .entry(src.id)
                .or_default()
                .note(key(&entry));
            let outcome = self
                .integrate(
                    src,
                    Incoming::new(name.clone(), staged),
                    Vec::new(),
                    "folder",
                    "",
                )
                .await;
            let outcome = match outcome {
                Ok(o) => o,
                Err(e) if e.is_infrastructure() => return Err(e),
                // Propre à ce fichier : il reste en place, les suivants sont traités.
                Err(e) => {
                    report.fail(format!("{name} : import impossible ({e})"));
                    continue;
                }
            };
            // Modifié ou remplacé depuis la copie : le fichier en place n'est pas celui
            // qui a été traité, il reste pour la prochaine relève (issue #147).
            if !unchanged(&dir, &entry, now).await? {
                report.record(outcome);
                report.event(format!(
                    "{name} : modifié pendant l'import, laissé dans le dossier"
                ));
                continue;
            }
            match outcome {
                Outcome::Imported { .. } => {
                    report.imported += 1;
                    let d = dir.clone();
                    let n = entry.name.clone();
                    if let Err(e) = blocking(move || d.remove(&n)).await? {
                        report.fail(format!("{name} : importé mais non retiré du dossier ({e})"));
                    }
                }
                Outcome::Duplicate { why, .. } => {
                    report.duplicates += 1;
                    self.set_aside(&dir, &entry, "doublons", &why, &mut report)
                        .await?;
                    report.event(why);
                }
                Outcome::Rejected(why) => {
                    report.rejected += 1;
                    self.set_aside(&dir, &entry, "erreurs", &why, &mut report)
                        .await?;
                    report.event(why);
                }
            }
        }
        report.leave(waiting, stuck);
        Ok(report)
    }

    /// Met un fichier de côté (`erreurs/`, `doublons/`) ; un échec est consigné.
    async fn set_aside(
        &self,
        dir: &Arc<WatchDir>,
        entry: &inbox::Entry,
        sub: &'static str,
        why: &str,
        report: &mut Report,
    ) -> Result<()> {
        let (d, e, w) = (dir.clone(), entry.clone(), why.to_owned());
        if let Err(err) = blocking(move || d.set_aside(&e.name, &e.display, sub, &w)).await? {
            tracing::warn!(source = %entry.display, "mise de côté impossible : {err}");
            report.fail(format!(
                "{} : mise de côté impossible ({err})",
                entry.display
            ));
        }
        Ok(())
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
        // Messages en erreur, restés non lus : après les autres (issue #201).
        let (waiting, stuck) = {
            let mut mails = lock(&self.mails);
            let tried = mails.entry(src.id).or_default();
            tried.order(&mut uids, |uid| *uid);
            let left = uids.split_off(uids.len().min(MAX_PER_RUN));
            let stuck = left.iter().filter(|uid| tried.contains(uid)).count();
            (left.len() - stuck, stuck)
        };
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
            lock(&self.mails).entry(src.id).or_default().note(uid);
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
            let received = match self.import_message(src, s, &raw, &mut report).await {
                Ok(r) => r,
                Err(e) if e.is_infrastructure() => return Err(e),
                // Propre à ce message : il reste non lu, les suivants sont traités
                // (issue #150).
                Err(e) => {
                    report.fail(format!("message {uid} non importé : {e}"));
                    continue;
                }
            };
            if received == Received::Ignored {
                // Message ignoré (expéditeur) : marqué lu, laissé en place.
                mark_seen(&mut session, &set).await?;
                continue;
            }
            // Message traité : rangé selon la configuration.
            match s.after {
                AfterImport::MarkRead => mark_seen(&mut session, &set).await?,
                // Seul exemplaire de ce qui n'a pas été importé : gardé (issue #146).
                AfterImport::Delete if received == Received::Partial => {
                    mark_seen(&mut session, &set).await?;
                    report.event(format!(
                        "message {uid} : pas entièrement importé, laissé dans la boîte"
                    ));
                }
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
        report.leave(waiting, stuck);
        Ok(report)
    }

    /// Intègre un message reçu : pièces jointes et, si demandé, son texte.
    pub async fn import_message(
        &self,
        src: &Source,
        s: &ImapSettings,
        raw: &[u8],
        report: &mut Report,
    ) -> Result<Received> {
        let mail = parse_mail(
            raw,
            src.trusted_authserv_id.as_deref(),
            src.require_authenticated_sender,
        );
        let sender = mail.from.clone().unwrap_or_default();
        let mut complete = mail.skipped.is_empty();
        if let Some(why) = &mail.spoofed {
            // L'adresse « From » se falsifie : le verdict du serveur de réception prime.
            report.ignored += 1;
            report.event(format!(
                "message de « {} » ignoré (authentification de l'expéditeur en échec : {why}) : {}",
                if sender.is_empty() { "?" } else { &sender },
                mail.subject
            ));
            return Ok(Received::Ignored);
        }
        if !sender_allowed(&sender, &s.allowed_senders) {
            report.ignored += 1;
            report.event(format!(
                "message de « {} » ignoré (expéditeur non autorisé) : {}",
                if sender.is_empty() { "?" } else { &sender },
                mail.subject
            ));
            return Ok(Received::Ignored);
        }
        for what in &mail.skipped {
            report.event(format!("« {} » : {what}, non importé", mail.subject));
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
            complete = false;
            report.ignored += 1;
            report.event(format!(
                "« {} » : aucune pièce jointe exploitable",
                mail.subject
            ));
        }
        // Texte à conserver : le message ne quitte la boîte que s'il est enregistré.
        let mut body_saved = body.is_none();
        let attached_count = items.iter().filter(|i| !i.2).count();
        // Documents created from this message: a shipment if there are several.
        let mut created = Vec::new();
        // Files already there: maybe imported from this same message by an interrupted attempt.
        let mut present = Vec::new();
        for (index, (name, data, is_body)) in items.into_iter().enumerate() {
            if data.len() as u64 > self.max_file_bytes {
                complete = false;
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
                companions.push(Incoming::new(
                    BODY_FILE_NAME,
                    self.storage.stage_bytes(b, self.max_file_bytes).await?,
                ));
            }
            let joined = !companions.is_empty();
            let outcome = self
                .integrate(
                    src,
                    Incoming::new(name, staged),
                    companions,
                    "email",
                    &notes,
                )
                .await?;
            let rejected = matches!(outcome, Outcome::Rejected(_));
            match &outcome {
                Outcome::Imported { id, complete } => {
                    created.push(*id);
                    body_saved |= is_body || (joined && *complete);
                }
                // Seul exemplaire dans la corbeille : gardé dans la boîte (issue #193).
                Outcome::Duplicate { id, in_trash, .. } => {
                    present.push(*id);
                    complete &= !in_trash;
                    body_saved |= is_body;
                }
                Outcome::Rejected(_) => complete = false,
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
                        Incoming::new(format!("{title}.txt"), staged),
                        Vec::new(),
                        "email",
                        &notes,
                    )
                    .await?;
                match &outcome {
                    Outcome::Imported { id, .. } => created.push(*id),
                    Outcome::Duplicate { id, .. } => present.push(*id),
                    Outcome::Rejected(_) => {}
                }
                body_saved |= matches!(
                    outcome,
                    Outcome::Imported { .. }
                        | Outcome::Duplicate {
                            in_trash: false,
                            ..
                        }
                );
                report.record(outcome);
            }
        }
        self.group_message(created, &present, &notes).await?;
        Ok(if complete && body_saved {
            Received::Complete
        } else {
            Received::Partial
        })
    }

    /// Groups the documents of a message into a shipment, including those an interrupted
    /// attempt had already created from it (issue #202): same origin and same notes (sender,
    /// date and subject). A document whose notes were changed since then is left alone.
    async fn group_message(&self, created: Vec<Uuid>, present: &[Uuid], notes: &str) -> Result<()> {
        let earlier: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
            "SELECT id, shipment_id FROM documents
             WHERE id = ANY($1) AND id <> ALL($2) AND source = 'email' AND notes = $3
               AND deleted_at IS NULL
             ORDER BY created_at",
        )
        .bind(present)
        .bind(&created)
        .bind(notes)
        .fetch_all(&self.pool)
        .await?;
        let grouped = earlier.iter().find(|(_, shipment)| shipment.is_some());
        match grouped {
            // Nothing new, and the message was already grouped: a choice made since then (a
            // document taken out of the shipment) is kept.
            Some(_) if created.is_empty() => Ok(()),
            Some((of, _)) => shipments::join(&self.pool, &self.storage, *of, &created).await,
            None => {
                let ids: Vec<Uuid> = earlier.iter().map(|(id, _)| *id).chain(created).collect();
                shipments::group(&self.pool, &self.storage, &ids)
                    .await
                    .map(|_| ())
            }
        }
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

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Fichier modifié il y a moins de 5 secondes : son écriture n'est peut-être pas finie. Une
/// date en avance de plus d'une minute ne dit rien (horloge du scanner déréglée) : seule la
/// stabilité du fichier compte alors, sinon il ne serait jamais importé (issue #168).
fn just_written(age_secs: i64) -> bool {
    (-60..5).contains(&age_secs)
}

/// Le fichier du dossier surveillé est-il toujours celui de `expected` ?
async fn unchanged(
    dir: &Arc<WatchDir>,
    entry: &inbox::Entry,
    expected: inbox::Snapshot,
) -> Result<bool> {
    let (d, n) = (dir.clone(), entry.name.clone());
    Ok(matches!(blocking(move || d.snapshot(&n)).await?, Ok(Some(now)) if now == expected))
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

/// Exécute un appel système bloquant hors du runtime asynchrone.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Processing(format!("tâche interrompue : {e}")))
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
/// Un caractère nul (possible dans un objet encodé) est refusé par la base, en texte comme
/// en JSON : le rapport entier serait perdu (issue #170).
fn without_nul(text: &str) -> String {
    text.replace('\0', "")
}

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
    /// Parts left out without being offered for import, as shown in the report (forwarded
    /// message, unnamed inline part, small named image). The images of a signature are not listed.
    skipped: Vec<String>,
}

/// Analyse un message. `trusted` : identifiant du serveur de réception de confiance
/// (authserv-id), dont l'en-tête `Authentication-Results` fait foi ; `require` :
/// expéditeur authentifié exigé (voir [`authentication_failure`]).
fn parse_mail(raw: &[u8], trusted: Option<&str>, require: bool) -> Mail {
    use mail_parser::{HeaderForm, HeaderName, MessageParser, MimeHeaders};

    let Some(msg) = MessageParser::default().parse(raw) else {
        return Mail {
            from: None,
            spoofed: None,
            subject: "(message illisible)".into(),
            date: None,
            body: String::new(),
            attachments: Vec::new(),
            skipped: vec!["message illisible".into()],
        };
    };
    let from = msg
        .from()
        .and_then(|a| a.first())
        .and_then(|a| a.address())
        .map(str::to_lowercase);
    // Plusieurs en-têtes `From`, ou plusieurs adresses : le serveur de réception a pu
    // évaluer DMARC sur une autre adresse que celle retenue ici (issue #62).
    let from_headers = msg.header_values(HeaderName::From).count();
    let from_addresses = msg.from().map_or(0, |a| a.iter().count());
    // En-têtes bruts, dans l'ordre du message : le plus haut d'abord. Un en-tête
    // illisible garde sa place (valeur vide), pour ne pas laisser passer au suivant.
    let results: Vec<String> = msg
        .header_as(HeaderName::AuthenticationResults, HeaderForm::Raw)
        .into_iter()
        .map(|v| v.as_text().unwrap_or_default().to_owned())
        .collect();
    let spoofed = if from_headers > 1 || from_addresses > 1 {
        Some("plusieurs expéditeurs dans l'en-tête « From »".into())
    } else {
        authentication_failure(
            &trusted_results(&results, trusted),
            from.as_deref(),
            require,
        )
    };
    let subject: String = without_nul(msg.subject().unwrap_or("(sans objet)"))
        .chars()
        .take(300)
        .collect();
    let date = msg
        .date()
        .map(|d| format!("{:04}-{:02}-{:02}", d.year, d.month, d.day));
    // The parser only looks at the name given by `Content-Type`: a text file named by
    // `Content-Disposition` alone is an attachment, not the text of the message (issue #233).
    let is_file = |id: u32| {
        msg.part(id)
            .and_then(|p| p.content_disposition())
            .is_some_and(|d| d.attribute("filename").is_some())
    };
    // All the text parts (text, attachment, text…), in order (issue #194).
    let mut body = (0..msg.text_body_count())
        .filter(|&i| !is_file(msg.text_body[i]))
        .filter_map(|i| msg.body_text(i))
        .filter(|t| !t.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    // Partie texte vide à côté du vrai texte en HTML (issue #229).
    if body.is_empty() {
        body = (0..msg.html_body_count())
            .filter(|&i| !is_file(msg.html_body[i]))
            .filter_map(|i| msg.body_html(i))
            .map(|h| mail_parser::decoders::html::html_to_text(&h))
            .filter(|t| !t.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    // Images shown by the text itself (`cid:` links): logos and signatures.
    let html = (0..msg.html_body_count())
        .filter_map(|i| msg.body_html(i))
        .collect::<String>()
        .replace("%40", "@");
    let shown = shown_images(&html);
    let mut attachments = Vec::new();
    let mut skipped = Vec::new();
    let mut ids = msg.attachments.clone();
    ids.extend(
        msg.text_body
            .iter()
            .chain(&msg.html_body)
            .filter(|&&id| is_file(id)),
    );
    ids.sort_unstable();
    ids.dedup();
    for (i, part) in ids.iter().filter_map(|&id| msg.part(id)).enumerate() {
        if part.is_message() {
            skipped.push("message transféré en pièce jointe".into());
            continue;
        }
        let inline = part
            .content_disposition()
            .is_some_and(|d| d.ctype().eq_ignore_ascii_case("inline"));
        let ctype = part
            .content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("")).to_lowercase())
            .unwrap_or_default();
        let data = part.contents();
        // Logos and signature images: small images inserted in the message. One that has a
        // name and that the text does not show may be a real file: it is reported (issue #333).
        if ctype.starts_with("image/")
            && (inline || part.attachment_name().is_none())
            && data.len() < MIN_INLINE_IMAGE
        {
            let shown = part.content_id().is_some_and(|id| shown.contains(id));
            if let Some(name) = part.attachment_name().filter(|_| !shown) {
                skipped.push(format!(
                    "petite image insérée « {} »",
                    safe_name(name, "image")
                ));
            }
            continue;
        }
        // Unexpected declared type (a PDF sent as `application/octet-stream`…): a named part is
        // a file, and its actual content decides at import. Without a name, it is left out.
        if inline
            && !ctype.starts_with("image/")
            && ctype != "application/pdf"
            && part.attachment_name().is_none()
        {
            skipped.push(format!("partie insérée sans nom ({ctype})"));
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
        skipped,
    }
}

/// Identifiers of the images shown by an HTML text (`cid:` links), read in a single pass.
fn shown_images(html: &str) -> HashSet<&str> {
    html.split("cid:")
        .skip(1)
        .filter_map(|s| {
            s.split(|c: char| c.is_whitespace() || "\"'<>()&".contains(c))
                .next()
        })
        .collect()
}

// --- Authentication-Results (RFC 8601) ------------------------------------------------

/// Résultat d'une méthode d'authentification (`dkim=pass header.d=example.ch`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct MethodResult {
    /// Méthode, en minuscules et sans version (`dkim`, `spf`, `dmarc`…).
    method: String,
    /// Résultat, en minuscules (`pass`, `fail`, `softfail`…).
    result: String,
    /// Propriétés `type.propriété=valeur` (clé en minuscules : `header.d`).
    props: Vec<(String, String)>,
}

impl MethodResult {
    fn prop(&self, key: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// En-tête `Authentication-Results` analysé.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AuthResults {
    /// Identifiant du serveur qui a écrit l'en-tête (authserv-id), en minuscules.
    authserv_id: String,
    results: Vec<MethodResult>,
}

/// Élément lexical d'un en-tête RFC 8601, commentaires retirés.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Quoted(String),
    Semi,
    Equal,
}

/// Découpe un en-tête : commentaires `( … )` (imbriqués, avec `\` d'échappement)
/// retirés, chaînes entre guillemets gardées entières, `;` et `=` isolés. Le `.` et le
/// `/` restent dans les mots (`header.d`, `dkim/1`, valeurs base64).
fn tokenize(header: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut chars = header.chars();
    let flush = |word: &mut String, tokens: &mut Vec<Token>| {
        if !word.is_empty() {
            tokens.push(Token::Word(std::mem::take(word)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '(' => {
                flush(&mut word, &mut tokens);
                let mut depth = 1;
                while depth > 0 {
                    match chars.next() {
                        Some('\\') => {
                            chars.next();
                        }
                        Some('(') => depth += 1,
                        Some(')') => depth -= 1,
                        Some(_) => {}
                        None => break,
                    }
                }
            }
            '"' => {
                flush(&mut word, &mut tokens);
                let mut quoted = String::new();
                loop {
                    match chars.next() {
                        Some('\\') => {
                            if let Some(c) = chars.next() {
                                quoted.push(c);
                            }
                        }
                        Some('"') | None => break,
                        Some(c) => quoted.push(c),
                    }
                }
                tokens.push(Token::Quoted(quoted));
            }
            ';' => {
                flush(&mut word, &mut tokens);
                tokens.push(Token::Semi);
            }
            '=' => {
                flush(&mut word, &mut tokens);
                tokens.push(Token::Equal);
            }
            c if c.is_whitespace() => flush(&mut word, &mut tokens),
            c => word.push(c),
        }
    }
    flush(&mut word, &mut tokens);
    tokens
}

/// Analyse un en-tête `Authentication-Results` (valeur seule, éventuellement repliée) :
/// `authserv-id [version] ; méthode=résultat [reason=…] [ptype.propriété=valeur…] ; …`.
/// Les résultats mal formés sont ignorés ; `None` sans authserv-id.
fn parse_auth_results(header: &str) -> Option<AuthResults> {
    let tokens = tokenize(header);
    let mut parts = tokens.split(|t| *t == Token::Semi);
    let authserv_id = match parts.next()?.first()? {
        Token::Word(w) | Token::Quoted(w) if !w.is_empty() => w.to_lowercase(),
        _ => return None,
    };
    let mut results = Vec::new();
    for part in parts {
        // méthode[/version] = résultat
        let [
            Token::Word(method),
            Token::Equal,
            Token::Word(result),
            rest @ ..,
        ] = part
        else {
            continue; // « none » ou résultat mal formé
        };
        let method = method.split('/').next().unwrap_or_default().to_lowercase();
        let mut props = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            if let (Token::Word(key), Some(Token::Equal), Some(Token::Word(v) | Token::Quoted(v))) =
                (&rest[i], rest.get(i + 1), rest.get(i + 2))
            {
                props.push((key.to_lowercase(), v.clone()));
                i += 3;
            } else {
                i += 1; // reste d'une valeur non citée (« = » de base64…) : ignoré
            }
        }
        results.push(MethodResult {
            method,
            result: result.to_lowercase(),
            props,
        });
    }
    Some(AuthResults {
        authserv_id,
        results,
    })
}

/// En-tête `Authentication-Results` qui fait foi.
#[derive(Debug)]
enum Trusted {
    Found(AuthResults),
    /// Aucun en-tête du serveur de réception (ou du serveur de confiance).
    Missing,
    /// L'en-tête qui ferait foi ne s'analyse pas (valeur illisible) : on ne passe pas à
    /// un en-tête plus bas, que l'expéditeur a pu écrire (issue #62).
    Unreadable,
}

/// En-tête qui fait foi, parmi ceux du message (le plus haut d'abord) : celui du
/// serveur de confiance s'il est indiqué (le premier dont l'authserv-id correspond),
/// sinon le plus haut, ajouté par le serveur de réception. Les autres, que
/// l'expéditeur peut avoir écrits lui-même, sont ignorés. Un en-tête illisible
/// rencontré avant celui du serveur de confiance pourrait être le sien : le message
/// est alors refusé.
fn trusted_results(headers: &[String], trusted: Option<&str>) -> Trusted {
    match trusted {
        Some(id) => {
            for h in headers {
                match parse_auth_results(h) {
                    Some(r) if r.authserv_id.eq_ignore_ascii_case(id) => return Trusted::Found(r),
                    Some(_) => {}
                    None => return Trusted::Unreadable,
                }
            }
            Trusted::Missing
        }
        None => match headers.first() {
            None => Trusted::Missing,
            Some(h) => parse_auth_results(h).map_or(Trusted::Unreadable, Trusted::Found),
        },
    }
}

/// Domaine d'une adresse ou d'une valeur `header.d` / `smtp.mailfrom`, en minuscules.
fn domain_of(value: &str) -> &str {
    let d = value.rsplit('@').next().unwrap_or_default();
    d.trim_matches(|c: char| c == '.' || c == '<' || c == '>')
}

/// Alignement relâché (DMARC) : même domaine, ou sous-domaine l'un de l'autre. Sans
/// liste des suffixes publics : un domaine sans point (`ch`) n'est jamais aligné.
fn aligned(signer: &str, from: &str) -> bool {
    let (s, f) = (signer.to_lowercase(), from.to_lowercase());
    if s.is_empty() || f.is_empty() || !s.contains('.') || !f.contains('.') {
        return false;
    }
    s == f || s.ends_with(&format!(".{f}")) || f.ends_with(&format!(".{s}"))
}

/// Verdict de l'en-tête qui fait foi pour l'expéditeur `from` (adresse du `From`) ;
/// `Some(motif)` : message refusé.
///
/// - `dmarc=fail` : refus. `dmarc=pass` n'est retenu que s'il porte sur le domaine du
///   `From` (`header.from`) ; sur un autre domaine, le serveur a évalué un autre
///   `From` que celui retenu ici (en-têtes multiples) : refus (issue #62).
/// - `spf=fail`/`softfail` sans signature DKIM valide alignée sur le domaine du
///   `From` : refus.
/// - `require` (réglage `require_authenticated_sender` de la source, issue #61) : sans `dmarc=pass`
///   pour le domaine du `From`, ni `spf=pass` dont `smtp.mailfrom` est aligné, ni
///   `dkim=pass` dont `header.d` est aligné, refus ; de même sans en-tête du serveur
///   de réception. Sinon, ces messages sont acceptés et la liste des expéditeurs
///   autorisés reste seule juge.
fn authentication_failure(t: &Trusted, from: Option<&str>, require: bool) -> Option<String> {
    let r = match t {
        Trusted::Unreadable => {
            return Some("en-tête Authentication-Results du serveur de réception illisible".into());
        }
        Trusted::Missing if require => {
            return Some("aucun verdict d'authentification du serveur de réception".into());
        }
        Trusted::Missing => return None,
        Trusted::Found(r) => r,
    };
    let from = from.map(domain_of).unwrap_or_default();
    let passes = |method: &str, prop: &str, ok: &dyn Fn(&str) -> bool| {
        r.results
            .iter()
            .any(|m| m.method == method && m.result == "pass" && m.prop(prop).is_some_and(ok))
    };
    if r.results
        .iter()
        .any(|m| m.method == "dmarc" && m.result == "fail")
    {
        return Some("DMARC".into());
    }
    let dmarc_pass = passes("dmarc", "header.from", &|d| {
        !from.is_empty() && domain_of(d).eq_ignore_ascii_case(from)
    });
    if dmarc_pass {
        return None;
    }
    // `dmarc=pass` pour un autre domaine : refus. Sans `header.from`, le verdict ne dit
    // pas sur quel domaine il porte : il n'est pas retenu.
    let dmarc_elsewhere = r.results.iter().any(|m| {
        m.method == "dmarc"
            && m.result == "pass"
            && m.prop("header.from")
                .is_some_and(|d| !domain_of(d).eq_ignore_ascii_case(from))
    });
    if dmarc_elsewhere {
        return Some("DMARC évalué pour un autre domaine que celui de l'expéditeur".into());
    }
    let dkim_aligned = passes("dkim", "header.d", &|d| aligned(domain_of(d), from));
    let spf_aligned = passes("spf", "smtp.mailfrom", &|d| aligned(domain_of(d), from));
    let spf_failed = r
        .results
        .iter()
        .any(|m| m.method == "spf" && matches!(m.result.as_str(), "fail" | "softfail"));
    if spf_failed && !dkim_aligned {
        return Some("SPF, sans signature DKIM valide du domaine de l'expéditeur".into());
    }
    if require && !dkim_aligned && !spf_aligned {
        return Some(
            "expéditeur non authentifié (ni DMARC, ni SPF ou DKIM alignés sur le domaine \
             de l'adresse « From »)"
                .into(),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verdict d'une suite d'en-têtes (le plus haut d'abord) pour l'expéditeur `from`.
    #[test]
    fn elements_deja_essayes_en_dernier() {
        let mut a = Attempts::default();
        let mut items = vec![1, 2, 3, 4];
        a.order(&mut items, |i| *i);
        assert_eq!(items, [1, 2, 3, 4]);
        a.note(1);
        a.note(2);
        let mut items = vec![1, 2, 3, 4, 5];
        a.order(&mut items, |i| *i);
        assert_eq!(items, [3, 4, 5, 1, 2]);
        // Du plus ancien essai au plus récent ; un élément disparu est oublié.
        a.note(1);
        a.order(&mut items, |i| *i);
        assert_eq!(items, [3, 4, 5, 2, 1]);
        a.order(&mut [1], |i| *i);
        assert!(a.contains(&1) && !a.contains(&2));
    }

    fn verdict(headers: &[&str], trusted: Option<&str>, from: &str) -> Option<String> {
        verdict_with(headers, trusted, from, false)
    }

    /// Verdict, expéditeur authentifié exigé ou non.
    fn verdict_with(
        headers: &[&str],
        trusted: Option<&str>,
        from: &str,
        require: bool,
    ) -> Option<String> {
        let h: Vec<String> = headers.iter().map(|s| (*s).to_owned()).collect();
        authentication_failure(&trusted_results(&h, trusted), Some(from), require)
    }

    #[test]
    fn analyse_rfc_8601() {
        let r = parse_auth_results(
            "MX.Example.ch 1 (commentaire; dkim=pass) ;\r\n\tdkim=pass (signature \"vérifiée\" (ok))\r\n \
             header.d=Banque.example.com header.b=\"Ab/c+d==\" ; spf=softfail smtp.mailfrom=x@y.example;\
             dmarc=none header.from=banque.example.com; dkim/1=fail reason=\"clé; absente\" header.d=autre.example",
        )
        .unwrap();
        assert_eq!(r.authserv_id, "mx.example.ch");
        let m: Vec<_> = r
            .results
            .iter()
            .map(|m| (m.method.as_str(), m.result.as_str()))
            .collect();
        assert_eq!(
            m,
            [
                ("dkim", "pass"),
                ("spf", "softfail"),
                ("dmarc", "none"),
                ("dkim", "fail")
            ]
        );
        // Le commentaire ne compte pas, la chaîne entre guillemets reste entière.
        assert_eq!(r.results[0].prop("header.d"), Some("Banque.example.com"));
        assert_eq!(r.results[0].prop("header.b"), Some("Ab/c+d=="));
        assert_eq!(r.results[1].prop("smtp.mailfrom"), Some("x@y.example"));
        assert_eq!(r.results[3].prop("reason"), Some("clé; absente"));
        assert_eq!(r.results[3].prop("header.d"), Some("autre.example"));
        // Valeur non citée avec des « = » (base64) : la suite est quand même lue.
        let r = parse_auth_results("mx; dkim=pass header.b=abc== header.d=example.ch").unwrap();
        assert_eq!(r.results[0].prop("header.d"), Some("example.ch"));
        // Authserv-id entre guillemets, « none », en-têtes vides ou mal formés.
        let r = parse_auth_results("\"mx.example.ch\"; none").unwrap();
        assert_eq!(r.authserv_id, "mx.example.ch");
        assert!(r.results.is_empty());
        assert_eq!(parse_auth_results(""), None);
        assert_eq!(parse_auth_results("; spf=fail"), None);
        assert!(
            parse_auth_results("mx; spf; =fail")
                .unwrap()
                .results
                .is_empty()
        );
        // Un « dkim=pass » caché dans un commentaire n'est pas un résultat.
        let r = parse_auth_results("mx (dkim=pass); spf=fail (dkim=pass)").unwrap();
        assert_eq!(r.results.len(), 1);
    }

    #[test]
    fn alignement_des_domaines() {
        assert!(aligned("banque.example.com", "banque.example.com"));
        assert!(aligned("Mail.Banque.example.com", "banque.example.com"));
        assert!(aligned("banque.example.com", "releves.banque.example.com"));
        assert!(!aligned("attaquant.example", "banque.example.com"));
        assert!(!aligned("fausse-banque.example.com", "banque.example.com"));
        assert!(!aligned("com", "banque.example.com"));
        assert!(!aligned("", "banque.example.com"));
        assert_eq!(domain_of("Releve@Banque.example.com"), "Banque.example.com");
        assert_eq!(domain_of("banque.example.com"), "banque.example.com");
    }

    #[test]
    fn authentification_de_l_expediteur() {
        let from = "releve@banque.example.com";
        assert_eq!(
            verdict(&[], None, from),
            None,
            "sans en-tête : pas de verdict"
        );
        assert_eq!(
            verdict(
                &["mx.example.ch; dkim=pass header.d=banque.example.com; spf=pass; dmarc=pass"],
                None,
                from
            ),
            None
        );
        assert_eq!(
            verdict(&["mx.example.ch; spf=fail; dmarc=fail"], None, from).as_deref(),
            Some("DMARC")
        );
        assert_eq!(
            verdict(
                &["mx.example.ch; spf=fail; dmarc=pass header.from=Banque.Example.com"],
                None,
                from
            ),
            None
        );
        // « dmarc=pass » sans header.from : on ne sait pas sur quel domaine il porte,
        // il n'est pas retenu (issue #62).
        assert!(verdict(&["mx.example.ch; spf=fail; dmarc=pass"], None, from).is_some());
        // En-tête « pass » injecté plus bas par l'expéditeur : ignoré.
        assert!(
            verdict(
                &[
                    "mx.example.ch; spf=softfail",
                    "x; dkim=pass header.d=banque.example.com; dmarc=pass"
                ],
                None,
                from
            )
            .is_some()
        );
        // En-tête « fail » plus bas : ignoré lui aussi, seul le plus haut compte.
        assert_eq!(
            verdict(&["mx.example.ch; spf=pass", "x; dmarc=fail"], None, from),
            None
        );
        // Signature DKIM valide, mais d'un autre domaine que celui du From : ignorée.
        assert!(
            verdict(
                &["mx.example.ch; spf=fail; dkim=pass header.d=attaquant.example"],
                None,
                from
            )
            .is_some()
        );
        // « dkim=pass » sans domaine signataire : pas d'alignement possible.
        assert!(verdict(&["mx.example.ch; spf=fail; dkim=pass"], None, from).is_some());
        // SPF en échec (transfert) mais signature DKIM valide et alignée : accepté.
        assert_eq!(
            verdict(
                &["mx.example.ch; spf=fail; dkim=pass header.d=Mail.Banque.Example.com"],
                None,
                from
            ),
            None
        );
        // Plusieurs signatures : une seule alignée suffit ; un échec DKIM n'en est pas une.
        assert_eq!(
            verdict(
                &[
                    "mx.example.ch; spf=softfail; dkim=pass header.d=liste.example; \
                   dkim=pass header.d=banque.example.com"
                ],
                None,
                from
            ),
            None
        );
        assert!(
            verdict(
                &["mx.example.ch; spf=softfail; dkim=fail header.d=banque.example.com"],
                None,
                from
            )
            .is_some()
        );
        // Commentaire trompeur : ignoré.
        assert!(
            verdict(
                &["mx.example.ch; spf=fail (dkim=pass header.d=banque.example.com)"],
                None,
                from
            )
            .is_some()
        );
    }

    #[test]
    fn expediteur_authentifie_exige() {
        // Issue #61 : SPF valide pour le domaine de l'attaquant, pas de DMARC.
        let from = "factures@fournisseur.example";
        let spoof = ["mx.example.ch; spf=pass smtp.mailfrom=x@attaquant.example; dmarc=none"];
        assert_eq!(
            verdict_with(&spoof, None, from, false),
            None,
            "réglage désactivé"
        );
        assert!(verdict_with(&spoof, None, from, true).is_some());
        // Sans en-tête du serveur de réception : refusé si exigé.
        assert!(verdict_with(&[], None, from, true).is_some());
        assert!(
            verdict_with(
                &["autre.example; dmarc=pass"],
                Some("mx.example.ch"),
                from,
                true
            )
            .is_some()
        );
        // Authentifications acceptées : DMARC pour le domaine du From, SPF ou DKIM alignés.
        for ok in [
            "mx.example.ch; dmarc=pass header.from=fournisseur.example",
            "mx.example.ch; spf=pass smtp.mailfrom=bounce@mail.fournisseur.example",
            "mx.example.ch; spf=neutral; dkim=pass header.d=fournisseur.example",
        ] {
            assert_eq!(verdict_with(&[ok], None, from, true), None, "{ok}");
        }
        // Signature DKIM d'un autre domaine : pas une authentification.
        assert!(
            verdict_with(
                &["mx.example.ch; dkim=pass header.d=attaquant.example"],
                None,
                from,
                true
            )
            .is_some()
        );
    }

    #[test]
    fn from_multiples_et_dmarc_d_un_autre_domaine() {
        // Issue #62 : DMARC évalué sur un autre From que celui retenu.
        let from = "factures@fournisseur.example";
        let other = ["mx.example.ch; dkim=pass header.d=attaquant.example; \
                      dmarc=pass header.from=attaquant.example"];
        assert!(verdict(&other, None, from).is_some());
        // Deux en-têtes From, ou deux adresses : refusé.
        for from_lines in [
            "From: x@attaquant.example\r\nFrom: factures@fournisseur.example\r\n",
            "From: x@attaquant.example, factures@fournisseur.example\r\n",
        ] {
            let raw = format!(
                "Authentication-Results: mx.example.ch; dmarc=pass header.from=attaquant.example\r\n\
                 {from_lines}Subject: Facture\r\n\r\nCorps\r\n"
            );
            assert_eq!(
                parse_mail(raw.as_bytes(), None, false).spoofed.as_deref(),
                Some("plusieurs expéditeurs dans l'en-tête « From »"),
                "{from_lines}"
            );
        }
        // En-tête de confiance illisible : on ne passe pas au suivant.
        assert_eq!(
            verdict(
                &[
                    "",
                    "mx.example.ch; dmarc=pass header.from=fournisseur.example"
                ],
                Some("mx.example.ch"),
                from
            )
            .as_deref(),
            Some("en-tête Authentication-Results du serveur de réception illisible")
        );
        // Un en-tête d'un autre serveur, lisible, au-dessus : sauté comme avant.
        assert_eq!(
            verdict(
                &[
                    "relais; spf=fail",
                    "mx.example.ch; dmarc=pass header.from=fournisseur.example"
                ],
                Some("mx.example.ch"),
                from
            ),
            None
        );
    }

    #[test]
    fn serveur_de_confiance() {
        let from = "releve@banque.example.com";
        let trusted = Some("MX.example.ch");
        // L'en-tête du serveur de confiance fait foi, même s'il n'est pas le plus haut
        // (un relais interne en a ajouté un autre au-dessus).
        let headers = [
            "relais.interne; dkim=pass header.d=banque.example.com",
            "mx.example.ch; spf=fail smtp.mailfrom=banque.example.com",
            "mx.example.ch; dmarc=pass",
        ];
        assert!(verdict(&headers, trusted, from).is_some());
        assert_eq!(
            verdict(&headers, None, from),
            None,
            "sans réglage : le plus haut"
        );
        // Sans en-tête du serveur de confiance : pas de verdict, accepté.
        assert_eq!(verdict(&["autre.example; spf=fail"], trusted, from), None);
        // Authserv-id entre guillemets et avec version.
        assert!(verdict(&["\"mx.example.ch\" 1; dmarc=fail"], trusted, from).is_some());
        // Courriel complet : l'en-tête injecté plus bas ne sauve pas l'échec SPF.
        let raw = concat!(
            "Authentication-Results: mx.example.ch;\r\n",
            "\tspf=softfail smtp.mailfrom=banque.example.com;\r\n",
            "\tdkim=pass header.d=attaquant.example\r\n",
            "Authentication-Results: mx.example.ch; dkim=pass header.d=banque.example.com\r\n",
            "From: Banque <releve@banque.example.com>\r\n",
            "Subject: Relevé\r\n\r\nCorps\r\n"
        );
        for t in [None, trusted] {
            assert_eq!(
                parse_mail(raw.as_bytes(), t, false).spoofed.as_deref(),
                Some("SPF, sans signature DKIM valide du domaine de l'expéditeur")
            );
        }
        let raw = concat!(
            "Authentication-Results: mx.example.ch; spf=fail smtp.mailfrom=banque.example.com; dmarc=fail\r\n",
            "From: Banque <releve@banque.example.com>\r\n",
            "Subject: Relevé\r\n\r\nCorps\r\n"
        );
        assert_eq!(
            parse_mail(raw.as_bytes(), None, false).spoofed.as_deref(),
            Some("DMARC")
        );
        // Réglage validé et normalisé.
        assert_eq!(
            valid_authserv_id(SourceKind::Imap, Some(" MX.Example.ch ")).unwrap(),
            Some("mx.example.ch".into())
        );
        assert_eq!(valid_authserv_id(SourceKind::Imap, Some("")).unwrap(), None);
        assert_eq!(
            valid_authserv_id(SourceKind::Folder, Some("mx")).unwrap(),
            None
        );
        assert!(valid_authserv_id(SourceKind::Imap, Some("mx; dkim=pass")).is_err());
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
        let senders =
            |n: usize| -> Vec<String> { (0..n).map(|i| format!("a{i}@example.org")).collect() };
        for (n, accepted) in [(100, true), (101, false)] {
            let v = serde_json::json!({ "host": "imap.example.org", "username": "ged", "allowed_senders": senders(n) });
            assert_eq!(normalize(SourceKind::Imap, &v).is_ok(), accepted, "{n}");
        }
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
        let m = parse_mail(raw.as_bytes(), None, false);
        assert_eq!(m.from.as_deref(), Some("scan@example.org"));
        assert_eq!(m.subject, "Facture électricité");
        assert_eq!(m.date.as_deref(), Some("2025-03-14"));
        assert!(m.body.contains("Voici la facture"));
        assert_eq!(m.attachments.len(), 1, "the small image is left out");
        assert_eq!(m.skipped, ["petite image insérée « logo.png »"]);
        assert_eq!(m.attachments[0].0, "_facture 03_2025.pdf");
        assert!(m.attachments[0].1.starts_with(b"%PDF"));
    }

    /// Reading a message takes a time proportional to its size, whatever its number of images.
    #[test]
    fn many_inline_images() {
        let mut raw = String::from(
            "From: scan@example.org\r\nMIME-Version: 1.0\r\n\
             Content-Type: multipart/related; boundary=\"b\"\r\n\r\n\
             --b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n",
        );
        raw.push_str(&"<p>cid:</p>\r\n".repeat(300_000));
        for i in 0..20_000 {
            raw.push_str(&format!(
                "\r\n--b\r\nContent-Type: image/png\r\nContent-ID: <{i}@example.org>\r\n\r\nx"
            ));
        }
        raw.push_str("\r\n--b--\r\n");
        let started = std::time::Instant::now();
        assert!(
            parse_mail(raw.as_bytes(), None, false)
                .attachments
                .is_empty()
        );
        let took = started.elapsed();
        assert!(took < Duration::from_secs(15), "{took:?}");
    }

    /// A small inline image is left out silently only when it has no name or when the text
    /// shows it, like the logo of a signature (#333).
    #[test]
    fn small_inline_images() {
        let skipped = |html: &str, headers: &str| {
            let raw = format!(
                "From: scan@example.org\r\nMIME-Version: 1.0\r\n\
                 Content-Type: multipart/related; boundary=\"b\"\r\n\r\n\
                 --b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{html}\r\n\
                 --b\r\nContent-Type: image/png\r\n{headers}\
                 Content-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n--b--\r\n"
            );
            let m = parse_mail(raw.as_bytes(), None, false);
            assert!(m.attachments.is_empty());
            m.skipped
        };
        let named = "Content-Disposition: inline; filename=\"a.png\"\r\n\
                     Content-ID: <logo@example.org>\r\n";
        let reported = ["petite image insérée « a.png »"];
        assert!(skipped("<img src=\"cid:logo@example.org\">", named).is_empty());
        assert!(skipped("<img src=\"cid:logo%40example.org\">", named).is_empty());
        assert!(skipped("<p style=\"background:url(cid:logo@example.org)\">", named).is_empty());
        assert!(skipped("<img src=cid:logo@example.org>", named).is_empty());
        assert_eq!(skipped("<p>Hello</p>", named), reported);
        assert_eq!(
            skipped("<img src=\"cid:other@example.org\">", named),
            reported
        );
        assert!(skipped("<p>Hello</p>", "Content-Disposition: inline\r\n").is_empty());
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
