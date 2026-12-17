//! Primitives cryptographiques : aléa, empreintes, chiffrement des secrets au repos.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chacha20poly1305::aead::{Aead, Key, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use sha2::{Digest, Sha256};
use uuid::Uuid;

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

/// Secret masqué dans un affichage `Debug` : seule sa présence apparaît. Sert aux
/// `Debug` écrits à la main des structures qui portent un mot de passe ou une clé,
/// pour qu'une trace (`?input`) ou une panique ne l'écrive pas dans les journaux.
pub struct Redacted<'a, T: ?Sized>(pub &'a T);

impl std::fmt::Debug for Redacted<'_, String> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<masqué>")
    }
}

impl<T> std::fmt::Debug for Redacted<'_, Option<T>> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Some(<masqué>)"
        } else {
            "None"
        })
    }
}

const NONCE_LEN: usize = 12;

/// Préfixe des chiffrés liés à leur emplacement (format 1). Les chiffrés antérieurs
/// (format 0 : nonce puis texte chiffré, sans donnée associée) n'en ont pas ; ils ne
/// sont plus lus que par le rechiffrement au démarrage ([`crate::db::reseal_secrets`]).
const FORMAT_V1: u8 = 1;

/// Emplacement d'un secret en base. Il sert de donnée associée (AAD) au chiffrement :
/// un chiffré recopié dans une autre ligne ou une autre colonne ne se déchiffre plus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// `users.totp_secret` : secret TOTP actif du compte.
    TotpSecret(Uuid),
    /// `users.totp_pending` : secret TOTP en attente de confirmation.
    TotpPending(Uuid),
    /// `sources.secret` : mot de passe IMAP d'une source.
    SourcePassword(Uuid),
    /// `smtp_settings.secret` : mot de passe SMTP (ligne unique).
    SmtpPassword,
    /// `ai_settings.secret` : clé d'API du fournisseur d'IA (ligne unique).
    AiApiKey,
}

impl Slot {
    /// Donnée associée : « gedeon:<table>:<colonne>[:<id>] ».
    fn aad(&self) -> String {
        match self {
            Self::TotpSecret(id) => format!("gedeon:users:totp_secret:{id}"),
            Self::TotpPending(id) => format!("gedeon:users:totp_pending:{id}"),
            Self::SourcePassword(id) => format!("gedeon:sources:secret:{id}"),
            Self::SmtpPassword => "gedeon:smtp_settings:secret".into(),
            Self::AiApiKey => "gedeon:ai_settings:secret".into(),
        }
    }
}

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

    /// Chiffre `plaintext` pour l'emplacement `slot`. Le résultat contient l'octet de
    /// format, le nonce puis le texte chiffré ; l'emplacement sert de donnée associée.
    pub fn seal(&self, plaintext: &[u8], slot: Slot) -> Result<Vec<u8>> {
        let nonce_bytes = random_bytes::<NONCE_LEN>();
        let aad = slot.aad();
        let ciphertext = self
            .cipher
            .encrypt(
                &Nonce::from(nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| Error::Crypto("échec du chiffrement".into()))?;
        let mut out = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
        out.push(FORMAT_V1);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Déchiffre un secret lu à l'emplacement `slot`. Refuse un chiffré produit pour
    /// un autre emplacement, ainsi que l'ancien format sans donnée associée.
    pub fn open(&self, sealed: &[u8], slot: Slot) -> Result<Vec<u8>> {
        let Some((&FORMAT_V1, rest)) = sealed.split_first() else {
            return Err(Error::Crypto("format de donnée chiffrée inconnu".into()));
        };
        let aad = slot.aad();
        self.decrypt(rest, aad.as_bytes())
    }

    /// Déchiffre un secret de l'ancien format (sans octet de format ni donnée associée).
    /// Réservé au rechiffrement au démarrage.
    pub(crate) fn open_legacy(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        self.decrypt(sealed, b"")
    }

    /// Ramène un secret au format courant : `None` s'il y est déjà, sinon le
    /// nouveau chiffré, lié à `slot`. Erreur si aucun des deux formats ne se déchiffre.
    pub(crate) fn reseal(&self, sealed: &[u8], slot: Slot) -> Result<Option<Vec<u8>>> {
        if self.open(sealed, slot).is_ok() {
            return Ok(None);
        }
        let plain = self.open_legacy(sealed)?;
        self.seal(&plain, slot).map(Some)
    }

    /// Chiffre à l'ancien format (sans octet de format ni donnée associée), tel
    /// qu'écrit par les versions antérieures : sert aux tests du rechiffrement.
    #[cfg(any(test, feature = "testing"))]
    pub fn seal_legacy(&self, plaintext: &[u8]) -> Vec<u8> {
        let nonce = random_bytes::<NONCE_LEN>();
        let mut out = nonce.to_vec();
        out.extend(
            self.cipher
                .encrypt(&Nonce::from(nonce), plaintext)
                .expect("chiffrement"),
        );
        out
    }

    fn decrypt(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        if sealed.len() < NONCE_LEN {
            return Err(Error::Crypto("donnée chiffrée tronquée".into()));
        }
        let (nonce_bytes, ciphertext) = sealed.split_at(NONCE_LEN);
        let nonce_arr: [u8; NONCE_LEN] = nonce_bytes.try_into().expect("longueur vérifiée");
        self.cipher
            .decrypt(
                &Nonce::from(nonce_arr),
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| {
                Error::Crypto(
                    "déchiffrement impossible (clé incorrecte ou secret déplacé ?)".into(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOT: Slot = Slot::SmtpPassword;

    #[test]
    fn chiffrement_aller_retour() {
        let b = SecretBox::from_base64(&SecretBox::generate_base64()).unwrap();
        let sealed = b.seal(b"secret", SLOT).unwrap();
        assert_eq!(sealed[0], FORMAT_V1);
        assert!(!sealed.windows(6).any(|w| w == b"secret"));
        assert_eq!(b.open(&sealed, SLOT).unwrap(), b"secret");
    }

    #[test]
    fn mauvaise_cle_refusee() {
        let a = SecretBox::from_bytes([1; 32]);
        let b = SecretBox::from_bytes([2; 32]);
        assert!(b.open(&a.seal(b"x", SLOT).unwrap(), SLOT).is_err());
    }

    #[test]
    fn alteration_detectee() {
        let a = SecretBox::from_bytes([1; 32]);
        let mut s = a.seal(b"x", SLOT).unwrap();
        *s.last_mut().unwrap() ^= 1;
        assert!(a.open(&s, SLOT).is_err());
    }

    #[test]
    fn chiffre_deplace_refuse() {
        let b = SecretBox::from_bytes([1; 32]);
        let (u1, u2) = (Uuid::now_v7(), Uuid::now_v7());
        let totp = b.seal(b"totp", Slot::TotpSecret(u1)).unwrap();
        assert_eq!(b.open(&totp, Slot::TotpSecret(u1)).unwrap(), b"totp");
        // Autre ligne, autre colonne, autre table : refusé.
        assert!(b.open(&totp, Slot::TotpSecret(u2)).is_err());
        assert!(b.open(&totp, Slot::TotpPending(u1)).is_err());
        assert!(b.open(&totp, Slot::SourcePassword(u1)).is_err());
        let key = b.seal(b"cle", Slot::AiApiKey).unwrap();
        assert!(b.open(&key, Slot::SmtpPassword).is_err());
    }

    #[test]
    fn ancien_format_rechiffre() {
        let b = SecretBox::from_bytes([3; 32]);
        let old = b.seal_legacy(b"ancien");
        // L'ancien format n'est plus accepté tel quel…
        assert!(b.open(&old, SLOT).is_err());
        // … mais il se rechiffre vers le format lié à l'emplacement.
        let new = b.reseal(&old, SLOT).unwrap().expect("rechiffré");
        assert_eq!(b.open(&new, SLOT).unwrap(), b"ancien");
        assert!(b.open(&new, Slot::AiApiKey).is_err());
        // Déjà au format courant : rien à faire.
        assert!(b.reseal(&new, SLOT).unwrap().is_none());
        // Un chiffré d'une autre clé n'est ni lu ni rechiffré.
        let other = SecretBox::from_bytes([4; 32]);
        assert!(other.reseal(&old, SLOT).is_err());
        // Un chiffré au nouveau format pour un autre emplacement n'est pas « rechiffré »
        // vers celui-ci.
        assert!(b.reseal(&new, Slot::AiApiKey).is_err());
    }

    #[test]
    fn debug_sans_secret() {
        use serde_json::{from_value, json};
        let ai: crate::ai::SettingsInput = from_value(json!({
            "enabled": true, "provider": "anthropic", "model": "m", "api_key": "sk-cle-secrete",
            "monthly_budget_cents": 100, "max_chars": 2000
        }))
        .unwrap();
        let smtp: crate::mail::SettingsInput = from_value(json!({
            "host": "smtp.example.org", "port": 465, "tls": "implicit",
            "from_address": "ged@example.org", "username": "ged", "password": "mdp-smtp-secret",
            "max_total_mb": 15
        }))
        .unwrap();
        let imap: crate::sources::SourceInput = from_value(json!({
            "kind": "imap", "name": "Courriel", "settings": {}, "password": "mdp-imap-secret"
        }))
        .unwrap();
        let user: crate::accounts::NewUser = from_value(json!({
            "username": "alice", "display_name": "Alice", "email": null, "role": "admin",
            "password": "mdp-compte-secret"
        }))
        .unwrap();
        let totp = crate::accounts::TotpSetup {
            uri: "otpauth://totp/x?secret=TOTPSECRET".into(),
            secret: "TOTPSECRET".into(),
        };
        for (debug, secret, visible) in [
            (format!("{ai:?}"), "sk-cle-secrete", "Anthropic"),
            (format!("{smtp:?}"), "mdp-smtp-secret", "smtp.example.org"),
            (format!("{imap:?}"), "mdp-imap-secret", "Courriel"),
            (format!("{user:?}"), "mdp-compte-secret", "alice"),
            (format!("{totp:?}"), "TOTPSECRET", "TotpSetup"),
        ] {
            assert!(!debug.contains(secret), "{debug}");
            assert!(debug.contains(visible), "{debug}");
            assert!(debug.contains("<masqué>"), "{debug}");
        }
        let none: Option<String> = None;
        assert_eq!(format!("{:?}", Redacted(&none)), "None");
    }

    #[test]
    fn jetons_uniques() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 43);
    }
}
