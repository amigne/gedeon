//! Double authentification par code temporaire (TOTP, RFC 6238).

use totp_rs::{Algorithm, Secret, TOTP};

use crate::crypto::constant_time_eq;
use crate::{Error, Result};

const STEP: u64 = 30;
const DIGITS: usize = 6;

/// Nouveau secret aléatoire (160 bits).
pub fn generate_secret() -> Vec<u8> {
    crate::crypto::random_bytes::<20>().to_vec()
}

fn build(secret: &[u8], issuer: &str, account: &str) -> Result<TOTP> {
    TOTP::new(
        Algorithm::SHA1,
        DIGITS,
        1,
        STEP,
        secret.to_vec(),
        Some(issuer.to_owned()),
        account.to_owned(),
    )
    .map_err(|e| Error::Crypto(format!("TOTP : {e}")))
}

/// URI `otpauth://` à scanner dans une application d'authentification.
pub fn provisioning_uri(secret: &[u8], issuer: &str, account: &str) -> Result<String> {
    Ok(build(secret, issuer, account)?.get_url())
}

/// Secret encodé en base32, pour une saisie manuelle.
pub fn secret_base32(secret: &[u8]) -> String {
    Secret::Raw(secret.to_vec()).to_encoded().to_string()
}

/// Vérifie `code` à l'instant `now` (secondes Unix), avec une tolérance d'un pas.
/// Retourne le pas accepté, qui doit être strictement supérieur à `last_step`
/// pour empêcher la réutilisation d'un code déjà utilisé.
pub fn verify(secret: &[u8], code: &str, now: u64, last_step: Option<i64>) -> Option<i64> {
    let code = code.trim().replace(' ', "");
    if code.len() != DIGITS || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let totp = build(secret, "gedeon", "verification").ok()?;
    let current = now / STEP;
    for step in [current.saturating_sub(1), current, current + 1] {
        let expected = totp.generate(step * STEP);
        let step = i64::try_from(step).ok()?;
        if constant_time_eq(expected.as_bytes(), code.as_bytes())
            && last_step.is_none_or(|last| step > last)
        {
            return Some(step);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_valide_puis_rejeu_refuse() {
        let secret = generate_secret();
        let now = 1_800_000_000;
        let code = build(&secret, "g", "a").unwrap().generate(now);
        let step = verify(&secret, &code, now, None).expect("code accepté");
        assert_eq!(verify(&secret, &code, now, Some(step)), None);
    }

    #[test]
    fn tolerance_d_un_pas_seulement() {
        let secret = generate_secret();
        let now = 1_800_000_000;
        let totp = build(&secret, "g", "a").unwrap();
        assert!(verify(&secret, &totp.generate(now - 30), now, None).is_some());
        assert!(verify(&secret, &totp.generate(now - 90), now, None).is_none());
    }

    #[test]
    fn format_invalide() {
        assert!(verify(&generate_secret(), "abc", 0, None).is_none());
    }

    #[test]
    fn uri_de_provisionnement() {
        let uri = provisioning_uri(&generate_secret(), "Gedeon", "alice").unwrap();
        assert!(uri.starts_with("otpauth://totp/Gedeon:alice?"));
    }
}
