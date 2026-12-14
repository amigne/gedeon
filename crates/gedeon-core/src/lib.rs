//! Cœur de Gedeon : configuration, accès à la base, règles métier.

pub mod accounts;
pub mod ai;
pub mod alerts;
pub mod archive;
pub mod audit;
pub mod backup;
pub mod catalog;
pub mod config;
pub mod crypto;
pub mod dates;
pub mod db;
pub mod deadlines;
pub mod documents;
pub mod error;
pub mod extract;
pub mod folders;
pub(crate) mod http;
pub mod jobs;
pub mod lock;
pub mod mail;
pub mod organize;
pub mod password;
pub mod processing;
pub mod qrbill;
pub mod quality;
pub mod rebuild;
pub mod restore;
pub mod saved;
pub mod semantic;
pub mod sessions;
pub mod sources;
pub mod storage;
pub mod suggest;
pub mod text;
pub mod totp;

pub use error::{Error, Result};
