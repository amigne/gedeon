//! Dossiers.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use gedeon_core::audit;
use gedeon_core::folders::{self, Folder, FolderDetail, FolderInput};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Auth, Writer};
use crate::error::ApiResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", get(read).put(update).delete(remove))
        .route("/{id}/documents", post(add_documents))
        .route("/{id}/archive", get(archive))
        .route("/{id}/documents/{document_id}", delete(remove_document))
}

#[derive(Deserialize)]
struct ListQuery {
    q: Option<String>,
}

async fn list(
    State(s): State<AppState>,
    _auth: Auth,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Vec<Folder>>> {
    Ok(Json(folders::list(&s.pool, q.q.as_deref()).await?))
}

async fn read(
    State(s): State<AppState>,
    _auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<FolderDetail>> {
    Ok(Json(folders::get(&s.pool, id).await?))
}

async fn create(
    State(s): State<AppState>,
    _: Writer,
    Json(input): Json<FolderInput>,
) -> ApiResult<(StatusCode, Json<FolderDetail>)> {
    Ok((
        StatusCode::CREATED,
        Json(folders::create(&s.pool, input).await?),
    ))
}

async fn update(
    State(s): State<AppState>,
    _: Writer,
    Path(id): Path<Uuid>,
    Json(input): Json<FolderInput>,
) -> ApiResult<Json<FolderDetail>> {
    Ok(Json(folders::update(&s.pool, &s.storage, id, input).await?))
}

async fn remove(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let f = folders::get(&s.pool, id).await?;
    folders::delete(&s.pool, &s.storage, id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "folder.deleted",
        Some(&f.folder.title),
        json!({ "documents": f.folder.document_count }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct DocumentIds {
    document_ids: Vec<Uuid>,
}

async fn add_documents(
    State(s): State<AppState>,
    _: Writer,
    Path(id): Path<Uuid>,
    Json(req): Json<DocumentIds>,
) -> ApiResult<StatusCode> {
    folders::add_documents(&s.pool, &s.storage, id, &req.document_ids).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_document(
    State(s): State<AppState>,
    _: Writer,
    Path((id, document_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    folders::remove_document(&s.pool, &s.storage, id, document_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /folders/{id}/archive?version=original|ocr` : ZIP des documents du dossier.
async fn archive(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Query(q): Query<super::documents::ArchiveQuery>,
) -> ApiResult<Response> {
    let version = q.version()?;
    let folder = folders::get(&s.pool, id).await?;
    // Tous les documents du dossier (la fiche n'en affiche qu'une partie) ; au-delà
    // de la limite d'une archive, `archive::build` refuse explicitement.
    let ids = folders::document_ids(&s.pool, id).await?;
    if ids.is_empty() {
        return Err(gedeon_core::Error::Validation("le dossier est vide".into()).into());
    }
    super::documents::serve_archive(&s, &auth, &ids, version, &folder.folder.title, Some(id)).await
}
