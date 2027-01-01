//! Erreurs de l'API, sérialisées en `{"error": "<code>", "message": "<texte>"}`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "authentification requise",
        )
    }

    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", "droits insuffisants")
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid", message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "error": self.code, "message": self.message })),
        )
            .into_response()
    }
}

impl From<gedeon_core::Error> for ApiError {
    fn from(e: gedeon_core::Error) -> Self {
        use gedeon_core::Error as E;
        match e {
            E::Validation(m) => Self::new(StatusCode::BAD_REQUEST, "invalid", m),
            E::NotFound => Self::new(StatusCode::NOT_FOUND, "not_found", "introuvable"),
            E::Conflict(m) => Self::new(StatusCode::CONFLICT, "conflict", m),
            E::Changed(m) => Self::new(StatusCode::CONFLICT, "changed", m),
            E::RateLimited(m) => Self::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited", m),
            e @ E::Mail(_) => {
                tracing::warn!(erreur = %e, "envoi d'e-mail");
                Self::new(StatusCode::BAD_GATEWAY, "mail", e.to_string())
            }
            e @ E::Ai(_) => {
                tracing::warn!(erreur = %e, "appel au service d'IA");
                Self::new(StatusCode::BAD_GATEWAY, "ai", e.to_string())
            }
            other => {
                tracing::error!(erreur = %other, "erreur interne");
                Self::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "erreur interne du serveur",
                )
            }
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
