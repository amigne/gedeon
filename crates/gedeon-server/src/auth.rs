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

/// Cookie « appareil connu » : posé à chaque connexion réussie, il dispense ce
/// navigateur du verrouillage du compte déclenché par des essais venus d'ailleurs.
pub fn device_cookie_name(secure: bool) -> &'static str {
    if secure {
        "__Host-gedeon_device"
    } else {
        "gedeon_device"
    }
}

pub fn device_cookie(secure: bool, token: &str) -> HeaderValue {
    let max_age = gedeon_core::accounts::KNOWN_DEVICE_DAYS * 24 * 3600;
    let mut c = format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}",
        device_cookie_name(secure)
    );
    if secure {
        c.push_str("; Secure");
    }
    HeaderValue::from_str(&c).expect("cookie valide")
}

pub fn read_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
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
        let forwarded = state
            .trust_forwarded_for
            .then(|| forwarded_for(&parts.headers))
            .flatten();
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

/// Derrière un reverse proxy de confiance, l'adresse réelle est la dernière ajoutée
/// à X-Forwarded-For (celle vue par le proxy) : dernière valeur du **dernier**
/// en-tête, car certains proxys ajoutent une ligne au lieu de compléter la première,
/// que le client peut avoir écrite lui-même.
fn forwarded_for(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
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
/// (fenêtre glissante), en complément du verrouillage par compte. En IPv6, les
/// adresses d'un même préfixe /64 (celui d'un hôte, qui peut en changer à volonté)
/// sont comptées ensemble.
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
        let Some(ip) = ip.map(limit_key) else {
            return true;
        };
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

/// Clé de limitation : l'adresse IPv4, ou le préfixe /64 d'une adresse IPv6.
fn limit_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(std::net::Ipv6Addr::from_bits(
                v6.to_bits() & !((1u128 << 64) - 1),
            )),
        },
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

    #[test]
    fn limitation_par_prefixe_ipv6() {
        let l = LoginLimiter::new(2, Duration::from_secs(60));
        assert!(l.check(Some("2001:db8:1:2::1".parse().unwrap())));
        assert!(l.check(Some("2001:db8:1:2:aaaa::9".parse().unwrap())));
        // Autre adresse du même /64 : refusée.
        assert!(!l.check(Some("2001:db8:1:2:ffff:1:2:3".parse().unwrap())));
        assert!(l.check(Some("2001:db8:1:3::1".parse().unwrap())));
        // Adresse IPv4 transcrite en IPv6 : comptée comme l'IPv4.
        let v4 = LoginLimiter::new(1, Duration::from_secs(60));
        assert!(v4.check(Some("10.0.0.1".parse().unwrap())));
        assert!(!v4.check(Some("::ffff:10.0.0.1".parse().unwrap())));
    }

    #[test]
    fn x_forwarded_for_dernier_en_tete() {
        let mut h = HeaderMap::new();
        // Premier en-tête écrit par le client, second ajouté par le proxy.
        h.append("x-forwarded-for", HeaderValue::from_static("203.0.113.7"));
        h.append(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.1, 192.0.2.5"),
        );
        assert_eq!(forwarded_for(&h), Some("192.0.2.5".parse().unwrap()));
        assert_eq!(forwarded_for(&HeaderMap::new()), None);
    }
}
