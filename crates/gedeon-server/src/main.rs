//! Binaire `gedeon` : serveur web, traitements en tâche de fond, administration.

#[cfg(test)]
mod api_tests;
mod app;
mod auth;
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
use gedeon_core::{db, documents, jobs, sessions};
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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if let Command::GenerateSecretKey = cli.command {
        println!("{}", SecretBox::generate_base64());
        return Ok(());
    }

    let config = Config::load(&cli.config).context("chargement de la configuration")?;
    init_tracing(&config);

    let pool = db::connect(&config.database)
        .await
        .context("connexion à la base de données")?;
    db::migrate(&pool).await.context("migration de la base")?;

    match cli.command {
        Command::Migrate => {
            tracing::info!("migrations appliquées");
            Ok(())
        }
        Command::Serve => serve(config, pool).await,
        Command::Worker => worker(config, pool).await,
        Command::User(cmd) => cli::run_user(&pool, cmd).await,
        Command::GenerateSecretKey => unreachable!(),
    }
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

async fn worker(config: Config, pool: sqlx::PgPool) -> anyhow::Result<()> {
    let storage = Storage::new(&config.storage.data_dir);
    storage.init().await?;
    storage.clean_work_dirs().await?;
    let processor = Processor::new(pool.clone(), storage.clone(), &config.processing)
        .context("configuration du traitement")?;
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
    tracing::info!("worker démarré");

    let policy = config.session.policy();
    let mut last_maintenance: Option<std::time::Instant> = None;
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        if last_maintenance.is_none_or(|t| t.elapsed() >= Duration::from_secs(3600)) {
            maintain(&config, &pool, &storage, policy).await;
            last_maintenance = Some(std::time::Instant::now());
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
            Ok(None) => tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(3)) => {}
                () = &mut shutdown => break,
            },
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
    tracing::info!("worker arrêté");
    Ok(())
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
