//! Binaire `gedeon` : serveur web, traitements en tâche de fond, administration.

#[cfg(test)]
mod api_tests;
mod app;
mod auth;
mod busy;
mod cli;
mod error;
mod frontend;
mod routes;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use gedeon_core::config::{Config, LogFormat};
use gedeon_core::crypto::SecretBox;
use gedeon_core::processing::Processor;
use gedeon_core::storage::Storage;
use gedeon_core::{backup, db, documents, jobs, semantic, sessions};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "gedeon", version, about = "Gedeon — GED personnelle")]
struct Cli {
    /// Fichier de configuration (facultatif si tout est fourni par l'environnement).
    #[arg(
        short,
        long,
        env = "GEDEON_CONFIG",
        default_value = "/etc/gedeon/gedeon.toml"
    )]
    config: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Lance l'interface web et l'API.
    Serve,
    /// Lance les traitements en tâche de fond (OCR, relève des sources…).
    Worker,
    /// Applique les migrations de la base puis s'arrête.
    Migrate,
    /// Gestion des comptes (création du premier administrateur, dépannage).
    #[command(subcommand)]
    User(cli::UserCommand),
    /// Génère une clé maîtresse (à placer dans security.secret_key_file).
    GenerateSecretKey,
    /// Crée une sauvegarde chiffrée maintenant (dans backup.dir), puis applique la rétention.
    Backup {
        #[command(subcommand)]
        command: Option<cli::BackupCommand>,
    },
    /// Restaure une sauvegarde dans une installation neuve (base et dossier de données vides).
    Restore {
        /// Archive `gedeon-….tar.zst.age`.
        archive: PathBuf,
        /// Fichier d'identité age contenant la clé privée (AGE-SECRET-KEY-PQ-1… ou AGE-SECRET-KEY-1…).
        #[arg(short, long)]
        identity: PathBuf,
        /// Écrit ici la clé maîtresse de la sauvegarde si elle diffère de la clé configurée.
        #[arg(long)]
        key_out: Option<PathBuf>,
        /// Écrit ici le fichier de configuration contenu dans la sauvegarde.
        #[arg(long)]
        config_out: Option<PathBuf>,
        /// Restaure sans demander de confirmation (scripts). Le résumé de l'archive est
        /// tout de même affiché.
        #[arg(long)]
        yes: bool,
    },
    /// Reconstruit la base à partir des metadata.json (perte de la base sans sauvegarde).
    Rebuild,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if let Command::GenerateSecretKey = cli.command {
        println!("{}", SecretBox::generate_base64());
        return Ok(());
    }
    // Sans configuration ni base : la clé se génère sur n'importe quel poste.
    if let Command::Backup { command: Some(cmd) } = cli.command {
        return cli::run_backup(cmd);
    }

    let config = Config::load(&cli.config).context("chargement de la configuration")?;
    init_tracing(&config);

    let pool = db::connect(&config.database)
        .await
        .context("connexion à la base de données")?;
    // La restauration amène elle-même le schéma au niveau de la sauvegarde.
    if let Command::Restore {
        archive,
        identity,
        key_out,
        config_out,
        yes,
    } = cli.command
    {
        return restore(&config, &pool, archive, identity, key_out, config_out, yes).await;
    }
    db::migrate(&pool).await.context("migration de la base")?;
    // Secrets écrits par une version antérieure (sans donnée associée) : rechiffrés
    // une fois, avant tout usage.
    let reseal = db::reseal_secrets(&pool, &config.security.secret_box()?)
        .await
        .context("rechiffrement des secrets")?;
    if reseal.resealed > 0 {
        tracing::info!(
            secrets = reseal.resealed,
            "secrets rechiffrés au nouveau format"
        );
    }
    if reseal.failed > 0 {
        tracing::warn!(
            secrets = reseal.failed,
            "secrets indéchiffrables avec la clé maîtresse configurée : nouvel essai au \
             prochain démarrage"
        );
    }

    match cli.command {
        Command::Migrate => {
            tracing::info!("migrations appliquées");
            Ok(())
        }
        Command::Serve => serve(config, pool).await,
        Command::Worker => worker(config, pool, cli.config.clone()).await,
        Command::User(cmd) => cli::run_user(&pool, cmd).await,
        Command::Backup { command: None } => {
            let storage = Storage::new(&config.storage.data_dir);
            storage.init().await?;
            let report = backup::create(&pool, &storage, &config, Some(&cli.config), VERSION)
                .await
                .context("sauvegarde")?;
            println!(
                "Sauvegarde créée : {} ({} octets, {} documents, {} fichiers).",
                report.archive.display(),
                report.size,
                report.documents,
                report.files_archived
            );
            if report.files_vanished > 0 {
                println!(
                    "{} fichiers ont disparu pendant la sauvegarde (purge simultanée).",
                    report.files_vanished
                );
            }
            for name in report.pruned {
                println!("Rétention : {name} supprimée.");
            }
            Ok(())
        }
        Command::Rebuild => {
            let storage = Storage::new(&config.storage.data_dir);
            storage.init().await?;
            let r = gedeon_core::rebuild::rebuild(&pool, &storage, &config.storage.data_dir)
                .await
                .context("reconstruction")?;
            println!(
                "Reconstruction terminée : {} documents, {} fichiers, {} catégories, {} correspondants, \
                 {} étiquettes, {} champs, {} dossiers, {} liens.",
                r.documents,
                r.files,
                r.categories,
                r.correspondents,
                r.tags,
                r.fields,
                r.folders,
                r.links
            );
            for w in &r.warnings {
                println!("Attention : {w}");
            }
            println!(
                "Le texte est réextrait par le worker. Recréez les comptes avec « gedeon user create »."
            );
            Ok(())
        }
        Command::GenerateSecretKey
        | Command::Restore { .. }
        | Command::Backup { command: Some(_) } => unreachable!(),
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

async fn restore(
    config: &Config,
    pool: &sqlx::PgPool,
    archive: PathBuf,
    identity: PathBuf,
    key_out: Option<PathBuf>,
    config_out: Option<PathBuf>,
    yes: bool,
) -> anyhow::Result<()> {
    let storage = Storage::new(&config.storage.data_dir);
    storage.init().await?;
    let opts = gedeon_core::restore::Options {
        archive,
        identity,
        key_out,
        config_out,
    };
    let r = gedeon_core::restore::restore(
        pool,
        &storage,
        &config.storage.data_dir,
        &config.security.secret_key_text()?,
        &opts,
        &move |summary| confirm_restore(summary, yes),
    )
    .await
    .context("restauration")?;
    println!(
        "Restauration terminée : sauvegarde du {} (Gedeon {}), {} documents, {} fichiers, {} lignes.",
        r.created_at.format("%Y-%m-%d %H:%M UTC"),
        r.gedeon_version,
        r.documents,
        r.files_restored,
        r.rows
    );
    if let Some(k) = &r.key_written {
        println!(
            "Clé maîtresse de la sauvegarde écrite dans {} : installez-la à la place de la clé actuelle \
             (security.secret_key_file) avant de démarrer Gedeon.",
            k.display()
        );
    }
    if let Some(c) = &r.config_written {
        println!("Configuration sauvegardée écrite dans {}.", c.display());
    }
    if r.damaged.is_empty() {
        println!("Tous les fichiers sont présents et intacts.");
    } else {
        println!("{} fichiers manquants ou altérés :", r.damaged.len());
        for d in &r.damaged {
            println!("  {d}");
        }
        anyhow::bail!("restauration incomplète");
    }
    Ok(())
}

fn init_tracing(config: &Config) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&config.log.filter));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr);
    match config.log.format {
        LogFormat::Json => builder.json().init(),
        LogFormat::Text => builder.init(),
    }
}

async fn serve(config: Config, pool: sqlx::PgPool) -> anyhow::Result<()> {
    if !config.session.cookie_secure {
        tracing::warn!(
            "session.cookie_secure = false : le cookie de session peut circuler en clair (développement uniquement)"
        );
    }
    let frontend = match &config.server.frontend_dir {
        Some(dir) => Some(frontend::Frontend::load(dir).context("chargement du frontend")?),
        None => {
            tracing::warn!("aucun frontend configuré : API seule");
            None
        }
    };
    if gedeon_core::accounts::count(&pool).await? == 0 {
        tracing::warn!(
            "aucun compte : créez un administrateur avec « gedeon user create --role admin <identifiant> »"
        );
    }
    let state = app::AppState::new(pool, &config)?;
    if let Some(enc) = state.semantic.clone() {
        // Modèle des questions chargé dès le démarrage (ou dès qu'il est téléchargé) et
        // gardé, sauf délai de libération configuré (issue #102).
        tokio::spawn(async move {
            loop {
                enc.maintain().await;
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
    }
    state
        .storage
        .init()
        .await
        .with_context(|| format!("dossier de données {}", config.storage.data_dir.display()))?;
    let router = app::router(state, frontend, &config.server);
    let listener = tokio::net::TcpListener::bind(config.server.bind)
        .await
        .with_context(|| format!("écoute sur {}", config.server.bind))?;
    tracing::info!(adresse = %config.server.bind, "serveur démarré");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    tracing::info!("serveur arrêté");
    Ok(())
}

async fn worker(config: Config, pool: sqlx::PgPool, config_file: PathBuf) -> anyhow::Result<()> {
    let storage = Storage::new(&config.storage.data_dir);
    storage.init().await?;
    storage.clean_work_dirs().await?;
    let ai = gedeon_core::ai::Ai::new(config.security.secret_box()?, &config.ai)
        .context("client de l'IA")?;
    let processor = Processor::new(pool.clone(), storage.clone(), &config.processing)
        .context("configuration du traitement")?
        .with_ai(ai.clone());
    // Un seul worker par instance : les tâches « en cours » au démarrage ont été interrompues.
    let n = jobs::requeue_stale(&pool, chrono::Duration::zero()).await?;
    if n > 0 {
        tracing::info!(taches = n, "tâches interrompues remises en file");
    }
    let n = jobs::enqueue_unprocessed(&pool).await?;
    if n > 0 {
        tracing::info!(documents = n, "documents jamais traités mis en file");
    }
    // Sources automatiques : relevées en parallèle des traitements (un OCR long ne
    // retarde pas l'arrivée des documents).
    let runner = gedeon_core::sources::Runner::new(
        pool.clone(),
        storage.clone(),
        config.security.secret_box()?,
        config.sources.clone(),
        config.storage.max_file_mb * 1024 * 1024,
    );
    let sources_task = tokio::spawn(async move {
        loop {
            if let Err(e) = runner.run_due().await {
                tracing::error!(erreur = %e, "relève des sources");
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
    // Sauvegardes : planifiées ou demandées depuis l'interface, hors de la boucle des
    // traitements (une sauvegarde peut durer).
    if let Err(e) = backup::clean_partial(&config.backup.dir).await {
        tracing::warn!(erreur = %e, "nettoyage des sauvegardes interrompues");
    }
    let backup_task = {
        let (pool, storage, config) = (pool.clone(), storage.clone(), config.clone());
        let config_file = config_file.clone();
        tokio::spawn(async move {
            loop {
                match backup::run_if_due(&pool, &storage, &config, Some(&config_file), VERSION)
                    .await
                {
                    Ok(Some(r)) => tracing::info!(
                        archive = %r.archive.display(),
                        octets = r.size,
                        documents = r.documents,
                        supprimees = r.pruned.len(),
                        sha256 = %r.sha256,
                        "sauvegarde terminée"
                    ),
                    Ok(None) => {}
                    Err(e) => tracing::error!(erreur = %e, "échec de la sauvegarde"),
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        })
    };
    // Reprise du fonds migré par l'IA (F-62) : suivi des lots et envoi du suivant ;
    // rattrapage des documents en attente de l'IA quand le plafond se libère (F-64).
    let backfill_task = {
        let pool = pool.clone();
        tokio::spawn(async move {
            loop {
                match gedeon_core::ai::catch_up(&pool).await {
                    Ok(n) if n > 0 => {
                        tracing::info!(documents = n, "rattrapage des propositions de l'IA");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::error!(erreur = %e, "rattrapage des propositions de l'IA"),
                }
                match ai.backfill_tick(&pool).await {
                    Ok(t) if t.submitted + t.collected > 0 => tracing::info!(
                        envoyes = t.submitted,
                        releves = t.collected,
                        "reprise du fonds migré par l'IA"
                    ),
                    Ok(_) => {}
                    Err(e) => tracing::error!(erreur = %e, "reprise du fonds migré par l'IA"),
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        })
    };
    // Alertes aux administrateurs (sauvegardes, sources) et rappels d'échéances :
    // toutes les 5 minutes.
    let alerts_task = {
        let pool = pool.clone();
        let mailer = gedeon_core::mail::Mailer::new(
            config.security.secret_box()?,
            config.smtp.ca_file.clone(),
        );
        let instance = config.server.instance_name.clone();
        let backup_enabled =
            !config.backup.recipients.is_empty() && config.backup.schedule()?.is_some();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            loop {
                match gedeon_core::alerts::check(&pool, &mailer, &instance, backup_enabled).await {
                    Ok(c) if c.opened + c.resolved > 0 => tracing::info!(
                        ouvertes = c.opened,
                        resolues = c.resolved,
                        "alertes envoyées aux administrateurs"
                    ),
                    Ok(_) => {}
                    Err(e) => tracing::error!(erreur = %e, "vérification des alertes"),
                }
                // Récapitulatifs des échéances (heure locale, variable TZ).
                match gedeon_core::deadlines::send_digests(
                    &pool,
                    &mailer,
                    &instance,
                    chrono::Local::now().naive_local(),
                )
                .await
                {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(messages = n, "rappels d'échéances envoyés"),
                    Err(e) => tracing::error!(erreur = %e, "rappels d'échéances"),
                }
                tokio::time::sleep(Duration::from_secs(300)).await;
            }
        })
    };
    // Recherche par le sens : modèle préparé en parallèle (téléchargement unique),
    // vectorisation quand la file de tâches est vide.
    let (engine_tx, engine_rx) = tokio::sync::watch::channel(None::<semantic::Engine>);
    let semantic_task = config.semantic.enabled.then(|| {
        let (pool, cfg) = (pool.clone(), config.semantic.clone());
        let base = cfg.model_dir(&config.storage);
        tokio::spawn(async move {
            loop {
                match semantic::prepare(&pool, &cfg, &base).await {
                    Ok(engine) => {
                        tracing::info!(
                            modele = semantic::model::MODEL_ID,
                            memoire_mo = semantic::rss_mb(),
                            "recherche par le sens : modèle prêt"
                        );
                        let _ = engine_tx.send(Some(engine));
                        break;
                    }
                    Err(e) => {
                        tracing::error!(erreur = %e, "recherche par le sens : modèle indisponible (nouvel essai dans une heure)");
                        let _ = semantic::set_state(&pool, semantic::ModelState::Error, Some(&e.to_string())).await;
                        tokio::time::sleep(Duration::from_secs(3600)).await;
                    }
                }
            }
        })
    });
    tracing::info!("worker démarré");

    let policy = config.session.policy();
    let mut last_maintenance: Option<std::time::Instant> = None;
    // Relit le texte de tous les documents : une fois par jour, pas dès le démarrage.
    let mut next_words_purge = std::time::Instant::now() + Duration::from_secs(3600);
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        if last_maintenance.is_none_or(|t| t.elapsed() >= Duration::from_secs(3600)) {
            maintain(&config, &pool, &storage, policy).await;
            last_maintenance = Some(std::time::Instant::now());
        }
        if std::time::Instant::now() >= next_words_purge {
            match documents::purge_search_words(&pool).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(mots = n, "vocabulaire de recherche nettoyé"),
                Err(e) => tracing::error!(erreur = %e, "nettoyage du vocabulaire de recherche"),
            }
            next_words_purge = std::time::Instant::now() + Duration::from_secs(24 * 3600);
        }
        // La réservation n'est jamais interrompue : une tâche réservée puis perdue
        // resterait bloquée.
        match jobs::claim(&pool).await {
            Ok(Some(job)) => {
                tracing::info!(tache = job.id, type_ = %job.kind, document = ?job.document_id, "traitement");
                let started = std::time::Instant::now();
                tokio::select! {
                    result = processor.run(&job) => {
                        let outcome = match &result {
                            Ok(()) => jobs::complete(&pool, job.id).await,
                            Err(e) => {
                                tracing::warn!(tache = job.id, erreur = %e, "échec du traitement");
                                jobs::fail(&pool, &job, &e.to_string()).await
                            }
                        };
                        if let Err(e) = outcome {
                            tracing::error!(erreur = %e, "mise à jour de la file de tâches");
                        }
                        tracing::info!(
                            tache = job.id,
                            duree_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                            ok = result.is_ok(),
                            "traitement terminé"
                        );
                    }
                    () = &mut shutdown => {
                        // Les outils externes sont arrêtés (kill_on_drop) ; la tâche sera reprise.
                        let _ = jobs::release(&pool, job.id).await;
                        break;
                    }
                }
            }
            Ok(None) => {
                let engine = engine_rx.borrow().clone();
                let idle = match engine {
                    // Rien d'urgent : vectorisation, interrompue dès qu'une tâche arrive.
                    Some(engine) => tokio::select! {
                        r = semantic::step(&pool, &engine, &config.semantic, || async {
                            jobs::ready(&pool).await.unwrap_or(true)
                        }) => match r {
                            Ok(semantic::Step::Idle) => true,
                            Ok(_) => false,
                            Err(e) => {
                                tracing::error!(erreur = %e, "vectorisation");
                                true
                            }
                        },
                        () = &mut shutdown => break,
                    },
                    None => true,
                };
                if idle {
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_secs(3)) => {}
                        () = &mut shutdown => break,
                    }
                }
            }
            Err(e) => {
                tracing::error!(erreur = %e, "lecture de la file de tâches");
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(10)) => {}
                    () = &mut shutdown => break,
                }
            }
        }
    }
    sources_task.abort();
    backup_task.abort();
    alerts_task.abort();
    backfill_task.abort();
    if let Some(t) = semantic_task {
        t.abort();
    }
    tracing::info!("worker arrêté");
    Ok(())
}

/// Affiche le résumé de l'archive et demande confirmation (sauf `--yes`). Une archive
/// age peut être fabriquée par quiconque connaît la clé publique : vérifiez la date
/// et les comptes administrateurs avant d'accepter.
fn confirm_restore(s: &gedeon_core::restore::Summary, yes: bool) -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    println!(
        "Sauvegarde du {} (Gedeon {}, date et version déclarées par l'archive), \
         {} documents importés.",
        s.created_at.format("%Y-%m-%d %H:%M UTC"),
        s.gedeon_version,
        s.documents
    );
    println!(
        "Empreinte SHA-256 de l'archive : {}\n  à comparer avec celle du journal du worker \
         (« sauvegarde terminée », champ sha256) ou notée ailleurs à sa création.",
        s.archive_sha256
    );
    println!("Comptes administrateurs actifs :");
    for (name, created) in &s.admins {
        println!("  {name} (créé le {})", created.format("%Y-%m-%d"));
    }
    if s.admins.is_empty() {
        println!("  (aucun)");
    }
    if yes {
        return true;
    }
    if !std::io::stdin().is_terminal() {
        eprintln!("Confirmation impossible sans terminal : relancez avec --yes.");
        return false;
    }
    print!("Restaurer cette sauvegarde ? [o/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    matches!(
        answer.trim().to_lowercase().as_str(),
        "o" | "oui" | "y" | "yes"
    )
}

/// Tâches d'entretien périodiques (toutes les heures).
async fn maintain(
    config: &Config,
    pool: &sqlx::PgPool,
    storage: &Storage,
    policy: gedeon_core::sessions::SessionPolicy,
) {
    match sessions::purge_expired(pool, policy).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(sessions = n, "sessions expirées supprimées"),
        Err(e) => tracing::error!(erreur = %e, "purge des sessions"),
    }
    if let Err(e) = gedeon_core::accounts::purge_known_devices(pool).await {
        tracing::error!(erreur = %e, "purge des appareils connus");
    }
    // Un dépôt en cours écrit sans arrêt : un jour sans écriture, il est abandonné.
    match storage.clean_uploads(Duration::from_secs(24 * 3600)).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(fichiers = n, "téléversements abandonnés supprimés"),
        Err(e) => tracing::error!(erreur = %e, "nettoyage des téléversements"),
    }
    match documents::sweep_purged(pool, storage).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(dossiers = n, "suppressions interrompues terminées"),
        Err(e) => tracing::error!(erreur = %e, "suppressions interrompues"),
    }
    match documents::purge_expired(pool, storage, config.storage.trash_days).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(documents = n, "corbeille : documents expirés supprimés"),
        Err(e) => tracing::error!(erreur = %e, "purge de la corbeille"),
    }
    if let Err(e) = jobs::purge_finished(pool, 30).await {
        tracing::error!(erreur = %e, "purge de l'historique des tâches");
    }
    // Filet de sécurité : tâche bloquée bien au-delà de toute durée raisonnable.
    if let Err(e) = jobs::requeue_stale(pool, chrono::Duration::hours(12)).await {
        tracing::error!(erreur = %e, "tâches bloquées");
    }
}

/// Attend Ctrl+C ou SIGTERM (arrêt du conteneur).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
