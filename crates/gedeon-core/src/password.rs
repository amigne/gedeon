//! Hachage et politique des mots de passe (Argon2id).

use std::sync::LazyLock;

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};

use crate::{Error, Result};

pub const MIN_LEN: usize = 12;
pub const MAX_LEN: usize = 256;

/// Paramètres recommandés par l'OWASP pour Argon2id (19 Mio, 2 passes).
fn hasher() -> Argon2<'static> {
    let params = Params::new(19 * 1024, 2, 1, None).expect("paramètres Argon2 valides");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hache un mot de passe. Coûteux en CPU : à appeler hors de la boucle asynchrone.
pub fn hash(password: &str) -> Result<String> {
    hasher()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| Error::Crypto(format!("hachage du mot de passe : {e}")))
}

/// Vérifie un mot de passe contre son empreinte.
pub fn verify(password: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => hasher()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// Empreinte factice, vérifiée quand le compte n'existe pas, pour que la durée
/// de la réponse ne révèle pas l'existence d'un identifiant.
static DUMMY_HASH: LazyLock<String> =
    LazyLock::new(|| hash("gedeon-mot-de-passe-factice").expect("hachage factice"));

pub fn verify_dummy(password: &str) {
    let _ = verify(password, &DUMMY_HASH);
}

/// Vérifie la politique : longueur et différence avec l'identifiant.
pub fn validate(password: &str, username: &str) -> Result<()> {
    let len = password.chars().count();
    if len < MIN_LEN {
        return Err(Error::Validation(format!(
            "le mot de passe doit contenir au moins {MIN_LEN} caractères"
        )));
    }
    if len > MAX_LEN {
        return Err(Error::Validation(format!(
            "le mot de passe ne doit pas dépasser {MAX_LEN} caractères"
        )));
    }
    if password.to_lowercase().contains(&username.to_lowercase()) {
        return Err(Error::Validation(
            "le mot de passe ne doit pas contenir l'identifiant".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hachage_et_verification() {
        let h = hash("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify("correct horse battery", &h));
        assert!(!verify("mauvais mot de passe", &h));
        assert!(!verify("x", "pas une empreinte"));
    }

    #[test]
    fn politique() {
        assert!(validate("court", "alice").is_err());
        assert!(validate("alice-est-la-2024", "alice").is_err());
        assert!(validate("une phrase de passe correcte", "alice").is_ok());
    }
}
