//! Une seule opération coûteuse à la fois par compte et par nature (envoi
//! d'e-mail, appel à l'IA). Les limites de débit comptent les opérations
//! terminées, inscrites au journal d'audit : sans ce verrou, des requêtes
//! simultanées passeraient toutes le contrôle avant que la première ne soit
//! inscrite.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use gedeon_core::Error;
use uuid::Uuid;

#[derive(Clone, Default)]
pub struct Busy(Arc<Mutex<HashSet<(&'static str, Uuid)>>>);

/// Libère la place à la fin de l'opération, même en cas d'erreur ou d'abandon.
pub struct BusyGuard {
    set: Busy,
    key: (&'static str, Uuid),
}

impl Busy {
    /// Réserve la place `kind` du compte, ou refuse (429) si une opération
    /// de même nature est déjà en cours pour lui.
    pub fn acquire(&self, kind: &'static str, user: Uuid) -> Result<BusyGuard, Error> {
        let mut set = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !set.insert((kind, user)) {
            return Err(Error::RateLimited(
                "une opération de ce type est déjà en cours pour votre compte : attendez qu'elle se termine".into(),
            ));
        }
        Ok(BusyGuard {
            set: self.clone(),
            key: (kind, user),
        })
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        let mut set = self.set.0.lock().unwrap_or_else(|e| e.into_inner());
        set.remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_place_par_compte_et_par_nature() {
        let busy = Busy::default();
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let g = busy.acquire("email", a).unwrap();
        assert!(matches!(
            busy.acquire("email", a),
            Err(Error::RateLimited(_))
        ));
        let _other_user = busy.acquire("email", b).unwrap();
        let _other_kind = busy.acquire("ai", a).unwrap();
        drop(g);
        busy.acquire("email", a).unwrap();
    }
}
