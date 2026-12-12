//! Cœur de Gedeon : configuration, accès à la base, règles métier.

pub mod config;
pub mod db;
pub mod error;

pub use error::{Error, Result};
