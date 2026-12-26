//! Migration tool from Mayan EDMS to Gedeon (see docs/users/en/migration-mayan.md).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use clap::{Parser, Subcommand};
use gedeon_core::config::Config;
use gedeon_core::db;
use gedeon_core::storage::Storage;
use gedeon_migrate_mayan::config::MappingConfig;
use gedeon_migrate_mayan::mayan::Client;
use gedeon_migrate_mayan::{Options, inventory, run};

#[derive(Parser)]
#[command(
    name = "gedeon-migrate-mayan",
    version,
    about = "Migration Mayan EDMS 4.x → Gedeon"
)]
struct Cli {
    /// Configuration de Gedeon (base de données, stockage).
    #[arg(
        short,
        long,
        env = "GEDEON_CONFIG",
        default_value = "/etc/gedeon/gedeon.toml"
    )]
    config: PathBuf,

    /// Fichier de correspondances Mayan (jamais versionné).
    #[arg(short, long, env = "GEDEON_MAYAN_MAPPING")]
    mapping: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Liste la structure de Mayan et écrit un fichier de correspondances à compléter.
    Inventory {
        /// Fichier à créer (sortie standard par défaut).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Simulation : applique les règles sans rien écrire et produit un rapport.
    Plan {
        /// Rapport détaillé (JSON).
        #[arg(short, long)]
        report: Option<PathBuf>,
        /// Lit aussi le texte OCR de Mayan pour affiner l'estimation du coût de l'IA
        /// (plus lent).
        #[arg(long)]
        with_text: bool,
    },
    /// Import (reprenable : relancer la commande poursuit l'import sans doublon).
    Import {
        /// Rapport détaillé (JSON).
        #[arg(short, long)]
        report: Option<PathBuf>,
        /// Nombre maximal de documents à créer lors de cette exécution.
        #[arg(long)]
        limit: Option<usize>,
        /// Attend la lecture des documents importés par le worker (OCR, règles) avant
        /// le rapport final, pour en donner les états calculés.
        #[arg(long)]
        wait: bool,
    },
}

fn write_private(path: &PathBuf, data: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(path)
        .with_context(|| format!("création de {}", path.display()))?;
    f.write_all(data)?;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mapping = MappingConfig::load(&cli.mapping)?;
    let client = Client::new(&mapping.mayan)?;

    let (report_path, dry_run, limit, with_text, wait) = match cli.command {
        Command::Inventory { output } => {
            let s = inventory::skeleton(&client, &mapping.mayan).await?;
            match output {
                Some(p) => {
                    write_private(&p, s.as_bytes())?;
                    eprintln!("Fichier écrit : {}", p.display());
                }
                None => print!("{s}"),
            }
            return Ok(());
        }
        Command::Plan { report, with_text } => (report, true, None, with_text, false),
        Command::Import {
            report,
            limit,
            wait,
        } => (report, false, limit, false, wait),
    };

    let config = Config::load(&cli.config).context("chargement de la configuration de Gedeon")?;
    let pool = db::connect(&config.database)
        .await
        .context("connexion à la base de données")?;
    if dry_run {
        // La simulation n'applique pas les migrations : la base doit être à jour.
        let applied: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM information_schema.tables
                            WHERE table_name = 'document_external_refs')",
        )
        .fetch_one(&pool)
        .await?;
        anyhow::ensure!(
            applied,
            "la base de Gedeon n'est pas à jour : démarrez Gedeon (ou « gedeon migrate ») d'abord"
        );
    } else {
        db::migrate(&pool).await.context("migration de la base")?;
    }
    let storage = Storage::new(&config.storage.data_dir);
    if !dry_run {
        storage.init().await?;
    }

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                eprintln!("\nInterruption demandée : fin des imports en cours…");
                stop.store(true, Ordering::Relaxed);
            }
        });
    }
    let report = run(
        &client,
        Options {
            mapping: &mapping,
            pool: &pool,
            storage: &storage,
            max_file_size: config
                .storage
                .max_file_mb
                .saturating_mul(1024 * 1024)
                .max(1),
            dry_run,
            limit,
            with_text,
            wait,
            stop,
            progress: true,
        },
    )
    .await?;
    print!("{}", report.summary());
    if let Some(p) = report_path {
        let json = serde_json::to_vec_pretty(&report)?;
        write_private(&p, &json)?;
        println!("Rapport détaillé : {}", p.display());
    }
    if !dry_run && report.created > 0 {
        println!(
            "Les documents seront océrisés par Gedeon en tâche de fond (basse priorité) ; \
             le texte de Mayan reste cherchable en attendant."
        );
    }
    Ok(())
}
