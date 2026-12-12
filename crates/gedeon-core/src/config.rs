//! Configuration : fichier TOML, surchargé par les variables d'environnement
//! préfixées `GEDEON_` (niveaux séparés par `__`, ex. `GEDEON_DATABASE__URL`).
//!
//! Les secrets peuvent être lus depuis un fichier (`*_file`), ce qui permet
//! d'utiliser les secrets Docker sans les exposer dans l'environnement.

use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use figment::Figment;
use figment::providers::{Env, Format, Toml};
use serde::Deserialize;

use crate::{Error, Result};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    #[serde(default)]
    pub storage: StorageConfig,
    #[serde(default)]
    pub log: LogConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerConfig {
    /// Adresse d'écoute de l'interface web et de l'API.
    pub bind: SocketAddr,
    /// Dossier contenant le frontend compilé. Absent : API seule.
    pub frontend_dir: Option<PathBuf>,
    /// Taille maximale d'une requête, en mégaoctets.
    pub max_request_mb: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: ([0, 0, 0, 0], 8080).into(),
            frontend_dir: None,
            max_request_mb: 200,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseConfig {
    /// URL de connexion PostgreSQL. Exclusif avec `url_file`.
    #[serde(default)]
    pub url: Option<String>,
    /// Fichier contenant l'URL de connexion (secret Docker).
    #[serde(default)]
    pub url_file: Option<PathBuf>,
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
}

fn default_max_connections() -> u32 {
    10
}

impl DatabaseConfig {
    /// Retourne l'URL de connexion, lue au besoin depuis `url_file`.
    pub fn resolve_url(&self) -> Result<String> {
        match (&self.url, &self.url_file) {
            (Some(_), Some(_)) => Err(Error::Config(
                "database.url et database.url_file sont exclusifs".into(),
            )),
            (Some(url), None) => Ok(url.clone()),
            (None, Some(path)) => Ok(std::fs::read_to_string(path)?.trim().to_owned()),
            (None, None) => Err(Error::Config(
                "database.url ou database.url_file est requis".into(),
            )),
        }
    }
}

// L'URL contient le mot de passe : elle ne doit jamais apparaître dans les journaux.
impl fmt::Debug for DatabaseConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("url", &self.url.as_ref().map(|_| "<masquée>"))
            .field("url_file", &self.url_file)
            .field("max_connections", &self.max_connections)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StorageConfig {
    /// Racine des données (documents, vignettes, file d'arrivée…).
    pub data_dir: PathBuf,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::from("/data"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LogConfig {
    pub format: LogFormat,
    /// Filtre au format `tracing` (ex. `info,gedeon=debug`).
    pub filter: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            format: LogFormat::Text,
            filter: "info".into(),
        }
    }
}

impl Config {
    /// Charge la configuration depuis `path` (facultatif) puis l'environnement.
    pub fn load(path: &Path) -> Result<Self> {
        Self::from_figment(Figment::new().merge(Toml::file(path)))
    }

    fn from_figment(figment: Figment) -> Result<Self> {
        let config: Config = figment
            .merge(Env::prefixed("GEDEON_").split("__"))
            .extract()?;
        config.database.resolve_url()?;
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(toml: &str) -> Result<Config> {
        Config::from_figment(Figment::new().merge(Toml::string(toml)))
    }

    #[test]
    fn valeurs_par_defaut() {
        let c = parse("[database]\nurl = \"postgres://u:p@h/db\"").unwrap();
        assert_eq!(c.server.bind.port(), 8080);
        assert_eq!(c.storage.data_dir, PathBuf::from("/data"));
        assert_eq!(c.log.format, LogFormat::Text);
    }

    #[test]
    fn url_de_base_requise() {
        assert!(parse("[database]").is_err());
    }

    #[test]
    fn url_et_fichier_exclusifs() {
        let r = parse("[database]\nurl = \"x\"\nurl_file = \"/tmp/x\"");
        assert!(r.is_err());
    }

    #[test]
    fn champ_inconnu_refuse() {
        assert!(parse("[database]\nurl = \"x\"\n[server]\nbnd = \"0.0.0.0:1\"").is_err());
    }

    #[test]
    fn le_mot_de_passe_n_apparait_pas_dans_debug() {
        let c = parse("[database]\nurl = \"postgres://u:secret@h/db\"").unwrap();
        assert!(!format!("{c:?}").contains("secret"));
    }
}
