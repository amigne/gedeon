//! Réglage des PDF produits par Gedeon lui-même : format des pages (issue #56).
//!
//! Le réglage est lu à chaque rendu ; un rendu existant garde son format jusqu'au
//! prochain traitement du fichier. Les originaux ne sont jamais modifiés.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;

use crate::Result;
use crate::audit::{self, Actor};

/// Format des pages générées.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum PageFormat {
    /// ISO 216 : 210 × 297 mm.
    #[default]
    A4,
    /// Amérique du Nord : 8,5 × 11 pouces.
    Letter,
}

impl PageFormat {
    /// Largeur et hauteur, en points (1/72 de pouce).
    pub fn size(self) -> (f64, f64) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub page_format: PageFormat,
}

pub async fn settings(db: impl sqlx::PgExecutor<'_>) -> Result<Settings> {
    Ok(sqlx::query_as("SELECT page_format FROM rendering_settings")
        .fetch_optional(db)
        .await?
        .unwrap_or_default())
}

/// Enregistre le réglage ; seul un vrai changement est journalisé.
pub async fn save(pool: &PgPool, input: Settings, actor: &Actor) -> Result<Settings> {
    let changed = sqlx::query(
        "UPDATE rendering_settings SET page_format = $1, updated_at = now()
         WHERE page_format <> $1",
    )
    .bind(input.page_format)
    .execute(pool)
    .await?
    .rows_affected()
        > 0;
    if changed {
        audit::record(
            pool,
            actor,
            "rendering.settings_updated",
            None,
            json!({ "page_format": input.page_format }),
        )
        .await?;
    }
    settings(pool).await
}
