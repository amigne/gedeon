//! Commandes d'administration en ligne de commande (`gedeon user …`, `gedeon backup keygen`).
//!
//! Elles servent à créer le premier administrateur et à dépanner un compte
//! (mot de passe oublié, téléphone perdu…) sans passer par l'interface web.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use clap::{Subcommand, ValueEnum};
use gedeon_core::accounts::{self, NewUser, Role, UserUpdate};
use gedeon_core::audit::{self, Actor};
use gedeon_core::sessions;
use serde_json::json;
use sqlx::PgPool;

#[derive(Clone, Copy, ValueEnum)]
pub enum RoleArg {
    Admin,
    Editor,
    Reader,
}

impl From<RoleArg> for Role {
    fn from(r: RoleArg) -> Self {
        match r {
            RoleArg::Admin => Role::Admin,
            RoleArg::Editor => Role::Editor,
            RoleArg::Reader => Role::Reader,
        }
    }
}

#[derive(Subcommand)]
pub enum UserCommand {
    /// Liste les comptes.
    List,
    /// Crée un compte. Le mot de passe est demandé (ou lu sur l'entrée standard).
    Create {
        username: String,
        #[arg(long, value_enum)]
        role: RoleArg,
        /// Nom affiché (par défaut : l'identifiant).
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        email: Option<String>,
    },
    /// Définit un nouveau mot de passe et ferme les sessions du compte.
    ResetPassword { username: String },
    /// Désactive la double authentification (téléphone perdu).
    ResetTotp { username: String },
    /// Lève le verrouillage consécutif à des échecs de connexion.
    Unlock { username: String },
    /// Désactive un compte et ferme ses sessions.
    Disable { username: String },
    /// Réactive un compte.
    Enable { username: String },
}

fn cli_actor() -> Actor {
    Actor {
        username: Some("cli".into()),
        ..Actor::default()
    }
}

/// Lit un mot de passe : saisie masquée et confirmée dans un terminal,
/// première ligne de l'entrée standard sinon (scripts).
fn read_password() -> anyhow::Result<String> {
    if std::io::stdin().is_terminal() {
        let p1 = rpassword::prompt_password("Mot de passe : ")?;
        let p2 = rpassword::prompt_password("Confirmation : ")?;
        if p1 != p2 {
            bail!("les mots de passe ne correspondent pas");
        }
        Ok(p1)
    } else {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }
}

async fn find(pool: &PgPool, username: &str) -> anyhow::Result<accounts::User> {
    accounts::find_by_username(pool, username)
        .await?
        .with_context(|| format!("compte « {username} » introuvable"))
}

pub async fn run_user(pool: &PgPool, cmd: UserCommand) -> anyhow::Result<()> {
    let actor = cli_actor();
    match cmd {
        UserCommand::List => {
            for u in accounts::list(pool).await? {
                let v = accounts::UserView::from(&u);
                println!(
                    "{:<24} {:<7} {:<30} 2FA:{} {}{}",
                    v.username,
                    format!("{:?}", v.role).to_lowercase(),
                    v.display_name,
                    if v.totp_enabled { "oui" } else { "non" },
                    if v.disabled { "[désactivé] " } else { "" },
                    if v.locked { "[verrouillé]" } else { "" },
                );
            }
        }
        UserCommand::Create {
            username,
            role,
            name,
            email,
        } => {
            let password = read_password()?;
            let user = accounts::create(
                pool,
                NewUser {
                    display_name: name.unwrap_or_else(|| username.clone()),
                    username,
                    email,
                    role: role.into(),
                    password,
                },
            )
            .await?;
            audit::record(
                pool,
                &actor,
                "user.created",
                Some(&user.username),
                json!({ "role": user.role }),
            )
            .await?;
            println!("Compte « {} » créé.", user.username);
        }
        UserCommand::ResetPassword { username } => {
            let user = find(pool, &username).await?;
            let password = read_password()?;
            accounts::set_password(pool, user.id, password).await?;
            sessions::delete_for_user(pool, user.id, None).await?;
            audit::record(
                pool,
                &actor,
                "user.password_reset",
                Some(&user.username),
                json!({}),
            )
            .await?;
            println!(
                "Mot de passe de « {} » modifié ; sessions fermées.",
                user.username
            );
        }
        UserCommand::ResetTotp { username } => {
            let user = find(pool, &username).await?;
            accounts::reset_totp(pool, user.id).await?;
            audit::record(
                pool,
                &actor,
                "user.totp_reset",
                Some(&user.username),
                json!({}),
            )
            .await?;
            println!(
                "Double authentification de « {} » désactivée ; sessions fermées.",
                user.username
            );
        }
        UserCommand::Unlock { username } => {
            let user = find(pool, &username).await?;
            accounts::unlock(pool, user.id).await?;
            audit::record(
                pool,
                &actor,
                "user.unlocked",
                Some(&user.username),
                json!({}),
            )
            .await?;
            println!("Compte « {} » déverrouillé.", user.username);
        }
        UserCommand::Disable { username } => {
            set_disabled(pool, &actor, &username, true).await?;
        }
        UserCommand::Enable { username } => {
            set_disabled(pool, &actor, &username, false).await?;
        }
    }
    Ok(())
}

async fn set_disabled(
    pool: &PgPool,
    actor: &Actor,
    username: &str,
    disabled: bool,
) -> anyhow::Result<()> {
    let user = find(pool, username).await?;
    let user = accounts::update(
        pool,
        user.id,
        UserUpdate {
            disabled: Some(disabled),
            ..UserUpdate::default()
        },
    )
    .await?;
    if disabled {
        sessions::delete_for_user(pool, user.id, None).await?;
    }
    audit::record(
        pool,
        actor,
        "user.updated",
        Some(&user.username),
        json!({ "disabled": disabled }),
    )
    .await?;
    println!(
        "Compte « {} » {}.",
        user.username,
        if disabled {
            "désactivé"
        } else {
            "réactivé"
        }
    );
    Ok(())
}

#[derive(Subcommand)]
pub enum BackupCommand {
    /// Génère une clé age post-quantique pour chiffrer les sauvegardes (comme `age-keygen -pq`).
    ///
    /// La clé privée va dans FICHIER, ou sur la sortie standard ; la clé publique,
    /// à placer dans backup.recipients, est affichée sur la sortie d'erreur.
    Keygen {
        /// Fichier où écrire la clé privée (créé en mode 600, jamais écrasé).
        #[arg(short, long, value_name = "FICHIER")]
        output: Option<PathBuf>,
    },
}

pub fn run_backup(cmd: BackupCommand) -> anyhow::Result<()> {
    match cmd {
        BackupCommand::Keygen { output } => keygen(output.as_deref()),
    }
}

/// Compte rendu de `gedeon backup`. L'empreinte se compare à celle qu'affiche
/// `gedeon restore` : un conteneur `run --rm` ne laisse pas de journal (issue #172).
pub fn backup_summary(r: &gedeon_core::backup::Report) -> String {
    use std::fmt::Write;
    let mut out = format!(
        "Sauvegarde créée : {} ({} octets, {} documents, {} fichiers).\n\
         Empreinte SHA-256 : {}\n",
        r.archive.display(),
        r.size,
        r.documents,
        r.files_archived,
        r.sha256
    );
    if r.files_vanished > 0 {
        let _ = writeln!(
            out,
            "{} fichiers ont disparu pendant la sauvegarde (purge simultanée).",
            r.files_vanished
        );
    }
    for name in &r.pruned {
        let _ = writeln!(out, "Rétention : {name} supprimée.");
    }
    out
}

fn keygen(output: Option<&Path>) -> anyhow::Result<()> {
    use gedeon_core::backup;
    let key = backup::generate_key();
    let text = backup::expose(&key.identity_file);
    match output {
        Some(path) => write_private(path, text.as_bytes())
            .with_context(|| format!("écriture de la clé privée dans {}", path.display()))?,
        None => {
            if std::io::stdout().is_terminal() {
                eprintln!(
                    "Attention : la clé privée s'affiche à l'écran. Préférez « -o FICHIER » \
                     ou une redirection vers un fichier."
                );
            }
            let mut out = std::io::stdout().lock();
            out.write_all(text.as_bytes())?;
            out.flush()?;
        }
    }
    eprintln!("Clé publique : {}", key.public_key);
    eprintln!(
        "Placez-la dans backup.recipients (ou GEDEON_BACKUP_RECIPIENTS). Conservez la clé privée \
         HORS du serveur Gedeon (gestionnaire de mots de passe, clé USB…) : sans elle, aucune \
         sauvegarde ne peut être restaurée."
    );
    Ok(())
}

/// Crée `path` en mode 600 ; refuse d'écraser un fichier existant.
fn write_private(path: &Path, data: &[u8]) -> anyhow::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("le fichier existe déjà, il n'est pas écrasé")
        } else {
            e.into()
        }
    })?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sauvegarde_manuelle_affiche_l_empreinte() {
        let report = gedeon_core::backup::Report {
            archive: "/backups/gedeon-20261224-030000.tar.zst.age".into(),
            size: 1234,
            documents: 2,
            files_archived: 3,
            files_vanished: 0,
            pruned: vec!["gedeon-20261201-030000.tar.zst.age".into()],
            sha256: "ab".repeat(32),
        };
        let text = backup_summary(&report);
        assert!(text.contains(&report.sha256), "{text}");
        assert!(text.contains("gedeon-20261201-030000.tar.zst.age supprimée"));
    }

    #[test]
    fn cle_privee_en_mode_600_sans_ecraser() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cle.key");
        write_private(&path, b"secret").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let err = write_private(&path, b"autre").unwrap_err();
        assert!(err.to_string().contains("existe déjà"));
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
    }
}
