//! Outil de migration Mayan EDMS → Gedeon.
//!
//! Entièrement générique : toutes les correspondances propres à une installation
//! sont décrites dans un fichier de configuration non versionné.
//!
//! Déroulement : lecture de Mayan, application des règles, regroupement des
//! doublons, estimation du coût de l'IA, puis (hors simulation) création du
//! catalogue manquant et import des documents un par un. Les valeurs de Mayan
//! deviennent des candidats `import` ; Gedeon lit ensuite chaque document (OCR,
//! règles, IA) et calcule son état (F-64). Chaque document est importé dans sa propre transaction et
//! ses identifiants Mayan sont enregistrés : une nouvelle exécution reprend là où la
//! précédente s'est arrêtée, sans doublon.

pub mod config;
pub mod import;
pub mod inventory;
pub mod mapping;
pub mod mayan;
pub mod plan;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use futures_util::StreamExt;
use gedeon_core::ai::{Estimate, TYPICAL_CHARS};
use gedeon_core::jobs;
use gedeon_core::storage::Storage;
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::config::MappingConfig;
use crate::import::{Catalog, CatalogCounts, Existing};
use crate::mapping::{Rules, UnmatchedKind};
use crate::mayan::Client;
use crate::plan::{ItemError, Planned};

pub struct Options<'a> {
    pub mapping: &'a MappingConfig,
    pub pool: &'a PgPool,
    pub storage: &'a Storage,
    /// Taille maximale d'un fichier (octets).
    pub max_file_size: u64,
    /// Simulation : aucune écriture.
    pub dry_run: bool,
    /// Nombre maximal de documents à créer lors de cette exécution.
    pub limit: Option<usize>,
    /// Simulation : lit aussi le texte OCR de Mayan pour affiner l'estimation du coût
    /// de l'IA (lent).
    pub with_text: bool,
    /// Import : attend la lecture des documents importés par le worker avant le
    /// rapport final.
    pub wait: bool,
    /// Demande d'arrêt (Ctrl-C) : les imports en cours se terminent, aucun autre ne démarre.
    pub stop: Arc<AtomicBool>,
    /// Affiche l'avancement sur la sortie d'erreur.
    pub progress: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct DuplicateGroup {
    pub kept: i64,
    pub merged: Vec<i64>,
    pub title: String,
}

#[derive(Debug, Default, Serialize)]
pub struct ReviewItem {
    pub mayan_ids: Vec<i64>,
    pub title: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub dry_run: bool,
    pub mayan_documents: usize,
    /// Documents Gedeon créés (ou à créer en simulation).
    pub created: usize,
    /// Documents Mayan identiques fusionnés dans un autre.
    pub duplicates_merged: usize,
    /// Groupes déjà importés lors d'une exécution précédente.
    pub already_imported: usize,
    /// Documents Gedeon existants complétés (fichier déjà présent, doublon ajouté depuis).
    pub completed: usize,
    /// Documents importés puis supprimés définitivement dans Gedeon (ignorés).
    pub deleted_in_gedeon: usize,
    /// Documents restant à importer (limite atteinte ou interruption).
    pub remaining: usize,
    pub interrupted: bool,
    /// États des documents créés à la fin de l'import (calculés par Gedeon après
    /// leur lecture).
    pub states: BTreeMap<String, usize>,
    /// Estimation du coût des propositions de l'IA pour les documents à créer.
    pub ai: Option<Estimate>,
    pub catalog: CatalogCounts,
    /// Éléments Mayan sans règle : type → valeur → nombre de documents.
    pub unrecognized: BTreeMap<String, BTreeMap<String, usize>>,
    /// Documents Mayan ayant plusieurs fichiers (seul le plus récent est importé).
    pub multiple_files: Vec<i64>,
    pub errors: Vec<ItemError>,
    pub duplicates: Vec<DuplicateGroup>,
    pub review: Vec<ReviewItem>,
    /// Détail des documents créés (ou à créer).
    pub documents: Vec<Planned>,
}

/// Libellé de lecture en cours dans les états.
const READING: &str = "en cours de lecture";

/// États des documents créés : lecture en cours, attente de l'IA, puis état calculé.
async fn states(pool: &PgPool, ids: &[Uuid]) -> anyhow::Result<BTreeMap<String, usize>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT CASE
             WHEN EXISTS (SELECT 1 FROM jobs j WHERE j.document_id = d.id AND j.kind = $2
                          AND j.status IN ('queued', 'running')) THEN $3
             WHEN d.ai_pending THEN 'en attente de l''IA'
             WHEN d.status = 'auto' THEN 'auto-confirmé'
             WHEN d.status = 'sample' THEN 'à contrôler'
             WHEN d.status = 'confirmed' THEN 'confirmé'
             ELSE 'non confirmé' END,
             count(*)
         FROM documents d WHERE d.id = ANY($1) AND d.deleted_at IS NULL GROUP BY 1",
    )
    .bind(ids)
    .bind(jobs::PROCESS_DOCUMENT)
    .bind(READING)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(k, n)| (k, usize::try_from(n).unwrap_or(0)))
        .collect())
}

fn kind_name(k: UnmatchedKind) -> &'static str {
    match k {
        UnmatchedKind::DocumentType => "types de document",
        UnmatchedKind::Metadata => "métadonnées",
        UnmatchedKind::Tag => "tags",
        UnmatchedKind::Cabinet => "cabinets",
        UnmatchedKind::Code => "codes de titre",
    }
}

/// Lit tous les documents Mayan avec leurs métadonnées, tags et cabinets.
pub async fn fetch_all(
    client: &Client,
    concurrency: usize,
    progress: bool,
) -> anyhow::Result<(Vec<mayan::MayanDoc>, Vec<ItemError>)> {
    let list = client.documents().await?;
    let total = list.len();
    if progress {
        eprintln!("{total} documents dans Mayan, lecture des détails…");
    }
    let done = AtomicUsize::new(0);
    let results: Vec<(i64, String, anyhow::Result<mayan::MayanDoc>)> =
        futures_util::stream::iter(list)
            .map(|d| {
                let done = &done;
                async move {
                    let (id, label) = (d.id, String::new());
                    let r = client.details(d).await;
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if progress && n.is_multiple_of(250) {
                        eprintln!("  {n}/{total}");
                    }
                    (id, label, r)
                }
            })
            .buffer_unordered(concurrency)
            .collect()
            .await;
    let mut docs = Vec::with_capacity(total);
    let mut errors = Vec::new();
    for (id, title, r) in results {
        match r {
            Ok(d) => docs.push(d),
            Err(e) => errors.push(ItemError {
                mayan_ids: vec![id],
                title,
                message: format!("lecture dans Mayan : {e:#}"),
            }),
        }
    }
    docs.sort_by_key(|d| d.id);
    Ok((docs, errors))
}

pub async fn run(client: &Client, opts: Options<'_>) -> anyhow::Result<Report> {
    let cfg = opts.mapping;
    let today = chrono::Utc::now().date_naive();
    let rules = Rules::new(cfg, today)?;
    let concurrency = cfg.mayan.concurrency;
    let mut report = Report {
        dry_run: opts.dry_run,
        ..Default::default()
    };

    let (docs, fetch_errors) = fetch_all(client, concurrency, opts.progress).await?;
    report.mayan_documents = docs.len() + fetch_errors.len();
    report.errors.extend(fetch_errors);
    let mut items = Vec::with_capacity(docs.len());
    for d in docs {
        if d.file_count > 1 {
            report.multiple_files.push(d.id);
        }
        let mapped = rules.map(&d);
        for (kind, value) in &mapped.unmatched {
            *report
                .unrecognized
                .entry(kind_name(*kind).into())
                .or_default()
                .entry(value.clone())
                .or_default() += 1;
        }
        items.push(plan::Item { doc: d, mapped });
    }
    let (plans, plan_errors) = plan::plan(items, &rules);
    report.errors.extend(plan_errors);

    // État dans Gedeon.
    let refs = import::known_refs(opts.pool).await?;
    let mut new = Vec::new();
    let mut to_complete = Vec::new();
    for p in plans {
        match import::existing(opts.pool, &refs, &p).await? {
            Existing::New => new.push(p),
            Existing::Done => report.already_imported += 1,
            Existing::Deleted => report.deleted_in_gedeon += 1,
            Existing::Complete(doc) => to_complete.push((doc, p)),
        }
    }
    if let Some(limit) = opts.limit
        && new.len() > limit
    {
        report.remaining = new.len() - limit;
        new.truncate(limit);
    }

    // Catalogue.
    let mut catalog = Catalog::load(opts.pool).await?;
    let needed: Vec<&Planned> = new
        .iter()
        .chain(to_complete.iter().map(|(_, p)| p))
        .collect();
    let missing = catalog.missing(&needed, &cfg.correspondents, &cfg.categories);
    if opts.dry_run {
        report.catalog = missing.counts();
    } else {
        report.catalog = catalog.create(opts.pool, &missing).await?;
        // Étiquette de provenance : technique, le garde-fou ne la mesure pas (issue #88).
        if !cfg.import.tag.trim().is_empty() {
            sqlx::query("UPDATE tags SET technical = true WHERE lower(name) = lower($1)")
                .bind(cfg.import.tag.trim())
                .execute(opts.pool)
                .await?;
        }
    }
    if opts.dry_run {
        report.completed = to_complete.len();
        // Estimation du coût de l'IA : texte de Mayan s'il est lu, une page sinon.
        let fetch_text = opts.with_text && cfg.import.mayan_text;
        if fetch_text && opts.progress {
            eprintln!("Lecture du texte OCR pour l'estimation du coût de l'IA…");
        }
        let read: Vec<(Planned, Result<u64, String>)> = futures_util::stream::iter(new)
            .map(|p| async move {
                if !fetch_text {
                    return (p, Ok(TYPICAL_CHARS));
                }
                let r = client.text(&p.primary).await;
                let r = r
                    .map(|t| t.chars().count() as u64)
                    .map_err(|e| format!("{e:#}"));
                (p, r)
            })
            .buffer_unordered(concurrency)
            .collect()
            .await;
        let mut lengths = Vec::with_capacity(read.len());
        for (p, r) in read {
            match r {
                Ok(n) => lengths.push(n),
                Err(e) => {
                    lengths.push(TYPICAL_CHARS);
                    report.errors.push(ItemError {
                        mayan_ids: p.mayan_ids.clone(),
                        title: p.title.clone(),
                        message: format!("texte OCR : {e}"),
                    });
                }
            }
            report.created += 1;
            report.documents.push(p);
        }
        report.ai = Some(gedeon_core::ai::estimate(opts.pool, &lengths).await?);
    } else {
        let estimate =
            gedeon_core::ai::estimate(opts.pool, &vec![TYPICAL_CHARS; new.len()]).await?;
        if opts.progress && !new.is_empty() {
            eprintln!("{}", estimate_line(&estimate));
        }
        report.ai = Some(estimate);
        for (doc, p) in &to_complete {
            match import::complete(opts.pool, opts.storage, &catalog, *doc, p).await {
                Ok(()) => report.completed += 1,
                Err(e) => report.errors.push(ItemError {
                    mayan_ids: p.mayan_ids.clone(),
                    title: p.title.clone(),
                    message: format!("{e:#}"),
                }),
            }
        }
        let total = new.len();
        if opts.progress {
            eprintln!("Import de {total} documents…");
        }
        let done = AtomicUsize::new(0);
        let skipped = AtomicUsize::new(0);
        let catalog = &catalog;
        let results = Mutex::new(Vec::new());
        let opts = &opts;
        futures_util::stream::iter(new)
            .for_each_concurrent(concurrency, |mut p| {
                let (done, skipped, results, stop) = (&done, &skipped, &results, &opts.stop);
                async move {
                    if stop.load(Ordering::Relaxed) {
                        skipped.fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                    let r = import_one(client, opts, catalog, &mut p).await;
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if opts.progress && (n % 50 == 0 || n == total) {
                        eprintln!("  {n}/{total}");
                    }
                    results.lock().await.push((p, r));
                }
            })
            .await;
        report.remaining += skipped.load(Ordering::Relaxed);
        report.interrupted = opts.stop.load(Ordering::Relaxed);
        let mut created = Vec::new();
        for (p, r) in results.into_inner() {
            match r {
                Ok(id) => {
                    created.push(id);
                    report.created += 1;
                    report.documents.push(p);
                }
                Err(e) => report.errors.push(ItemError {
                    mayan_ids: p.mayan_ids.clone(),
                    title: p.title.clone(),
                    message: format!("{e:#}"),
                }),
            }
        }
        report.states = if opts.wait && !created.is_empty() {
            if opts.progress {
                eprintln!("Attente de la lecture des documents importés par le worker…");
            }
            wait_reading(opts, &created).await?
        } else {
            states(opts.pool, &created).await?
        };
    }

    report.documents.sort_by_key(|p| p.primary.id);
    report.errors.sort_by_key(|e| e.mayan_ids.first().copied());
    for p in &report.documents {
        if p.mayan_ids.len() > 1 {
            report.duplicates_merged += p.mayan_ids.len() - 1;
            report.duplicates.push(DuplicateGroup {
                kept: p.mayan_ids[0],
                merged: p.mayan_ids[1..].to_vec(),
                title: p.title.clone(),
            });
        }
        if !p.review.is_empty() {
            report.review.push(ReviewItem {
                mayan_ids: p.mayan_ids.clone(),
                title: p.title.clone(),
                notes: p.review.iter().map(plan::Note::describe).collect(),
            });
        }
    }
    Ok(report)
}

async fn import_one(
    client: &Client,
    opts: &Options<'_>,
    catalog: &Catalog,
    p: &mut Planned,
) -> anyhow::Result<Uuid> {
    let cfg = opts.mapping;
    let text = if cfg.import.mayan_text {
        client.text(&p.primary).await?
    } else {
        String::new()
    };
    let staged = client
        .download(&p.primary, opts.storage, opts.max_file_size)
        .await?;
    import::create(opts.pool, opts.storage, catalog, p, staged, &text).await
}

/// Attend la lecture des documents importés (OCR, règles) par le worker, puis
/// renvoie leurs états.
async fn wait_reading(opts: &Options<'_>, ids: &[Uuid]) -> anyhow::Result<BTreeMap<String, usize>> {
    loop {
        let s = states(opts.pool, ids).await?;
        let reading = s.get(READING).copied().unwrap_or(0);
        if reading == 0 || opts.stop.load(Ordering::Relaxed) {
            return Ok(s);
        }
        if opts.progress {
            eprintln!("  lecture par Gedeon : {reading} document(s) restant(s)…");
        }
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
    }
}

fn dollars(micros: i64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let d = micros as f64 / 1e6;
    format!("{d:.2} $")
}

/// Estimation du coût de l'IA, sur une ligne.
fn estimate_line(e: &Estimate) -> String {
    if !e.enabled {
        return format!(
            "IA : propositions automatiques désactivées, aucun appel pour les {} documents.",
            e.documents
        );
    }
    format!(
        "IA ({}) pour {} documents : environ {}, au plus {} ; plafond du mois {}, déjà dépensé {}.{}",
        e.model,
        e.documents,
        dollars(e.likely_micros),
        dollars(e.max_micros),
        dollars(e.budget_micros),
        dollars(e.spent_micros),
        if e.likely_micros > e.budget_micros - e.spent_micros {
            " Le plafond sera sans doute atteint : les documents restants attendront le mois suivant,              un relèvement du plafond ou sa remise à zéro."
        } else {
            ""
        }
    )
}

impl Report {
    /// Résumé lisible.
    pub fn summary(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        let verb = if self.dry_run { "à créer" } else { "créés" };
        let _ = writeln!(
            s,
            "{} — {} documents lus dans Mayan",
            if self.dry_run {
                "Simulation (aucune écriture)"
            } else {
                "Import"
            },
            self.mayan_documents
        );
        let _ = writeln!(s, "  Documents Gedeon {verb} : {}", self.created);
        for (k, v) in &self.states {
            let _ = writeln!(s, "    {k} : {v}");
        }
        if let Some(e) = &self.ai {
            let _ = writeln!(s, "  {}", estimate_line(e));
        }
        let _ = writeln!(
            s,
            "  Doublons fusionnés : {} (dans {} documents)",
            self.duplicates_merged,
            self.duplicates.len()
        );
        if self.already_imported > 0 {
            let _ = writeln!(s, "  Déjà importés : {}", self.already_imported);
        }
        if self.completed > 0 {
            let _ = writeln!(s, "  Documents existants complétés : {}", self.completed);
        }
        if self.deleted_in_gedeon > 0 {
            let _ = writeln!(
                s,
                "  Ignorés (supprimés dans Gedeon) : {}",
                self.deleted_in_gedeon
            );
        }
        let c = &self.catalog;
        let _ = writeln!(
            s,
            "  Catalogue {verb} : {} catégories, {} correspondants ({} variantes), {} étiquettes, {} champs, {} dossiers",
            c.categories, c.correspondents, c.aliases, c.tags, c.fields, c.folders
        );
        if c.descriptions > 0 {
            let _ = writeln!(
                s,
                "  Descriptions de catégorie {} : {}",
                if self.dry_run {
                    "à écrire"
                } else {
                    "écrites"
                },
                c.descriptions
            );
        }
        if !self.multiple_files.is_empty() {
            let _ = writeln!(
                s,
                "  Documents à plusieurs fichiers (seul le plus récent est repris) : {}",
                self.multiple_files.len()
            );
        }
        for (kind, values) in &self.unrecognized {
            let mut v: Vec<(&String, &usize)> = values.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            let shown: Vec<String> = v
                .iter()
                .take(15)
                .map(|(k, n)| format!("{k} ({n})"))
                .collect();
            let more = if v.len() > 15 {
                format!(", … ({} de plus)", v.len() - 15)
            } else {
                String::new()
            };
            let _ = writeln!(s, "  Sans règle — {kind} : {}{more}", shown.join(", "));
        }
        if self.remaining > 0 {
            let _ = writeln!(
                s,
                "  Restant à importer : {}{}",
                self.remaining,
                if self.interrupted {
                    " (interrompu : relancez la commande pour reprendre)"
                } else {
                    ""
                }
            );
        }
        let _ = writeln!(s, "  Erreurs : {}", self.errors.len());
        for e in self.errors.iter().take(20) {
            let ids: Vec<String> = e.mayan_ids.iter().map(i64::to_string).collect();
            let _ = writeln!(
                s,
                "    n° {} « {} » : {}",
                ids.join(", "),
                e.title,
                e.message
            );
        }
        if self.errors.len() > 20 {
            let _ = writeln!(s, "    … (voir le rapport complet)");
        }
        s
    }
}
