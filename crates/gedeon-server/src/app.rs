//! Routeur HTTP.

use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use gedeon_core::config::ServerConfig;
use gedeon_core::db;
use serde_json::json;
use sqlx::PgPool;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::frontend::{self, Frontend};

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
}

pub fn router(state: AppState, frontend: Option<Frontend>, config: &ServerConfig) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/version", get(version))
        .fallback(api_not_found);

    let csp = frontend
        .as_ref()
        .map(|f| f.csp.clone())
        .unwrap_or_else(|| frontend::content_security_policy(&[]));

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
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    /// Routeur dont la base est injoignable (aucune connexion n'est tentée avant usage).
    fn test_router(frontend: Option<Frontend>) -> Router {
        let pool = PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(200))
            .connect_lazy("postgres://x:x@127.0.0.1:1/x")
            .unwrap();
        router(AppState { pool }, frontend, &ServerConfig::default())
    }

    async fn get_path(app: Router, path: &str) -> Response {
        app.oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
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
        let body = r.into_body().collect().await.unwrap().to_bytes();
        assert!(std::str::from_utf8(&body).unwrap().contains("\"gedeon\""));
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
