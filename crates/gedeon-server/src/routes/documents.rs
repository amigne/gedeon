//! Documents : liste, dépôt, consultation, classement, fichiers, corbeille, liens.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use gedeon_core::audit;
use gedeon_core::documents::{
    self, Detail, Incoming, IngestOptions, Ingested, ListFilter, Page, Update,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::Auth;
use crate::error::{ApiError, ApiResult};

pub fn router(max_request_bytes: usize) -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(upload))
        .route("/{id}", get(read).patch(update).delete(trash))
        .route("/{id}/restore", post(restore))
        .route("/{id}/purge", delete(purge))
        .route("/{id}/files", post(add_files))
        .route("/{id}/files/{file_id}", delete(remove_file))
        .route("/{id}/files/{file_id}/content", get(content))
        .route("/{id}/files/{file_id}/thumbnail", get(thumbnail))
        .route("/{id}/reprocess", post(reprocess))
        .route("/{id}/links", post(link))
        .route("/{id}/links/{other}", delete(unlink))
        .layer(DefaultBodyLimit::max(max_request_bytes))
}

async fn list(
    State(s): State<AppState>,
    _auth: Auth,
    Query(f): Query<ListFilter>,
) -> ApiResult<Json<Page>> {
    Ok(Json(documents::list(&s.pool, &f).await?))
}

async fn read(
    State(s): State<AppState>,
    _auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Detail>> {
    Ok(Json(documents::get(&s.pool, id).await?))
}

/// Contenu d'un formulaire de dépôt.
struct UploadForm {
    files: Vec<Incoming>,
    title: Option<String>,
    single: bool,
    allow_duplicates: bool,
}

const MAX_FILES_PER_UPLOAD: usize = 200;

/// Lit le formulaire multipart en écrivant chaque fichier dans la zone temporaire.
async fn read_form(s: &AppState, mut mp: Multipart) -> ApiResult<UploadForm> {
    let mut form = UploadForm {
        files: Vec::new(),
        title: None,
        single: false,
        allow_duplicates: false,
    };
    let bad = |e: axum::extract::multipart::MultipartError| {
        ApiError::bad_request(format!("formulaire invalide : {}", e.body_text()))
    };
    while let Some(mut field) = mp.next_field().await.map_err(bad)? {
        match field.name() {
            Some("files") => {
                if form.files.len() >= MAX_FILES_PER_UPLOAD {
                    return Err(ApiError::bad_request("200 fichiers au maximum par envoi"));
                }
                let name: String = field
                    .file_name()
                    .unwrap_or("fichier")
                    .chars()
                    .take(255)
                    .collect();
                let mut up = s.storage.begin_upload(s.max_file_bytes).await?;
                while let Some(chunk) = field.chunk().await.map_err(bad)? {
                    up.write(&chunk).await.map_err(|e| match e {
                        gedeon_core::Error::Validation(m) => ApiError::new(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            "too_large",
                            format!("{name} : {m}"),
                        ),
                        other => other.into(),
                    })?;
                }
                form.files.push(Incoming {
                    original_name: name,
                    staged: up.finish().await?,
                });
            }
            Some("title") => form.title = Some(field.text().await.map_err(bad)?),
            Some("mode") => form.single = field.text().await.map_err(bad)? == "single",
            Some("allow_duplicates") => {
                form.allow_duplicates = field.text().await.map_err(bad)? == "true"
            }
            _ => {}
        }
    }
    if form.files.is_empty() {
        return Err(ApiError::bad_request("aucun fichier reçu"));
    }
    Ok(form)
}

#[derive(Serialize, Default)]
struct UploadResult {
    documents: Vec<Detail>,
    duplicates: Vec<documents::Duplicate>,
    rejected: Vec<documents::Rejected>,
}

impl UploadResult {
    fn absorb(&mut self, i: Ingested) {
        self.documents.extend(i.document);
        self.duplicates.extend(i.duplicates);
        self.rejected.extend(i.rejected);
    }
}

/// Dépôt : un document par fichier (par défaut) ou un seul document (`mode=single`).
async fn upload(
    State(s): State<AppState>,
    auth: Auth,
    mp: Multipart,
) -> ApiResult<(StatusCode, Json<UploadResult>)> {
    auth.require_writer()?;
    let form = read_form(&s, mp).await?;
    let groups: Vec<Vec<Incoming>> = if form.single {
        vec![form.files]
    } else {
        form.files.into_iter().map(|f| vec![f]).collect()
    };
    let mut result = UploadResult::default();
    for group in groups {
        let ingested = documents::ingest(
            &s.pool,
            &s.storage,
            group,
            IngestOptions {
                title: form.title.as_deref().filter(|_| form.single),
                source: "upload",
                created_by: Some(auth.user.id),
                allow_duplicates: form.allow_duplicates,
                priority: gedeon_core::jobs::PRIORITY_INTERACTIVE,
            },
        )
        .await?;
        if let Some(d) = &ingested.document {
            audit::record(
                &s.pool,
                &auth.actor(),
                "document.created",
                Some(&d.summary.id.to_string()),
                json!({ "title": d.summary.title, "files": d.files.len() }),
            )
            .await?;
        }
        result.absorb(ingested);
    }
    let status = if result.documents.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(result)))
}

async fn add_files(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    mp: Multipart,
) -> ApiResult<Json<UploadResult>> {
    auth.require_writer()?;
    let form = read_form(&s, mp).await?;
    let ingested =
        documents::add_files(&s.pool, &s.storage, id, form.files, form.allow_duplicates).await?;
    let mut result = UploadResult::default();
    result.absorb(ingested);
    Ok(Json(result))
}

async fn update(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(upd): Json<Update>,
) -> ApiResult<Json<Detail>> {
    auth.require_writer()?;
    Ok(Json(documents::update(&s.pool, &s.storage, id, upd).await?))
}

async fn trash(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    let d = documents::get(&s.pool, id).await?;
    documents::trash(&s.pool, &s.storage, id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.trashed",
        Some(&id.to_string()),
        json!({ "title": d.summary.title }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    let d = documents::get(&s.pool, id).await?;
    documents::restore(&s.pool, &s.storage, id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.restored",
        Some(&id.to_string()),
        json!({ "title": d.summary.title }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Suppression définitive (administrateurs uniquement, depuis la corbeille).
async fn purge(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    let d = documents::get(&s.pool, id).await?;
    documents::purge(&s.pool, &s.storage, id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.purged",
        Some(&id.to_string()),
        json!({ "title": d.summary.title }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_file(
    State(s): State<AppState>,
    auth: Auth,
    Path((id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    documents::remove_file(&s.pool, &s.storage, id, file_id).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.file_removed",
        Some(&id.to_string()),
        json!({ "file": file_id }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ContentQuery {
    #[serde(default)]
    download: bool,
    version: Option<String>,
}

/// `Content-Disposition` avec un nom de fichier encodé (RFC 6266 / 5987).
fn disposition(kind: &str, name: &str) -> HeaderValue {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_. ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    HeaderValue::from_str(&format!(
        "{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

async fn content(
    State(s): State<AppState>,
    _auth: Auth,
    Path((id, file_id)): Path<(Uuid, Uuid)>,
    Query(q): Query<ContentQuery>,
) -> ApiResult<Response> {
    let (file, original) = documents::file(&s.pool, &s.storage, id, file_id).await?;
    // `version=ocr` : PDF avec couche texte produit par l'OCR.
    let (path, mime, name) = if q.version.as_deref() == Some("ocr") {
        let ocr = file.ocr_name.clone().ok_or(gedeon_core::Error::NotFound)?;
        let path = original.with_file_name(&ocr);
        (path, "application/pdf".to_owned(), ocr)
    } else {
        (original, file.mime_type.clone(), file.stored_name.clone())
    };
    let handle = tokio::fs::File::open(&path).await.map_err(|e| {
        tracing::error!(chemin = %path.display(), erreur = %e, "fichier introuvable sur disque");
        gedeon_core::Error::NotFound
    })?;
    let size = handle
        .metadata()
        .await
        .map_err(gedeon_core::Error::from)?
        .len();
    let previewable =
        mime == "application/pdf" || mime.starts_with("image/") || mime == "text/plain";
    let inline = previewable && !q.download;
    let content_type = if mime == "text/plain" {
        "text/plain; charset=utf-8"
    } else {
        mime.as_str()
    };
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(handle));
    let mut res = body.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    h.insert(
        header::CONTENT_DISPOSITION,
        disposition(if inline { "inline" } else { "attachment" }, &name),
    );
    file_security_headers(h, mime == "application/pdf");
    Ok(res)
}

/// En-têtes d'un fichier servi : affichable uniquement dans l'application elle-même.
fn file_security_headers(h: &mut axum::http::HeaderMap, pdf: bool) {
    h.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    let csp = if pdf {
        // Le lecteur PDF de Chrome s'appuie sur un <embed> : default-src/object-src
        // le bloqueraient. Le type est fixé et `nosniff` empêche toute réinterprétation.
        "frame-ancestors 'self'"
    } else {
        "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'self'; sandbox"
    };
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
}

/// Vignette JPEG de la première page (produite par le worker).
async fn thumbnail(
    State(s): State<AppState>,
    _auth: Auth,
    Path((id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Response> {
    let (file, _) = documents::file(&s.pool, &s.storage, id, file_id).await?;
    if !file.has_thumbnail {
        return Err(gedeon_core::Error::NotFound.into());
    }
    let bytes = tokio::fs::read(s.storage.thumbnail_path(file.id))
        .await
        .map_err(|_| gedeon_core::Error::NotFound)?;
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    file_security_headers(h, false);
    Ok(res)
}

/// Relance le traitement complet (OCR, extraction, suggestions).
async fn reprocess(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    gedeon_core::processing::reprocess(&s.pool, id).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct LinkRequest {
    document_id: Uuid,
    #[serde(default)]
    note: String,
}

async fn link(
    State(s): State<AppState>,
    auth: Auth,
    Path(id): Path<Uuid>,
    Json(req): Json<LinkRequest>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    documents::link(&s.pool, &s.storage, id, req.document_id, &req.note).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlink(
    State(s): State<AppState>,
    auth: Auth,
    Path((id, other)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    auth.require_writer()?;
    documents::unlink(&s.pool, &s.storage, id, other).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nom_de_fichier_encode() {
        let h = disposition("inline", "01-Été \"x\".pdf");
        let s = h.to_str().unwrap();
        assert!(s.starts_with("inline; filename=\"01-_t_ _x_.pdf\""), "{s}");
        assert!(
            s.contains("filename*=UTF-8''01-%C3%89t%C3%A9%20%22x%22.pdf"),
            "{s}"
        );
    }
}
