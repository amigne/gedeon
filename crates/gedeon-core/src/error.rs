use thiserror::Error;

/// Erreurs du cœur de Gedeon.
#[derive(Debug, Error)]
pub enum Error {
    #[error("configuration invalide : {0}")]
    Config(String),

    #[error("erreur de base de données : {0}")]
    Database(#[from] sqlx::Error),

    #[error("erreur de migration de la base : {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),

    #[error("erreur d'entrée/sortie : {0}")]
    Io(#[from] std::io::Error),

    #[error("erreur cryptographique : {0}")]
    Crypto(String),

    /// Donnée fournie invalide ; le message est destiné à l'utilisateur.
    #[error("{0}")]
    Validation(String),

    #[error("introuvable")]
    NotFound,

    /// Conflit avec l'état existant (doublon…) ; message destiné à l'utilisateur.
    #[error("{0}")]
    Conflict(String),

    /// Échec d'un outil de traitement (OCR, rendu…).
    #[error("traitement : {0}")]
    Processing(String),

    /// Échec de l'envoi d'un e-mail (serveur SMTP) ; message destiné à l'utilisateur.
    #[error("envoi de l'e-mail impossible : {0}")]
    Mail(String),

    /// Échec de l'appel au fournisseur d'IA ; message destiné à l'utilisateur.
    #[error("service d'IA : {0}")]
    Ai(String),

    /// Trop de demandes ; message destiné à l'utilisateur.
    #[error("{0}")]
    RateLimited(String),

    #[error("tâche interrompue : {0}")]
    Task(#[from] tokio::task::JoinError),
}

impl From<figment::Error> for Error {
    fn from(e: figment::Error) -> Self {
        Error::Config(e.to_string())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
