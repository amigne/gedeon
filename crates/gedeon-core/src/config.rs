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
    #[serde(default)]
    pub backup: BackupConfig,
    #[serde(default)]
    pub smtp: SmtpConfig,
    #[serde(default)]
    pub semantic: SemanticConfig,
    #[serde(default)]
    pub ai: AiConfig,
}

/// Classification assistée par IA (F-60). L'activation, le fournisseur, le modèle,
/// la clé et les plafonds se règlent dans **Paramètres** (administrateurs) ; ce
/// fichier ne fixe que le raccordement réseau.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiConfig {
    /// Adresse de l'API Anthropic (relais d'entreprise possible). HTTPS obligatoire,
    /// sauf vers la machine locale (essais).
    pub anthropic_url: String,
    /// Délai maximal d'une requête, en secondes.
    pub timeout_secs: u64,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            anthropic_url: "https://api.anthropic.com".into(),
            timeout_secs: 120,
        }
    }
}

/// Adresse acceptée pour un service externe : HTTPS, ou HTTP vers la machine locale
/// seulement (relais, miroir ou tests). L'adresse est analysée, pas comparée par
/// préfixe : `http://localhost:@hote.example/` désigne `hote.example`. Aucune partie
/// « utilisateur:mot de passe » n'est admise (elle finirait dans les journaux).
fn allowed_url(u: &str) -> bool {
    if u.chars().any(char::is_whitespace) {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(u) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() || url.host_str().is_none() {
        return false;
    }
    match url.scheme() {
        "https" => true,
        "http" => matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    }
}

impl AiConfig {
    pub fn validate(&self) -> Result<()> {
        if !allowed_url(&self.anthropic_url) {
            return Err(Error::Config(
                "ai.anthropic_url : adresse https:// (http:// seulement vers la machine locale)"
                    .into(),
            ));
        }
        if !(10..=600).contains(&self.timeout_secs) {
            return Err(Error::Config("ai.timeout_secs : de 10 à 600".into()));
        }
        Ok(())
    }
}

/// Recherche par le sens (F-34, F-61) : modèle d'embeddings local.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SemanticConfig {
    /// Désactivée par défaut : le modèle (≈ 250 Mo) n'est téléchargé qu'une fois activée.
    pub enabled: bool,
    /// Dossier du modèle. Par défaut : `models/` sous le dossier des données.
    pub model_dir: Option<PathBuf>,
    /// Adresse de téléchargement des fichiers du modèle (miroir possible). Les fichiers
    /// sont toujours vérifiés par leur empreinte SHA-256, quelle que soit leur origine.
    pub download_url: String,
    /// Fils de calcul du worker (2 sur la VM cible). Le calcul tourne en basse priorité.
    pub threads: usize,
    /// Fils de calcul du serveur web pour encoder les questions.
    pub server_threads: usize,
    /// Le serveur web libère le modèle après ce nombre de minutes sans recherche.
    pub idle_minutes: u64,
    /// Taille d'un morceau de texte, en tokens.
    pub chunk_tokens: usize,
    /// Nombre maximal de morceaux par document (au-delà, la fin n'est pas vectorisée).
    pub max_chunks: usize,
    /// Similarité cosinus minimale d'un document trouvé seulement par le sens.
    pub min_similarity: f32,
}

impl Default for SemanticConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model_dir: None,
            download_url: crate::semantic::model::DEFAULT_URL.into(),
            threads: 2,
            server_threads: 1,
            idle_minutes: 10,
            chunk_tokens: 512,
            max_chunks: 16,
            min_similarity: 0.45,
        }
    }
}

impl SemanticConfig {
    pub fn model_dir(&self, storage: &StorageConfig) -> PathBuf {
        self.model_dir
            .clone()
            .unwrap_or_else(|| storage.data_dir.join("models"))
    }

    pub fn validate(&self) -> Result<()> {
        if !(1..=16).contains(&self.threads) || !(1..=16).contains(&self.server_threads) {
            return Err(Error::Config("semantic.threads : de 1 à 16".into()));
        }
        if !(64..=8192).contains(&self.chunk_tokens) {
            return Err(Error::Config("semantic.chunk_tokens : de 64 à 8192".into()));
        }
        if !(1..=1000).contains(&self.max_chunks) {
            return Err(Error::Config("semantic.max_chunks : de 1 à 1000".into()));
        }
        if !(-1.0..=1.0).contains(&self.min_similarity) {
            return Err(Error::Config("semantic.min_similarity : de -1 à 1".into()));
        }
        if !allowed_url(&self.download_url) {
            return Err(Error::Config(
                "semantic.download_url : adresse https:// (http:// seulement vers la machine locale)"
                    .into(),
            ));
        }
        Ok(())
    }
}

/// Envoi d'e-mails : les réglages du serveur sont saisis dans l'interface
/// (Paramètres) ; seul le certificat d'une autorité interne se configure ici.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SmtpConfig {
    /// Autorité de certification supplémentaire (PEM) pour un serveur SMTP à
    /// certificat interne. Les autorités publiques sont toujours reconnues.
    pub ca_file: Option<PathBuf>,
}

/// Sauvegardes : archives `tar.zst` chiffrées avec age (clé publique uniquement).
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupConfig {
    /// Dossier où sont déposées les archives.
    pub dir: PathBuf,
    /// Clés publiques age (`age1…`) des destinataires. Sans clé, pas de sauvegarde.
    /// Accepte une liste ou une chaîne séparée par des virgules (variable d'environnement).
    #[serde(deserialize_with = "string_or_list")]
    pub recipients: Vec<String>,
    /// Heure de la sauvegarde quotidienne (« HH:MM », heure locale du conteneur,
    /// variable TZ). Vide : pas de sauvegarde planifiée.
    pub time: String,
    /// Rétention : nombre de sauvegardes quotidiennes, hebdomadaires et mensuelles gardées.
    pub keep_daily: u32,
    pub keep_weekly: u32,
    pub keep_monthly: u32,
}

fn string_or_list<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    let list = match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => s.split(',').map(str::to_owned).collect(),
        OneOrMany::Many(v) => v,
    };
    Ok(list
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect())
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            dir: PathBuf::from("/backups"),
            recipients: Vec::new(),
            time: "03:00".into(),
            keep_daily: 7,
            keep_weekly: 4,
            keep_monthly: 12,
        }
    }
}

impl BackupConfig {
    /// Heure planifiée, si une sauvegarde quotidienne est configurée.
    pub fn schedule(&self) -> Result<Option<chrono::NaiveTime>> {
        let t = self.time.trim();
        if t.is_empty() || self.recipients.is_empty() {
            return Ok(None);
        }
        chrono::NaiveTime::parse_from_str(t, "%H:%M")
            .map(Some)
            .map_err(|_| Error::Config(format!("backup.time invalide : « {t} » (HH:MM attendu)")))
    }

    fn validate(&self) -> Result<()> {
        self.schedule()?;
        if self.keep_daily == 0 {
            return Err(Error::Config(
                "backup.keep_daily doit valoir au moins 1".into(),
            ));
        }
        let mut kinds = std::collections::BTreeSet::new();
        for r in &self.recipients {
            let (_, pq) = parse_age_recipient(r).ok_or_else(|| {
                Error::Config(format!(
                    "backup.recipients : « {} » n'est pas une clé publique age (age1pq1… ou age1…)",
                    r.trim()
                ))
            })?;
            kinds.insert(pq);
        }
        if kinds.len() > 1 {
            return Err(Error::Config(
                "backup.recipients : les clés post-quantiques (age1pq1…) et classiques (age1…) \
                 ne peuvent pas être mélangées"
                    .into(),
            ));
        }
        Ok(())
    }
}

/// Clé publique age d'un destinataire des sauvegardes : post-quantique
/// (`age1pq1…`, recommandée, `age-keygen -pq`) ou classique X25519 (`age1…`).
/// Le booléen indique une clé post-quantique.
pub fn parse_age_recipient(s: &str) -> Option<(Box<dyn age::Recipient + Send>, bool)> {
    let s = s.trim();
    if let Ok(r) = s.parse::<age::pq::Recipient>() {
        return Some((Box::new(r), true));
    }
    // Clés classiques : toujours acceptées pour les installations existantes.
    #[allow(deprecated)]
    let classic = s.parse::<age::x25519::Recipient>();
    classic
        .ok()
        .map(|r| (Box::new(r) as Box<dyn age::Recipient + Send>, false))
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
    /// Boîtes IMAP : n'importer que les messages dont l'expéditeur est authentifié par
    /// le serveur de réception (`dmarc=pass` pour le domaine du `From`, ou `spf=pass` /
    /// `dkim=pass` alignés sur ce domaine). `false` : seuls les échecs explicites sont
    /// refusés, la liste des expéditeurs autorisés reste alors la seule barrière contre
    /// un `From` falsifié (issue #61).
    pub require_authenticated_sender: bool,
}

impl Default for SourcesConfig {
    fn default() -> Self {
        Self {
            watch_root: PathBuf::from("/inbox"),
            imap_ca_file: None,
            require_authenticated_sender: true,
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
        SecretBox::from_base64(&self.secret_key_text()?)
    }

    /// Clé maîtresse encodée (base64), telle que configurée.
    pub fn secret_key_text(&self) -> Result<String> {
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
        Ok(encoded.trim().to_owned())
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
            ocr_languages: "fra+deu+eng".into(),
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
        config.backup.validate()?;
        config.semantic.validate()?;
        config.ai.validate()?;
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresses_des_services_externes() {
        for ok in [
            "https://api.anthropic.com",
            "https://relais.example/v1",
            "http://127.0.0.1:8080",
            "http://localhost:9000/",
            "http://[::1]:8080",
        ] {
            assert!(allowed_url(ok), "{ok}");
        }
        for ko in [
            // Partie « utilisateur » : l'hôte réel est ailleurs.
            "http://localhost:@relais.example/",
            "http://127.0.0.1:1@hote.example/",
            "https://utilisateur:secret@miroir.example/",
            "http://relais.example/",
            "ftp://127.0.0.1/",
            "https://exemple .ch",
            "pas une adresse",
        ] {
            assert!(!allowed_url(ko), "{ko}");
        }
    }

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
    fn cles_age_classiques_et_post_quantiques() {
        let pq = age::pq::Identity::generate().to_public().to_string();
        #[allow(deprecated)]
        let classic = {
            let id = age::x25519::Identity::generate();
            id.to_public().to_string()
        };
        assert_eq!(parse_age_recipient(&pq).map(|r| r.1), Some(true));
        assert_eq!(
            parse_age_recipient(&format!(" {classic} ")).map(|r| r.1),
            Some(false)
        );
        assert!(parse_age_recipient("age1pasunecle").is_none());
        let cfg = |r: Vec<String>| BackupConfig {
            recipients: r,
            ..Default::default()
        };
        assert!(cfg(vec![pq.clone()]).validate().is_ok());
        assert!(cfg(vec![classic.clone()]).validate().is_ok());
        assert!(cfg(vec![pq, classic]).validate().is_err(), "mélange refusé");
    }

    #[test]
    #[allow(deprecated)] // clés X25519 : toujours acceptées
    fn sauvegarde() {
        let base = "[database]\nurl = \"postgres://u:p@h/db\"\n[backup]\n";
        let c = parse(base).unwrap();
        assert!(c.backup.recipients.is_empty());
        assert_eq!(c.backup.schedule().unwrap(), None);
        let k1 = age::x25519::Identity::generate().to_public().to_string();
        let k2 = age::x25519::Identity::generate().to_public().to_string();
        let c = parse(&format!(
            "{base}recipients = \"{k1}, {k2}\"\ntime = \"02:30\""
        ))
        .unwrap();
        assert_eq!(c.backup.recipients, [k1.clone(), k2]);
        assert_eq!(
            c.backup.schedule().unwrap(),
            chrono::NaiveTime::from_hms_opt(2, 30, 0)
        );
        assert!(parse(&format!("{base}recipients = [\"{k1}\"]\ntime = \"25:00\"")).is_err());
        assert!(parse(&format!("{base}recipients = [\"pas-une-cle\"]")).is_err());
        assert!(parse(&format!("{base}recipients = [\"{k1}\"]\nkeep_daily = 0")).is_err());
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
