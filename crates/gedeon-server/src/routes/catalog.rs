//! Paramétrage du classement : catégories, champs, correspondants, étiquettes.
//! Lecture pour tous ; modification réservée aux éditeurs et administrateurs.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use gedeon_core::catalog::{
    self, Category, CategoryInput, Correspondent, CorrespondentInput, Field, FieldInput, Tag,
    TagInput,
};
use gedeon_core::{audit, documents};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::Auth;
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/categories", get(list_categories).post(create_category))
        .route(
            "/categories/{id}",
            put(update_category).delete(delete_category),
        )
        .route("/fields", get(list_fields).post(create_field))
        .route("/fields/{id}", put(update_field).delete(delete_field))
        .route(
            "/correspondents",
            get(list_correspondents).post(create_correspondent),
        )
        .route(
            "/correspondents/{id}",
            put(update_correspondent).delete(delete_correspondent),
        )
        .route("/correspondents/{id}/merge", post(merge_correspondent))
        .route("/tags", get(list_tags).post(create_tag))
        .route("/tags/{id}", put(update_tag).delete(delete_tag))
        .route("/tags/{id}/merge", post(merge_tag))
}

async fn ids_for(state: &AppState, sql: &str, id: Uuid) -> ApiResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(sql)
        .bind(id)
        .fetch_all(&state.pool)
        .await
        .map_err(gedeon_core::Error::from)?)
}

/// Réécrit `metadata.json` des documents concernés par une modification du catalogue.
async fn resync(state: &AppState, sql: &str, id: Uuid) -> ApiResult<()> {
    let ids = ids_for(state, sql, id).await?;
    documents::sync_metadata_where(&state.pool, &state.storage, &ids).await?;
    Ok(())
}

const DOCS_OF_CATEGORY: &str = "SELECT id FROM documents WHERE category_id = $1";
const DOCS_OF_CORRESPONDENT: &str = "SELECT id FROM documents WHERE correspondent_id = $1";
const DOCS_OF_TAG: &str = "SELECT document_id FROM document_tags WHERE tag_id = $1";
const DOCS_OF_FIELD: &str = "SELECT document_id FROM document_field_values WHERE field_id = $1";

#[derive(Deserialize)]
struct MergeInto {
    target_id: Uuid,
}

// --- Catégories ---

async fn list_categories(State(s): State<AppState>, _auth: Auth) -> ApiResult<Json<Vec<Category>>> {
    Ok(Json(catalog::list_categories(&s.pool).await?))
}

async fn create_category(
    State(s): State<AppState>,
    auth: Auth,
    Json(input): Json<CategoryInput>,
) -> ApiResult<(StatusCode, Json<Category>)> {
    auth.require_writer()?;
    Ok((
        StatusCode::CREATED,
        Json(catalog::create_category(&s.pool, input).await?),
    ))
}

async fn update_category(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(input): Json<CategoryInput>,
) -> ApiResult<Json<Category>> {
    auth.require_writer()?;
    let c = catalog::update_category(&s.pool, id, input).await?;
    resync(&s, DOCS_OF_CATEGORY, id).await?;
    Ok(Json(c))
}

async fn delete_category(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    let c = catalog::get_category(&s.pool, id).await?;
    let ids = ids_for(&s, DOCS_OF_CATEGORY, id).await?;
    catalog::delete_category(&s.pool, id).await?;
    documents::sync_metadata_where(&s.pool, &s.storage, &ids).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "category.deleted",
        Some(&c.name),
        json!({ "documents": c.document_count }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Champs ---

async fn list_fields(State(s): State<AppState>, _auth: Auth) -> ApiResult<Json<Vec<Field>>> {
    Ok(Json(catalog::list_fields(&s.pool).await?))
}

async fn create_field(
    State(s): State<AppState>,
    auth: Auth,
    Json(input): Json<FieldInput>,
) -> ApiResult<(StatusCode, Json<Field>)> {
    auth.require_writer()?;
    Ok((
        StatusCode::CREATED,
        Json(catalog::create_field(&s.pool, input).await?),
    ))
}

async fn update_field(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(input): Json<FieldInput>,
) -> ApiResult<Json<Field>> {
    auth.require_writer()?;
    let f = catalog::update_field(&s.pool, id, input).await?;
    resync(&s, DOCS_OF_FIELD, id).await?;
    Ok(Json(f))
}

async fn delete_field(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    let f = catalog::get_field(&s.pool, id).await?;
    let ids = ids_for(&s, DOCS_OF_FIELD, id).await?;
    catalog::delete_field(&s.pool, id).await?;
    documents::sync_metadata_where(&s.pool, &s.storage, &ids).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "field.deleted",
        Some(&f.name),
        json!({ "documents": ids.len() }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Correspondants ---

async fn list_correspondents(
    State(s): State<AppState>,
    _auth: Auth,
) -> ApiResult<Json<Vec<Correspondent>>> {
    Ok(Json(catalog::list_correspondents(&s.pool).await?))
}

async fn create_correspondent(
    State(s): State<AppState>,
    auth: Auth,
    Json(input): Json<CorrespondentInput>,
) -> ApiResult<(StatusCode, Json<Correspondent>)> {
    auth.require_writer()?;
    Ok((
        StatusCode::CREATED,
        Json(catalog::create_correspondent(&s.pool, input).await?),
    ))
}

async fn update_correspondent(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(input): Json<CorrespondentInput>,
) -> ApiResult<Json<Correspondent>> {
    auth.require_writer()?;
    let c = catalog::update_correspondent(&s.pool, id, input).await?;
    resync(&s, DOCS_OF_CORRESPONDENT, id).await?;
    Ok(Json(c))
}

async fn delete_correspondent(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    let c = catalog::get_correspondent(&s.pool, id).await?;
    let ids = ids_for(&s, DOCS_OF_CORRESPONDENT, id).await?;
    catalog::delete_correspondent(&s.pool, id).await?;
    documents::sync_metadata_where(&s.pool, &s.storage, &ids).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "correspondent.deleted",
        Some(&c.name),
        json!({ "documents": c.document_count }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn merge_correspondent(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(m): Json<MergeInto>,
) -> ApiResult<Json<Correspondent>> {
    auth.require_writer()?;
    let src = catalog::get_correspondent(&s.pool, id).await?;
    let merged = catalog::merge_correspondents(&s.pool, id, m.target_id).await?;
    resync(&s, DOCS_OF_CORRESPONDENT, m.target_id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "correspondent.merged",
        Some(&src.name),
        json!({ "into": merged.name }),
    )
    .await?;
    Ok(Json(merged))
}

// --- Étiquettes ---

async fn list_tags(State(s): State<AppState>, _auth: Auth) -> ApiResult<Json<Vec<Tag>>> {
    Ok(Json(catalog::list_tags(&s.pool).await?))
}

async fn create_tag(
    State(s): State<AppState>,
    auth: Auth,
    Json(input): Json<TagInput>,
) -> ApiResult<(StatusCode, Json<Tag>)> {
    auth.require_writer()?;
    Ok((
        StatusCode::CREATED,
        Json(catalog::create_tag(&s.pool, input).await?),
    ))
}

async fn update_tag(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(input): Json<TagInput>,
) -> ApiResult<Json<Tag>> {
    auth.require_writer()?;
    let t = catalog::update_tag(&s.pool, id, input).await?;
    resync(&s, DOCS_OF_TAG, id).await?;
    Ok(Json(t))
}

async fn delete_tag(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    let t = catalog::get_tag(&s.pool, id).await?;
    let ids = ids_for(&s, DOCS_OF_TAG, id).await?;
    catalog::delete_tag(&s.pool, id).await?;
    gedeon_core::suggest::forget_tag(&s.pool, id, None).await?;
    gedeon_core::sources::forget_tag(&s.pool, id, None).await?;
    documents::sync_metadata_where(&s.pool, &s.storage, &ids).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "tag.deleted",
        Some(&t.name),
        json!({ "documents": t.document_count }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn merge_tag(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(m): Json<MergeInto>,
) -> ApiResult<Json<Tag>> {
    auth.require_writer()?;
    let src = catalog::get_tag(&s.pool, id).await?;
    let merged = catalog::merge_tags(&s.pool, id, m.target_id).await?;
    gedeon_core::suggest::forget_tag(&s.pool, id, Some(m.target_id)).await?;
    gedeon_core::sources::forget_tag(&s.pool, id, Some(m.target_id)).await?;
    resync(&s, DOCS_OF_TAG, m.target_id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "tag.merged",
        Some(&src.name),
        json!({ "into": merged.name }),
    )
    .await?;
    Ok(Json(merged))
}
