//! Client HTTPS sortant (téléchargement du modèle d'embeddings, fournisseur d'IA) :
//! rustls avec ring et les racines de confiance de Mozilla (webpki-roots), sans
//! dépendre des certificats du système.

use std::sync::Arc;
use std::time::Duration;

use crate::{Error, Result};

/// Redirections suivies par un client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Redirects {
    /// Aucune : le client envoie une clé d'API (`x-api-key`), que reqwest ne retire
    /// pas lors d'un changement d'hôte.
    None,
    /// Dix au plus, vers des adresses HTTPS seulement (téléchargement public).
    HttpsOnly,
}

/// Client HTTPS. `read` : délai maximal entre deux lectures ; `total` : délai
/// maximal d'une requête complète.
pub(crate) fn client(
    read: Duration,
    total: Option<Duration>,
    redirects: Redirects,
) -> Result<reqwest::Client> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Processing(format!("TLS : {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut b = reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(read)
        .user_agent(concat!("gedeon/", env!("CARGO_PKG_VERSION")))
        .redirect(match redirects {
            Redirects::None => reqwest::redirect::Policy::none(),
            Redirects::HttpsOnly => reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("trop de redirections")
                } else if attempt.url().scheme() != "https" {
                    attempt.error("redirection hors HTTPS refusée")
                } else {
                    attempt.follow()
                }
            }),
        });
    if let Some(t) = total {
        b = b.timeout(t);
    }
    b.build()
        .map_err(|e| Error::Processing(format!("client HTTP : {e}")))
}
