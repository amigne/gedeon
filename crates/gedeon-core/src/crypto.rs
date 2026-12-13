//! Primitives cryptographiques : aléa, empreintes, chiffrement des secrets au repos.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chacha20poly1305::aead::{Aead, Key, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use sha2::{Digest, Sha256};

use crate::{Error, Result};

/// Octets aléatoires issus d'un générateur cryptographiquement sûr.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    rand::fill(&mut buf);
    buf
}

/// Jeton aléatoire de 256 bits, encodé en base64 URL (sans remplissage).
pub fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Comparaison en temps constant.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

const NONCE_LEN: usize = 12;

/// Clé maîtresse servant à chiffrer les secrets stockés en base
/// (secrets TOTP, identifiants de messagerie…).
#[derive(Clone)]
pub struct SecretBox {
    cipher: ChaCha20Poly1305,
}

impl SecretBox {
    /// Construit la clé depuis sa représentation base64 (32 octets).
    pub fn from_base64(encoded: &str) -> Result<Self> {
        let bytes = STANDARD
            .decode(encoded.trim())
            .map_err(|_| Error::Config("clé maîtresse : base64 invalide".into()))?;
        let key: [u8; 32] = bytes
            .try_into()
            .map_err(|_| Error::Config("clé maîtresse : 32 octets attendus".into()))?;
        Ok(Self::from_bytes(key))
    }

    pub fn from_bytes(key: [u8; 32]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new(&Key::<ChaCha20Poly1305>::from(key)),
        }
    }

    /// Génère une nouvelle clé, encodée en base64.
    pub fn generate_base64() -> String {
        STANDARD.encode(random_bytes::<32>())
    }

    /// Chiffre `plaintext` ; le résultat contient le nonce suivi du texte chiffré.
    pub fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let nonce_bytes = random_bytes::<NONCE_LEN>();
        let nonce = Nonce::from(nonce_bytes);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, plaintext)
            .map_err(|_| Error::Crypto("échec du chiffrement".into()))?;
        let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        if sealed.len() < NONCE_LEN {
            return Err(Error::Crypto("donnée chiffrée tronquée".into()));
        }
        let (nonce_bytes, ciphertext) = sealed.split_at(NONCE_LEN);
        let nonce_arr: [u8; NONCE_LEN] = nonce_bytes.try_into().expect("longueur vérifiée");
        self.cipher
            .decrypt(&Nonce::from(nonce_arr), ciphertext)
            .map_err(|_| Error::Crypto("déchiffrement impossible (clé incorrecte ?)".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chiffrement_aller_retour() {
        let b = SecretBox::from_base64(&SecretBox::generate_base64()).unwrap();
        let sealed = b.seal(b"secret").unwrap();
        assert_ne!(&sealed[NONCE_LEN..], b"secret");
        assert_eq!(b.open(&sealed).unwrap(), b"secret");
    }

    #[test]
    fn mauvaise_cle_refusee() {
        let a = SecretBox::from_bytes([1; 32]);
        let b = SecretBox::from_bytes([2; 32]);
        assert!(b.open(&a.seal(b"x").unwrap()).is_err());
    }

    #[test]
    fn alteration_detectee() {
        let a = SecretBox::from_bytes([1; 32]);
        let mut s = a.seal(b"x").unwrap();
        *s.last_mut().unwrap() ^= 1;
        assert!(a.open(&s).is_err());
    }

    #[test]
    fn jetons_uniques() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 43);
    }
}
