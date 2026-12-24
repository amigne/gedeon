//! Routeur HTTP.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use gedeon_core::config::{Config, ServerConfig};
use gedeon_core::crypto::SecretBox;
use gedeon_core::db;
use gedeon_core::extract::Tools;
use gedeon_core::mail::Mailer;
use gedeon_core::sessions::SessionPolicy;
use gedeon_core::storage::Storage;
use serde_json::json;
use sqlx::PgPool;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::auth::LoginLimiter;
use crate::frontend::{self, Frontend};
use crate::routes;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub secrets: SecretBox,
    pub session_policy: SessionPolicy,
    pub cookie_secure: bool,
    pub instance_name: Arc<str>,
    pub trust_forwarded_for: bool,
    pub login_limiter: Arc<LoginLimiter>,
    pub storage: Storage,
    /// Taille maximale d'un fichier déposé, en octets.
    pub max_file_bytes: u64,
    /// Outils externes (miniatures de pages, découpage).
    pub tools: Tools,
    /// Limite les rendus de pages simultanés dans le serveur web.
    pub render_slots: Arc<tokio::sync::Semaphore>,
    /// Paramètres de sauvegarde (affichés aux administrateurs).
    pub backup: Arc<gedeon_core::config::BackupConfig>,
    /// Envoi d'e-mails (réglages SMTP lus en base à chaque envoi).
    pub mailer: Mailer,
    /// Recherche par le sens (absente si désactivée dans la configuration).
    pub semantic: Option<Arc<gedeon_core::semantic::QueryEncoder>>,
    /// Classification par l'IA (réglages lus en base à chaque appel).
    pub ai: gedeon_core::ai::Ai,
    /// Opérations coûteuses en cours, une par compte et par nature.
    pub busy: crate::busy::Busy,
    /// Envois d'e-mails simultanés, tous comptes confondus (pièces jointes en mémoire).
    pub mail_slots: Arc<tokio::sync::Semaphore>,
}

impl AppState {
    pub fn new(pool: PgPool, config: &Config) -> gedeon_core::Result<Self> {
        Ok(Self {
            pool,
            secrets: config.security.secret_box()?,
            session_policy: config.session.policy(),
            cookie_secure: config.session.cookie_secure,
            instance_name: config.server.instance_name.as_str().into(),
            trust_forwarded_for: config.server.trust_forwarded_for,
            // 10 tentatives de connexion par adresse et par tranche de 5 minutes.
            // 10 échecs par adresse et 100 par /64 IPv6, sur 5 minutes (issue #59).
            login_limiter: Arc::new(LoginLimiter::new(10, 100, Duration::from_secs(300))),
            storage: Storage::new(&config.storage.data_dir),
            max_file_bytes: config.storage.max_file_mb * 1024 * 1024,
            tools: Tools::new(&config.processing)?,
            render_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            busy: crate::busy::Busy::default(),
            mail_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            backup: Arc::new(config.backup.clone()),
            mailer: Mailer::new(config.security.secret_box()?, config.smtp.ca_file.clone()),
            ai: gedeon_core::ai::Ai::new(config.security.secret_box()?, &config.ai)?,
            semantic: config.semantic.enabled.then(|| {
                Arc::new(gedeon_core::semantic::QueryEncoder::new(
                    &config.semantic,
                    &config.storage,
                ))
            }),
        })
    }
}

pub fn router(state: AppState, frontend: Option<Frontend>, config: &ServerConfig) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/version", get(version))
        .nest("/auth", routes::auth::router())
        .nest("/users", routes::users::router())
        .nest("/audit", routes::audit::router())
        .merge(routes::catalog::router())
        .nest(
            "/documents",
            routes::documents::router(config.max_request_mb * 1024 * 1024),
        )
        .nest("/folders", routes::folders::router())
        .merge(routes::processing::router())
        .merge(routes::saved::router())
        .merge(routes::sources::router())
        .merge(routes::backups::router())
        .merge(routes::mail::router())
        .merge(routes::semantic::router())
        .merge(routes::rendering::router())
        .merge(routes::ai::router())
        .merge(routes::deadlines::router())
        .fallback(api_not_found)
        .layer(axum::middleware::from_fn(to_completion))
        // Les réponses de l'API contiennent des données personnelles : jamais en cache.
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    let csp = frontend
        .as_ref()
        .map(|f| f.csp.clone())
        .unwrap_or_else(|| frontend::content_security_policy(&[]));

    let hsts = state.cookie_secure;
    let mut app = Router::new()
        .route("/health", get(health))
        .nest("/api/v1", api)
        .with_state(state);

    if let Some(front) = frontend {
        let index = front.index_html.clone();
        // Fichiers statiques ; toute autre route renvoie l'application (routage côté client).
        let spa = ServeDir::new(&front.dir).fallback(get(move || async move { Html(index) }));
        app = app.fallback_service(spa);
    }

    // HTTPS exigé (cookie `Secure`) : HSTS fait refuser HTTP au navigateur pendant un
    // an pour ce nom d'hôte, même pour une adresse tapée sans `https://`. Sans
    // `includeSubDomains` : les autres services du domaine ne sont pas concernés. Un
    // en-tête posé en amont reste prioritaire (`if_not_present`).
    if hsts {
        app = app.layer(security_header(
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=31536000",
        ));
    }

    app.layer(RequestBodyLimitLayer::new(
        config.max_request_mb * 1024 * 1024,
    ))
    .layer(TimeoutLayer::with_status_code(
        StatusCode::REQUEST_TIMEOUT,
        Duration::from_secs(300),
    ))
    .layer(security_header(header::CONTENT_SECURITY_POLICY, &csp))
    .layer(security_header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
    .layer(security_header(header::X_FRAME_OPTIONS, "DENY"))
    .layer(security_header(header::REFERRER_POLICY, "no-referrer"))
    .layer(security_header(
        HeaderName::from_static("permissions-policy"),
        "camera=(), microphone=(), geolocation=(), payment=()",
    ))
    .layer(security_header(
        HeaderName::from_static("cross-origin-opener-policy"),
        "same-origin",
    ))
    .layer(TraceLayer::new_for_http())
}

/// Mène à son terme une requête de modification, même si le client coupe la connexion ou
/// si le délai de réponse est dépassé : un e-mail parti est toujours journalisé et compté,
/// un dossier de travail toujours supprimé (issues #143 et #144). Une lecture, elle, peut
/// être abandonnée.
async fn to_completion(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::http::Method;
    use axum::response::IntoResponse;
    use tracing::Instrument;
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    match tokio::spawn(next.run(req).in_current_span()).await {
        Ok(res) => res,
        Err(e) => {
            tracing::error!(erreur = %e, "requête interrompue");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn security_header(name: HeaderName, value: &str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::if_not_present(
        name,
        HeaderValue::from_str(value).expect("en-tête de sécurité valide"),
    )
}

async fn health(State(state): State<AppState>) -> Response {
    match db::ping(&state.pool).await {
        Ok(()) => Json(json!({ "status": "ok", "database": "ok" })).into_response(),
        Err(e) => {
            tracing::warn!(erreur = %e, "contrôle de santé : base injoignable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "status": "degraded", "database": "unavailable" })),
            )
                .into_response()
        }
    }
}

async fn version() -> Json<serde_json::Value> {
    Json(json!({ "name": "gedeon", "version": env!("CARGO_PKG_VERSION") }))
}

async fn api_not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    pub fn test_state(pool: PgPool) -> AppState {
        AppState {
            pool,
            secrets: SecretBox::from_bytes([7; 32]),
            session_policy: SessionPolicy {
                idle: chrono::Duration::hours(1),
                absolute: chrono::Duration::days(1),
            },
            cookie_secure: false,
            instance_name: "Gedeon".into(),
            trust_forwarded_for: false,
            login_limiter: Arc::new(LoginLimiter::new(1000, 1000, Duration::from_secs(60))),
            storage: Storage::new(std::env::temp_dir().join("gedeon-test-unused")),
            max_file_bytes: 1024 * 1024,
            tools: Tools::new(&Default::default()).unwrap(),
            render_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            busy: crate::busy::Busy::default(),
            mail_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            backup: Arc::new(Default::default()),
            mailer: Mailer::new(SecretBox::from_bytes([7; 32]), None),
            semantic: None,
            ai: gedeon_core::ai::Ai::new(SecretBox::from_bytes([7; 32]), &Default::default())
                .unwrap(),
        }
    }

    /// État de test avec un stockage dans un dossier temporaire.
    pub fn test_state_with_storage(pool: PgPool, dir: &std::path::Path) -> AppState {
        AppState {
            storage: Storage::new(dir),
            ..test_state(pool)
        }
    }

    /// Routeur dont la base est injoignable (aucune connexion n'est tentée avant usage).
    fn test_router(frontend: Option<Frontend>) -> Router {
        let pool = PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(200))
            .connect_lazy("postgres://x:x@127.0.0.1:1/x")
            .unwrap();
        router(test_state(pool), frontend, &ServerConfig::default())
    }

    async fn get_path(app: Router, path: &str) -> Response {
        app.oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    /// Client parti : une modification va jusqu'au bout, une lecture s'arrête (#144).
    #[tokio::test]
    async fn modification_menee_a_son_terme() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tower::ServiceExt;
        let done = Arc::new(AtomicUsize::new(0));
        let d = done.clone();
        let slow = move || async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            d.fetch_add(1, Ordering::SeqCst);
        };
        let app = Router::new()
            .route("/", get(slow.clone()).post(slow))
            .layer(axum::middleware::from_fn(to_completion));
        for method in ["GET", "POST"] {
            let req = axum::http::Request::builder()
                .method(method)
                .uri("/")
                .body(axum::body::Body::empty())
                .unwrap();
            let cut =
                tokio::time::timeout(Duration::from_millis(20), app.clone().oneshot(req)).await;
            assert!(cut.is_err());
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(done.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn version_et_en_tetes_de_securite() {
        let r = get_path(test_router(None), "/api/v1/version").await;
        assert_eq!(r.status(), StatusCode::OK);
        let h = r.headers();
        assert_eq!(h["x-content-type-options"], "nosniff");
        assert_eq!(h["x-frame-options"], "DENY");
        assert!(
            h["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("frame-ancestors 'none'")
        );
        // Pas de HSTS sans cookie sécurisé (HTTP en développement).
        assert!(h.get(header::STRICT_TRANSPORT_SECURITY).is_none());
        let body = r.into_body().collect().await.unwrap().to_bytes();
        assert!(std::str::from_utf8(&body).unwrap().contains("\"gedeon\""));
    }

    #[tokio::test]
    async fn hsts_avec_cookie_securise() {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://x:x@127.0.0.1:1/x")
            .unwrap();
        let state = AppState {
            cookie_secure: true,
            ..test_state(pool)
        };
        let app = router(state, None, &ServerConfig::default());
        for path in ["/api/v1/version", "/api/v1/inexistant"] {
            let r = get_path(app.clone(), path).await;
            assert_eq!(
                r.headers()[header::STRICT_TRANSPORT_SECURITY],
                "max-age=31536000",
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn sante_degradee_sans_base() {
        let r = get_path(test_router(None), "/health").await;
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn route_api_inconnue_renvoie_404_json() {
        let r = get_path(test_router(None), "/api/v1/inexistant").await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "application/json");
    }

    #[tokio::test]
    async fn spa_renvoie_index_pour_les_routes_client() {
        let dir = std::env::temp_dir().join(format!("gedeon-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("index.html"),
            "<html><script>boot()</script>APP</html>",
        )
        .unwrap();
        let front = Frontend::load(&dir).unwrap();
        let r = get_path(test_router(Some(front)), "/documents/42").await;
        assert_eq!(r.status(), StatusCode::OK);
        assert!(
            r.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("'sha256-")
        );
        let body = r.into_body().collect().await.unwrap().to_bytes();
        assert!(std::str::from_utf8(&body).unwrap().contains("APP"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
