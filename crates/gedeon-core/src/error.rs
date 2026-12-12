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
}

impl From<figment::Error> for Error {
    fn from(e: figment::Error) -> Self {
        Error::Config(e.to_string())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
