//! Authentification des requêtes : cookie de session, protection CSRF,
//! adresse du client et limitation des tentatives de connexion.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, header};
use gedeon_core::accounts::User;
use gedeon_core::audit::Actor;
use gedeon_core::crypto::constant_time_eq;
use gedeon_core::sessions::{self, Session};

use crate::app::AppState;
use crate::error::ApiError;

pub const CSRF_HEADER: &str = "x-csrf-token";

/// Nom du cookie. Le préfixe `__Host-` (exigeant HTTPS, `Path=/` et aucun
/// domaine) empêche un sous-domaine de l'écraser.
pub fn cookie_name(secure: bool) -> &'static str {
    if secure {
        "__Host-gedeon_session"
    } else {
        "gedeon_session"
    }
}

pub fn session_cookie(secure: bool, token: &str, max_age_secs: i64) -> HeaderValue {
    let mut c = format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_secs}",
        cookie_name(secure)
    );
    if secure {
        c.push_str("; Secure");
    }
    HeaderValue::from_str(&c).expect("cookie valide")
}

pub fn clear_cookie(secure: bool) -> HeaderValue {
    session_cookie(secure, "", 0)
}

fn read_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

/// Adresse et navigateur du client.
#[derive(Debug, Clone, Default)]
pub struct ClientInfo {
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl FromRequestParts<AppState> for ClientInfo {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip());
        // Derrière un reverse proxy de confiance, l'adresse réelle est la
        // dernière ajoutée à X-Forwarded-For (celle vue par le proxy).
        let forwarded = state
            .trust_forwarded_for
            .then(|| parts.headers.get("x-forwarded-for"))
            .flatten()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|ip| ip.trim().parse().ok());
        Ok(Self {
            ip: forwarded.or(peer),
            user_agent: parts
                .headers
                .get(header::USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned),
        })
    }
}

/// Requête authentifiée. Pour les méthodes modifiant l'état, le jeton CSRF de
/// la session doit être présent dans l'en-tête `X-CSRF-Token`.
pub struct Auth {
    pub user: User,
    pub session: Session,
    pub client: ClientInfo,
}

impl Auth {
    pub fn require_admin(&self) -> Result<(), ApiError> {
        if self.user.role.is_admin() {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }

    pub fn require_writer(&self) -> Result<(), ApiError> {
        if self.user.role.can_write() {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }

    pub fn actor(&self) -> Actor {
        Actor {
            user_id: Some(self.user.id),
            username: Some(self.user.username.clone()),
            ip: self.client.ip,
        }
    }
}

impl FromRequestParts<AppState> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Ok(client) = ClientInfo::from_request_parts(parts, state).await;
        let token = read_cookie(&parts.headers, cookie_name(state.cookie_secure))
            .ok_or_else(ApiError::unauthorized)?;
        let (session, user) = sessions::resolve(&state.pool, token, state.session_policy)
            .await?
            .ok_or_else(ApiError::unauthorized)?;

        let safe = matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        if !safe {
            let sent = parts
                .headers
                .get(CSRF_HEADER)
                .map(HeaderValue::as_bytes)
                .unwrap_or_default();
            if !constant_time_eq(sent, session.csrf_token.as_bytes()) {
                return Err(ApiError::new(
                    axum::http::StatusCode::FORBIDDEN,
                    "csrf",
                    "jeton CSRF manquant ou invalide",
                ));
            }
        }
        Ok(Self {
            user,
            session,
            client,
        })
    }
}

/// Requête authentifiée d'un éditeur ou d'un administrateur. Le rôle est vérifié
/// avant la lecture du corps de la requête.
pub struct Writer(pub Auth);

impl FromRequestParts<AppState> for Writer {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = Auth::from_request_parts(parts, state).await?;
        auth.require_writer()?;
        Ok(Self(auth))
    }
}

/// Requête authentifiée d'un administrateur (rôle vérifié avant la lecture du corps).
pub struct Admin(pub Auth);

impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = Auth::from_request_parts(parts, state).await?;
        auth.require_admin()?;
        Ok(Self(auth))
    }
}

/// Limite le nombre de tentatives de connexion par adresse IP
/// (fenêtre glissante), en complément du verrouillage par compte.
pub struct LoginLimiter {
    max: usize,
    window: Duration,
    hits: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
}

impl LoginLimiter {
    pub fn new(max: usize, window: Duration) -> Self {
        Self {
            max,
            window,
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// Enregistre une tentative ; retourne `false` si la limite est dépassée.
    pub fn check(&self, ip: Option<IpAddr>) -> bool {
        let Some(ip) = ip else { return true };
        let now = Instant::now();
        let mut hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        // Nettoyage occasionnel des adresses inactives.
        if hits.len() > 10_000 {
            hits.retain(|_, q| q.back().is_some_and(|t| now - *t < self.window));
        }
        let q = hits.entry(ip).or_default();
        while q.front().is_some_and(|t| now - *t >= self.window) {
            q.pop_front();
        }
        if q.len() >= self.max {
            return false;
        }
        q.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lecture_du_cookie() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; gedeon_session=abc; b=2"),
        );
        assert_eq!(read_cookie(&h, "gedeon_session"), Some("abc"));
        assert_eq!(read_cookie(&h, "absent"), None);
    }

    #[test]
    fn attributs_du_cookie() {
        let c = session_cookie(true, "t", 60);
        let s = c.to_str().unwrap();
        assert!(s.starts_with("__Host-gedeon_session=t;"));
        for attr in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/"] {
            assert!(s.contains(attr), "{attr} manquant");
        }
    }

    #[test]
    fn limitation_par_adresse() {
        let l = LoginLimiter::new(2, Duration::from_secs(60));
        let ip = Some("10.0.0.1".parse().unwrap());
        assert!(l.check(ip) && l.check(ip));
        assert!(!l.check(ip));
        assert!(l.check(Some("10.0.0.2".parse().unwrap())));
    }
}
