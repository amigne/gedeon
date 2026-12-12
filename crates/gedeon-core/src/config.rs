//! Configuration : fichier TOML, surchargé par les variables d'environnement
//! préfixées `GEDEON_` (niveaux séparés par `__`, ex. `GEDEON_DATABASE__URL`).
//!
//! Les secrets peuvent être lus depuis un fichier (`*_file`), ce qui permet
//! d'utiliser les secrets Docker sans les exposer dans l'environnement.
//!
//! `GEDEON_CONFIG` (chemin du fichier) n'est pas une clé de configuration.

use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use figment::Figment;
use figment::providers::{Env, Format, Toml};
use serde::Deserialize;

use crate::crypto::SecretBox;
use crate::sessions::SessionPolicy;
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
    pub security: SecurityConfig,
    #[serde(default)]
    pub session: SessionConfig,
    #[serde(default)]
    pub processing: ProcessingConfig,
    #[serde(default)]
    pub sources: SourcesConfig,
}

/// Sources automatiques (dossiers surveillés, boîtes IMAP).
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourcesConfig {
    /// Seuls les sous-dossiers de cette racine peuvent être surveillés.
    pub watch_root: PathBuf,
    /// Autorité de certification supplémentaire (PEM) pour les serveurs IMAP
    /// à certificat interne. Les autorités publiques sont toujours reconnues.
    pub imap_ca_file: Option<PathBuf>,
}

impl Default for SourcesConfig {
    fn default() -> Self {
        Self {
            watch_root: PathBuf::from("/inbox"),
            imap_ca_file: None,
        }
    }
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
    /// Nom de l'instance, affiché dans les applications d'authentification.
    pub instance_name: String,
    /// Faire confiance à l'en-tête `X-Forwarded-For` (uniquement derrière un
    /// reverse proxy de confiance) pour connaître l'adresse du client.
    pub trust_forwarded_for: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: ([0, 0, 0, 0], 8080).into(),
            frontend_dir: None,
            max_request_mb: 200,
            instance_name: "Gedeon".into(),
            trust_forwarded_for: false,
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

/// Clé maîtresse (32 octets en base64) chiffrant les secrets stockés en base.
/// Sa perte rend ces secrets illisibles (2FA à réactiver, identifiants à ressaisir).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecurityConfig {
    #[serde(default)]
    pub secret_key: Option<String>,
    #[serde(default)]
    pub secret_key_file: Option<PathBuf>,
}

impl SecurityConfig {
    pub fn secret_box(&self) -> Result<SecretBox> {
        let encoded = match (&self.secret_key, &self.secret_key_file) {
            (Some(_), Some(_)) => {
                return Err(Error::Config(
                    "security.secret_key et security.secret_key_file sont exclusifs".into(),
                ));
            }
            (Some(k), None) => k.clone(),
            (None, Some(path)) => std::fs::read_to_string(path)?,
            (None, None) => {
                return Err(Error::Config(
                    "security.secret_key ou security.secret_key_file est requis".into(),
                ));
            }
        };
        SecretBox::from_base64(&encoded)
    }
}

impl fmt::Debug for SecurityConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecurityConfig")
            .field("secret_key", &self.secret_key.as_ref().map(|_| "<masquée>"))
            .field("secret_key_file", &self.secret_key_file)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SessionConfig {
    /// Inactivité (heures) au-delà de laquelle il faut se reconnecter.
    pub idle_hours: i64,
    /// Durée maximale d'une session (jours).
    pub max_days: i64,
    /// Cookie réservé à HTTPS. À désactiver uniquement en développement.
    pub cookie_secure: bool,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            idle_hours: 168,
            max_days: 30,
            cookie_secure: true,
        }
    }
}

impl SessionConfig {
    pub fn policy(&self) -> SessionPolicy {
        SessionPolicy {
            idle: chrono::Duration::hours(self.idle_hours.max(1)),
            absolute: chrono::Duration::days(self.max_days.max(1)),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StorageConfig {
    /// Racine des données (documents, vignettes, file d'arrivée…).
    pub data_dir: PathBuf,
    /// Délai (jours) avant la suppression définitive des documents mis à la corbeille.
    pub trash_days: i64,
    /// Taille maximale d'un fichier déposé (Mo).
    pub max_file_mb: u64,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::from("/data"),
            trash_days: 30,
            max_file_mb: 100,
        }
    }
}

/// Traitement des documents par le worker (OCR, vignettes, extraction).
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProcessingConfig {
    /// Langues Tesseract, séparées par « + » (ex. « fra+eng », « fra+deu+eng »).
    pub ocr_languages: String,
    /// Durée maximale d'un outil externe sur un fichier (secondes).
    pub timeout_secs: u64,
    /// En dessous de ce nombre de caractères par page, un PDF est considéré comme
    /// une image et passe par l'OCR.
    pub min_chars_per_page: usize,
}

impl Default for ProcessingConfig {
    fn default() -> Self {
        Self {
            ocr_languages: "fra+eng".into(),
            timeout_secs: 900,
            min_chars_per_page: 50,
        }
    }
}

impl ProcessingConfig {
    /// Langues validées (lettres, chiffres, « _ » et « + » uniquement) : la valeur
    /// est passée en argument à des programmes externes.
    pub fn languages(&self) -> crate::Result<&str> {
        let l = self.ocr_languages.trim();
        let ok = !l.is_empty()
            && l.split('+').all(|p| {
                !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            });
        if ok {
            Ok(l)
        } else {
            Err(crate::Error::Validation(format!(
                "processing.ocr_languages invalide : « {l} »"
            )))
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
            .merge(Env::prefixed("GEDEON_").ignore(&["CONFIG"]).split("__"))
            .extract()?;
        config.database.resolve_url()?;
        config.security.secret_box()?;
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "[security]\nsecret_key = \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\n";

    fn parse(toml: &str) -> Result<Config> {
        Config::from_figment(Figment::new().merge(Toml::string(&format!("{KEY}{toml}"))))
    }

    #[test]
    fn cle_maitresse_requise() {
        let r = Config::from_figment(Figment::new().merge(Toml::string("[database]\nurl = \"x\"")));
        assert!(r.is_err());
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
        let c = parse("[database]\nurl = \"postgres://u:Mdp-Tres-Prive@h/db\"").unwrap();
        assert!(!format!("{c:?}").contains("Mdp-Tres-Prive"));
    }
}
