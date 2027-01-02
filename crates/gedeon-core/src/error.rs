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
    /// The document no longer has the values shown to the user (issue #338).
    #[error("{0}")]
    Changed(String),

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

impl Error {
    /// Panne générale (base injoignable, disque plein), qui toucherait aussi les éléments
    /// suivants ; sinon, l'erreur est propre à l'élément traité (donnée refusée par la
    /// base, fichier illisible…).
    pub fn is_infrastructure(&self) -> bool {
        use std::io::ErrorKind;
        match self {
            // 22 : donnée invalide, 23 : contrainte, 54 : limite dépassée par la donnée.
            Error::Database(sqlx::Error::Database(e)) => !e
                .code()
                .is_some_and(|c| ["22", "23", "54"].iter().any(|p| c.starts_with(p))),
            Error::Database(
                sqlx::Error::Encode(_)
                | sqlx::Error::Decode(_)
                | sqlx::Error::ColumnDecode { .. }
                | sqlx::Error::RowNotFound,
            ) => false,
            Error::Database(_) | Error::Migration(_) => true,
            Error::Io(e) => matches!(
                e.kind(),
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::ReadOnlyFilesystem
            ),
            _ => false,
        }
    }
}

impl From<figment::Error> for Error {
    fn from(e: figment::Error) -> Self {
        Error::Config(e.to_string())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
