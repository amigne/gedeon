//! Cœur de Gedeon : configuration, accès à la base, règles métier.

pub mod accounts;
pub mod audit;
pub mod config;
pub mod crypto;
pub mod db;
pub mod error;
pub mod password;
pub mod sessions;
pub mod totp;

pub use error::{Error, Result};
