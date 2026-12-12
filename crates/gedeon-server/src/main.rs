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
use gedeon_core::storage::Storage;
use gedeon_core::{db, documents, sessions};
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
    tracing::info!("worker démarré");
    let policy = config.session.policy();
    let storage = Storage::new(&config.storage.data_dir);
    let mut tick = tokio::time::interval(Duration::from_secs(3600));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                match sessions::purge_expired(&pool, policy).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(sessions = n, "sessions expirées supprimées"),
                    Err(e) => tracing::error!(erreur = %e, "purge des sessions"),
                }
                match documents::purge_expired(&pool, &storage, config.storage.trash_days).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(documents = n, "corbeille : documents expirés supprimés"),
                    Err(e) => tracing::error!(erreur = %e, "purge de la corbeille"),
                }
            }
            () = shutdown_signal() => break,
        }
    }
    tracing::info!("worker arrêté");
    Ok(())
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
