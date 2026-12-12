//! Cœur de Gedeon : configuration, accès à la base, règles métier.

pub mod accounts;
pub mod audit;
pub mod catalog;
pub mod config;
pub mod crypto;
pub mod db;
pub mod documents;
pub mod error;
pub mod folders;
pub mod password;
pub mod sessions;
pub mod storage;
pub mod totp;

pub use error::{Error, Result};
