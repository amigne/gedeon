//! Binaire `gedeon` : serveur web, traitements en tâche de fond, administration.

mod app;
mod frontend;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use gedeon_core::config::{Config, LogFormat};
use gedeon_core::db;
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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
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
        Command::Worker => worker(pool).await,
    }
}

fn init_tracing(config: &Config) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&config.log.filter));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match config.log.format {
        LogFormat::Json => builder.json().init(),
        LogFormat::Text => builder.init(),
    }
}

async fn serve(config: Config, pool: sqlx::PgPool) -> anyhow::Result<()> {
    let frontend = match &config.server.frontend_dir {
        Some(dir) => Some(frontend::Frontend::load(dir).context("chargement du frontend")?),
        None => {
            tracing::warn!("aucun frontend configuré : API seule");
            None
        }
    };
    let router = app::router(app::AppState { pool }, frontend, &config.server);
    let listener = tokio::net::TcpListener::bind(config.server.bind)
        .await
        .with_context(|| format!("écoute sur {}", config.server.bind))?;
    tracing::info!(adresse = %config.server.bind, "serveur démarré");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    tracing::info!("serveur arrêté");
    Ok(())
}

async fn worker(pool: sqlx::PgPool) -> anyhow::Result<()> {
    tracing::info!("worker démarré");
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if let Err(e) = db::ping(&pool).await {
                    tracing::error!(erreur = %e, "base de données injoignable");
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
