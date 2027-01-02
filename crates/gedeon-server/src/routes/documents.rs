//! Documents : liste, dépôt, consultation, classement, fichiers, corbeille, liens.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use std::time::Duration;

use axum::{Json, Router};
use gedeon_core::documents::{
    self, Detail, Incoming, IngestOptions, Ingested, ListFilter, Page, Update,
};
use gedeon_core::{archive, audit, organize};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::app::AppState;
use crate::auth::{Admin, Auth, Writer};
use crate::error::{ApiError, ApiResult};
use crate::requests::{Form, Part};

/// `max_upload_bytes` applies to the uploads only: they are written to disk as they arrive.
/// The other requests are read into memory and keep the default limit (2 MB).
pub fn router(max_upload_bytes: usize) -> Router<AppState> {
    let upload_limit = DefaultBodyLimit::max(max_upload_bytes);
    Router::new()
        .route("/", get(list).post(upload).layer(upload_limit))
        .route("/{id}", get(read).patch(update).delete(trash))
        .route("/{id}/restore", post(restore))
        .route("/{id}/purge", delete(purge))
        .route("/trash/empty", post(empty_trash))
        .route("/{id}/files", post(add_files).layer(upload_limit))
        .route("/{id}/files/{file_id}", delete(remove_file))
        .route("/{id}/files/{file_id}/content", get(content))
        .route("/{id}/files/{file_id}/thumbnail", get(thumbnail))
        .route("/{id}/qr-bill", get(qr_bill))
        .route("/{id}/reprocess", post(reprocess))
        .route("/{id}/files/{file_id}/pages/{page}", get(page_thumbnail))
        .route("/{id}/files/{file_id}/detach", post(detach))
        .route("/{id}/split", post(split))
        .route("/{id}/shipment", delete(leave_shipment))
        .route("/{id}/merge", post(merge))
        .route("/bulk", post(bulk))
        .route("/confirm", post(confirm_many))
        .route("/{id}/confirm", post(confirm))
        .route("/{id}/unconfirm", post(unconfirm))
        .route("/{id}/title/generate", post(generate_title))
        .route("/archive", get(archive_selection))
        .route("/{id}/links", post(link))
        .route("/{id}/links/{other}", delete(unlink))
}

async fn list(
    State(s): State<AppState>,
    _auth: Auth,
    Query(f): Query<ListFilter>,
) -> ApiResult<Json<Page>> {
    let q = f.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let (Some(q), Some(enc)) = (q, s.semantic.as_ref().filter(|e| e.available())) else {
        // Second temps sans recherche ni modèle : rien à ajouter.
        if f.meaning {
            return Ok(Json(documents::Page {
                total: 0,
                items: Vec::new(),
                semantic: None,
            }));
        }
        let started = std::time::Instant::now();
        let page = documents::list(&s.pool, &f).await?;
        if q.is_some() {
            tracing::debug!(duree_ms = ms(started), "recherche : plein texte");
        }
        return Ok(Json(page));
    };
    if f.semantic == Some(false) {
        let started = std::time::Instant::now();
        let mut page = documents::list(&s.pool, &f).await?;
        tracing::debug!(duree_ms = ms(started), "recherche : plein texte");
        page.semantic = Some(false);
        return Ok(Json(page));
    }
    // Question limitée (comme le plein texte) ; en cas de souci, plein texte seul.
    let q: String = q.chars().take(500).collect();
    let started = std::time::Instant::now();
    let encoded = tokio::time::timeout(Duration::from_secs(20), enc.encode(&q)).await;
    tracing::debug!(
        duree_ms = ms(started),
        "recherche : encodage de la question"
    );
    let vector = match encoded {
        Ok(Ok(Some(v))) => Some(documents::QueryVector {
            literal: gedeon_core::semantic::literal(&v),
            min_similarity: enc.min_similarity,
        }),
        Ok(Ok(None)) => None,
        Ok(Err(e)) => {
            tracing::warn!(erreur = %e, "recherche par le sens indisponible");
            None
        }
        Err(_) => {
            tracing::warn!("recherche par le sens : délai dépassé");
            None
        }
    };
    // Second temps de la recherche (issue #101) : documents trouvés par le sens seul.
    let started = std::time::Instant::now();
    if f.meaning {
        return Ok(Json(match vector {
            Some(v) => {
                let page = documents::list_meaning(&s.pool, &f, &v).await?;
                tracing::debug!(duree_ms = ms(started), "recherche : par le sens");
                page
            }
            None => documents::Page {
                total: 0,
                items: Vec::new(),
                semantic: Some(false),
            },
        }));
    }
    let mut page = documents::list_with(&s.pool, &f, vector.as_ref()).await?;
    tracing::debug!(
        duree_ms = ms(started),
        sens = vector.is_some(),
        "recherche : plein texte et sens"
    );
    page.semantic = vector.is_some().then_some(true);
    Ok(Json(page))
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
/// Parts of a form: the files and a few options.
const MAX_PARTS: usize = MAX_FILES_PER_UPLOAD + 50;

/// Text field of the form: short, unlike the files of the same request.
async fn short_text(mut part: Part<'_>) -> ApiResult<String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = part
        .chunk()
        .await
        .map_err(|e| ApiError::bad_request(format!("formulaire invalide : {}", e.body_text())))?
    {
        if bytes.len() + chunk.len() > 4096 {
            return Err(ApiError::bad_request(
                "formulaire invalide : texte trop long",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes)
        .map_err(|_| ApiError::bad_request("formulaire invalide : texte illisible"))
}

/// Reads the multipart form and writes each file to the temporary area.
async fn read_form(s: &AppState, mut parts: Form) -> ApiResult<UploadForm> {
    let mut form = UploadForm {
        files: Vec::new(),
        title: None,
        single: false,
        allow_duplicates: false,
    };
    let bad = |e: axum::extract::multipart::MultipartError| {
        ApiError::bad_request(format!("formulaire invalide : {}", e.body_text()))
    };
    let mut count = 0;
    while let Some(mut part) = parts.next_part().await.map_err(bad)? {
        count += 1;
        if count > MAX_PARTS {
            return Err(ApiError::bad_request(
                "formulaire invalide : trop de parties",
            ));
        }
        match part.field.name() {
            Some("files") => {
                if form.files.len() >= MAX_FILES_PER_UPLOAD {
                    return Err(ApiError::bad_request("200 fichiers au maximum par envoi"));
                }
                let name: String = part
                    .field
                    .file_name()
                    .unwrap_or("fichier")
                    .chars()
                    .take(255)
                    .collect();
                let mut up = s.storage.begin_upload(s.max_file_bytes).await?;
                while let Some(chunk) = part.chunk().await.map_err(bad)? {
                    up.write(&chunk).await.map_err(|e| match e {
                        gedeon_core::Error::Validation(m) => ApiError::new(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            "too_large",
                            format!("{name} : {m}"),
                        ),
                        other => other.into(),
                    })?;
                }
                form.files.push(Incoming::new(name, up.finish().await?));
            }
            Some("title") => form.title = Some(short_text(part).await?),
            Some("mode") => form.single = short_text(part).await? == "single",
            Some("allow_duplicates") => form.allow_duplicates = short_text(part).await? == "true",
            _ => while part.chunk().await.map_err(bad)?.is_some() {},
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
    Writer(auth): Writer,
    form: Form,
) -> ApiResult<(StatusCode, Json<UploadResult>)> {
    let form = read_form(&s, form).await?;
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
                title_source: None,
                arrival: None,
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
    _: Writer,
    Path(id): Path<Uuid>,
    form: Form,
) -> ApiResult<Json<UploadResult>> {
    let form = read_form(&s, form).await?;
    let ingested =
        documents::add_files(&s.pool, &s.storage, id, form.files, form.allow_duplicates).await?;
    let mut result = UploadResult::default();
    result.absorb(ingested);
    Ok(Json(result))
}

async fn update(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
    Json(upd): Json<Update>,
) -> ApiResult<Json<Detail>> {
    Ok(Json(
        documents::update(&s.pool, &s.storage, id, upd, &auth.actor()).await?,
    ))
}

#[derive(Deserialize)]
struct ConfirmInput {
    /// Values shown by the page: only these are made final. Without them, those in the database.
    #[serde(default)]
    displayed: Option<documents::Displayed>,
}

/// Confirms (F-20): the selected values become final, the document is confirmed. If they are
/// not the displayed ones any more: 409, with the document as it is now (issue #338).
async fn confirm(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
    input: Option<Json<ConfirmInput>>,
) -> ApiResult<Response> {
    let shown = input.as_ref().and_then(|i| i.displayed.as_ref());
    match documents::confirm(&s.pool, &s.storage, id, shown, &auth.actor()).await {
        Ok(_) => Ok(Json(documents::get(&s.pool, id).await?).into_response()),
        Err(gedeon_core::Error::Changed(message)) => {
            let document = documents::get(&s.pool, id).await?;
            Ok((
                StatusCode::CONFLICT,
                Json(json!({ "error": "changed", "message": message, "document": document })),
            )
                .into_response())
        }
        Err(e) => Err(e.into()),
    }
}

/// Titre d'après le modèle (issue #91), demandé sur la fiche : remplace aussi un
/// titre saisi ou importé.
async fn generate_title(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Detail>> {
    gedeon_core::titles::refresh(&s.pool, id, &auth.actor(), true).await?;
    documents::sync_metadata(&s.pool, &s.storage, id).await?;
    Ok(Json(documents::get(&s.pool, id).await?))
}

#[derive(Deserialize)]
struct ConfirmMany {
    ids: Vec<Uuid>,
}

/// Valider en lot depuis la liste.
async fn confirm_many(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Json(req): Json<ConfirmMany>,
) -> ApiResult<Json<documents::ConfirmResult>> {
    Ok(Json(
        documents::confirm_many(&s.pool, &s.storage, &req.ids, &auth.actor()).await?,
    ))
}

/// Renvoyer à classer : le document repasse non confirmé, ses valeurs restent.
async fn unconfirm(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Detail>> {
    documents::unconfirm(&s.pool, &s.storage, id, &auth.actor()).await?;
    Ok(Json(documents::get(&s.pool, id).await?))
}

async fn trash(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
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
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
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

/// Retire le document de son envoi (issue #4).
async fn leave_shipment(
    State(s): State<AppState>,
    _: Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    documents::get(&s.pool, id).await?;
    gedeon_core::shipments::leave(&s.pool, &s.storage, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Vide la corbeille : suppression définitive de tout son contenu (administrateurs).
async fn empty_trash(State(s): State<AppState>, Admin(auth): Admin) -> ApiResult<Json<Value>> {
    let purged = documents::empty_trash(&s.pool, &s.storage).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "trash.emptied",
        None,
        json!({ "purged": purged }),
    )
    .await?;
    Ok(Json(json!({ "purged": purged })))
}

/// Suppression définitive (administrateurs uniquement, depuis la corbeille).
async fn purge(
    State(s): State<AppState>,
    Admin(auth): Admin,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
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
    Writer(auth): Writer,
    Path((id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    // Nom et empreinte du fichier retiré, pour le journal d'audit.
    let (file, _) = documents::file(&s.pool, &s.storage, id, file_id).await?;
    let sha256: String = file.sha256.iter().map(|b| format!("{b:02x}")).collect();
    // Le fichier n'est pas effacé : il part à la corbeille, dans un document à part.
    let trashed =
        organize::remove_file_to_trash(&s.pool, &s.storage, id, file_id, Some(auth.user.id))
            .await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.file_removed",
        Some(&id.to_string()),
        json!({
            "file": file_id,
            "name": file.original_name,
            "sha256": sha256,
            "trashed_document": trashed,
        }),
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
pub(crate) fn disposition(kind: &str, name: &str) -> HeaderValue {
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
    // `version=ocr` : PDF avec couche texte produit par l'OCR. Le chemin est construit
    // par `Storage::file_path`, qui refuse un nom lu en base contenant `/` ou `..`.
    let (path, mime, name, charset) = if q.version.as_deref() == Some("ocr") {
        let (file, path) = documents::ocr_file(&s.pool, &s.storage, id, file_id).await?;
        let ocr = file.ocr_name.unwrap_or_default();
        (path, "application/pdf".to_owned(), ocr, None)
    } else {
        let (file, original) = documents::file(&s.pool, &s.storage, id, file_id).await?;
        (original, file.mime_type, file.stored_name, file.charset)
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
        // Encodage de l'original (UTF-8 ou Windows-1252), trouvé au dépôt (issue #74).
        // Fichier déposé avant son enregistrement : recalculé sur le fichier entier (5 Mo
        // au plus ; au-delà, UTF-8, seul encodage accepté alors).
        let charset = if let Some(c) = charset
            .as_deref()
            .and_then(gedeon_core::plaintext::Charset::parse)
        {
            c
        } else if size <= gedeon_core::plaintext::MAX_BYTES as u64 {
            let bytes = tokio::fs::read(&path)
                .await
                .map_err(gedeon_core::Error::from)?;
            gedeon_core::plaintext::charset(&bytes).unwrap_or(gedeon_core::plaintext::Charset::Utf8)
        } else {
            gedeon_core::plaintext::Charset::Utf8
        };
        format!("text/plain; charset={}", charset.name())
    } else {
        mime.clone()
    };
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(handle));
    let mut res = body.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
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

/// Durée écoulée en millisecondes, pour les journaux de mesure de la recherche (#102).
fn ms(started: std::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// QR de paiement d'une QR-facture lue (issue #107) : le code de la facture redessiné à
/// l'identique (issue #115) ou, si son dessin n'est pas connu, un code au même contenu ;
/// en SVG, croix suisse au centre, à scanner avec l'appli bancaire. Rien n'est modifié ni journalisé.
async fn qr_bill(
    State(s): State<AppState>,
    _auth: Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    let value: Option<Value> =
        sqlx::query_scalar("SELECT extracted->'qr_bill' FROM documents WHERE id = $1")
            .bind(id)
            .fetch_optional(&s.pool)
            .await
            .map_err(gedeon_core::Error::from)?
            .flatten();
    let bill: gedeon_core::qrbill::QrBill = value
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or(gedeon_core::Error::NotFound)?;
    let symbol = gedeon_core::qrbill::payment_symbol(&bill).ok_or(gedeon_core::Error::NotFound)?;
    let svg = payment_svg(&symbol);
    let mut res = svg.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("image/svg+xml"),
    );
    file_security_headers(h, false);
    Ok(res)
}

/// Dessine un QR-code de QR-facture : croix suisse de 7 mm pour un code de 46 mm
/// (directives SIX), marge de 4 modules.
fn payment_svg(symbol: &gedeon_core::qrdraw::Symbol) -> String {
    use std::fmt::Write;
    let n = symbol.width;
    let quiet = 4;
    let size = n + 2 * quiet;
    let mut path = String::new();
    for (i, dark) in symbol.dark.iter().enumerate() {
        if *dark {
            let (x, y) = (i % n + quiet, i / n + quiet);
            let _ = write!(path, "M{x} {y}h1v1h-1z");
        }
    }
    let center = size as f64 / 2.0;
    // Croix : carré blanc de 7/46 du code, carré noir de 6/7 de celui-ci, croix
    // blanche aux proportions du drapeau (bras de 6/32, longueur totale de 20/32).
    let square = |side: f64, fill: &str| {
        format!(
            r#"<rect x="{x:.3}" y="{x:.3}" width="{side:.3}" height="{side:.3}" fill="{fill}"/>"#,
            x = center - side / 2.0
        )
    };
    let outer = n as f64 * 7.0 / 46.0;
    let black = outer * 6.0 / 7.0;
    let (arm, length) = (black * 6.0 / 32.0, black * 20.0 / 32.0);
    let bar = |w: f64, h: f64| {
        format!(
            r##"<rect x="{:.3}" y="{:.3}" width="{w:.3}" height="{h:.3}" fill="#fff"/>"##,
            center - w / 2.0,
            center - h / 2.0
        )
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" shape-rendering="crispEdges"><rect width="{size}" height="{size}" fill="#fff"/><path d="{path}" fill="#000"/>{}{}{}{}</svg>"##,
        square(outer, "#fff"),
        square(black, "#000"),
        bar(length, arm),
        bar(arm, length),
    )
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

/// Miniature d'une page d'un PDF (outil de découpage), produite à la demande.
async fn page_thumbnail(
    State(s): State<AppState>,
    _auth: Auth,
    Path((id, file_id, page)): Path<(Uuid, Uuid, u32)>,
) -> ApiResult<Response> {
    let (file, path) = documents::file(&s.pool, &s.storage, id, file_id).await?;
    let pages = file
        .page_count
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    if file.mime_type != "application/pdf" || page == 0 || page > pages {
        return Err(gedeon_core::Error::NotFound.into());
    }
    let cached = s.storage.page_thumbnail_path(file.id, page);
    if !tokio::fs::try_exists(&cached).await.unwrap_or(false) {
        let slot = s
            .render_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| gedeon_core::Error::NotFound)?;
        if !tokio::fs::try_exists(&cached).await.unwrap_or(false) {
            // Tâche à part : le dossier de travail est supprimé même si le client part.
            let (storage, tools, id) = (s.storage.clone(), s.tools.clone(), file.id);
            tokio::spawn(async move {
                let _slot = slot;
                let work = storage.work_dir().await?;
                let made = tools.page_thumbnail(&work, &path, page as usize, 300).await;
                let stored = match made {
                    Ok(jpg) => storage.put_page_thumbnail(id, page, &jpg).await,
                    Err(e) => Err(e),
                };
                storage.remove_work_dir(&work).await;
                stored
            })
            .await
            .map_err(gedeon_core::Error::from)??;
        }
    }
    let bytes = tokio::fs::read(&cached)
        .await
        .map_err(|_| gedeon_core::Error::NotFound)?;
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    file_security_headers(h, false);
    Ok(res)
}

async fn detach(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path((id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Detail>> {
    let new_id =
        organize::detach_file(&s.pool, &s.storage, id, file_id, Some(auth.user.id)).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.file_detached",
        Some(&id.to_string()),
        json!({ "file_id": file_id, "new_document": new_id }),
    )
    .await?;
    Ok(Json(documents::get(&s.pool, new_id).await?))
}

async fn split(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
    Json(req): Json<organize::SplitRequest>,
) -> ApiResult<Json<organize::SplitResult>> {
    let out = organize::split(&s.pool, &s.storage, &s.tools, id, &req, Some(auth.user.id)).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.split",
        Some(&id.to_string()),
        json!({ "documents": out.documents }),
    )
    .await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct MergeRequest {
    source_ids: Vec<Uuid>,
}

async fn merge(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Path(id): Path<Uuid>,
    Json(req): Json<MergeRequest>,
) -> ApiResult<Json<Detail>> {
    let d = organize::merge(&s.pool, &s.storage, id, &req.source_ids).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.merged",
        Some(&id.to_string()),
        json!({ "sources": req.source_ids }),
    )
    .await?;
    Ok(Json(d))
}

async fn bulk(
    State(s): State<AppState>,
    Writer(auth): Writer,
    Json(req): Json<organize::BulkUpdate>,
) -> ApiResult<Json<organize::BulkResult>> {
    let out = organize::bulk_update(&s.pool, &s.storage, &req, &auth.actor()).await?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "document.bulk_updated",
        None,
        json!({ "count": out.updated, "errors": out.errors.len() }),
    )
    .await?;
    Ok(Json(out))
}

/// Relance le traitement complet (OCR, extraction, suggestions).
async fn reprocess(
    State(s): State<AppState>,
    _: Writer,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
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
    _: Writer,
    Path(id): Path<Uuid>,
    Json(req): Json<LinkRequest>,
) -> ApiResult<StatusCode> {
    documents::link(&s.pool, &s.storage, id, req.document_id, &req.note).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlink(
    State(s): State<AppState>,
    _: Writer,
    Path((id, other)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    documents::unlink(&s.pool, &s.storage, id, other).await?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Téléchargement groupé ----------------------------------------------------

/// Nombre maximal de documents dans une sélection passée par l'URL.
const MAX_SELECTION: usize = 200;

#[derive(Deserialize)]
pub(crate) struct ArchiveQuery {
    #[serde(default)]
    ids: String,
    version: Option<String>,
}

impl ArchiveQuery {
    pub(crate) fn version(&self) -> ApiResult<archive::Version> {
        match self.version.as_deref() {
            None | Some("original") => Ok(archive::Version::Original),
            Some("ocr") => Ok(archive::Version::Ocr),
            Some(_) => {
                Err(gedeon_core::Error::Validation("version : original ou ocr".into()).into())
            }
        }
    }
}

/// `GET /documents/archive?ids=a,b,c&version=original|ocr` : ZIP d'une sélection.
async fn archive_selection(
    State(s): State<AppState>,
    auth: Auth,
    Query(q): Query<ArchiveQuery>,
) -> ApiResult<Response> {
    let version = q.version()?;
    let ids = q
        .ids
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|x| {
            Uuid::parse_str(x).map_err(|_| {
                gedeon_core::Error::Validation("identifiant de document invalide".into())
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if ids.len() > MAX_SELECTION {
        return Err(gedeon_core::Error::Validation(format!(
            "{MAX_SELECTION} documents au plus par téléchargement"
        ))
        .into());
    }
    let name = if ids.len() == 1 {
        documents::get(&s.pool, ids[0]).await?.summary.title
    } else {
        format!("Gedeon {}", chrono::Utc::now().format("%Y-%m-%d"))
    };
    serve_archive(&s, &auth, &ids, version, &name, None).await
}

/// Construit l'archive, l'audite et la sert ; le fichier temporaire est supprimé
/// dès son ouverture (le flux reste lisible jusqu'à la fin).
pub(crate) async fn serve_archive(
    s: &AppState,
    auth: &Auth,
    ids: &[Uuid],
    version: archive::Version,
    name: &str,
    folder: Option<Uuid>,
) -> ApiResult<Response> {
    // Tâche à part, qui garde la place : si le client part, l'archive se termine, puis son
    // dossier est supprimé (issue #143).
    let built = {
        let slot = s
            .render_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| gedeon_core::Error::NotFound)?;
        let (pool, storage, ids) = (s.pool.clone(), s.storage.clone(), ids.to_vec());
        tokio::spawn(async move {
            let _slot = slot;
            archive::build(&pool, &storage, &ids, version).await
        })
        .await
        .map_err(gedeon_core::Error::from)??
    };
    let opened = tokio::fs::File::open(&built.path).await;
    let size = match &opened {
        Ok(f) => f.metadata().await.map(|m| m.len()),
        Err(e) => Err(std::io::Error::new(e.kind(), e.to_string())),
    };
    let (documents, entries) = (built.documents, built.entries);
    drop(built);
    let handle = opened.map_err(gedeon_core::Error::from)?;
    let size = size.map_err(gedeon_core::Error::from)?;
    audit::record(
        &s.pool,
        &auth.actor(),
        "documents.archive",
        folder.map(|f| f.to_string()).as_deref(),
        json!({
            "documents": documents,
            "files": entries,
            "version": if version == archive::Version::Ocr { "ocr" } else { "original" },
        }),
    )
    .await?;
    let file_name = format!("{}.zip", archive::safe_component(name, "Gedeon"));
    let mut res = Body::from_stream(tokio_util::io::ReaderStream::new(handle)).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    h.insert(
        header::CONTENT_DISPOSITION,
        disposition("attachment", &file_name),
    );
    file_security_headers(h, false);
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exemple fictif conforme aux directives SIX.
    const QR_SAMPLE: &str = "SPC\r\n0200\r\n1\r\nCH44 3199 9123 0008 8901 2\r\nS\r\nRobert Schneider AG\r\nRue du Lac\r\n1268\r\n2501\r\nBiel\r\nCH\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n1949.75\r\nCHF\r\nS\r\nPia-Maria Rutschmann-Schnyder\r\nGrosse Marktgasse\r\n28\r\n9400\r\nRorschach\r\nCH\r\nQRR\r\n210000000003139471430009017\r\nOrdre du 15.10.2020\r\nEPD\r\n//S1/10/1234/11/201021/30/102673386/32/7.7/40/0:30\r\n";

    /// Rastérise le SVG produit par `payment_svg` (modules, puis carrés de la croix).
    fn rasterize(svg: &str, scale: u32) -> image::GrayImage {
        let attr = |tag: &str, name: &str| -> f64 {
            let start = tag.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
            tag[start..start + tag[start..].find('"').unwrap()]
                .parse()
                .unwrap()
        };
        let size = svg.split("viewBox=\"0 0 ").nth(1).unwrap();
        let size: u32 = size[..size.find(' ').unwrap()].parse().unwrap();
        let mut img = image::GrayImage::from_pixel(size * scale, size * scale, image::Luma([255]));
        let mut fill = |x: f64, y: f64, w: f64, h: f64, v: u8| {
            let s = f64::from(scale);
            for py in (y * s).round() as u32..((y + h) * s).round() as u32 {
                for px in (x * s).round() as u32..((x + w) * s).round() as u32 {
                    img.put_pixel(px, py, image::Luma([v]));
                }
            }
        };
        let path = svg.split(" d=\"").nth(1).unwrap();
        for m in path[..path.find('"').unwrap()].split('M').skip(1) {
            let xy = m.trim_end_matches("h1v1h-1z");
            let (x, y) = xy.split_once(' ').unwrap();
            fill(x.parse().unwrap(), y.parse().unwrap(), 1.0, 1.0, 0);
        }
        for tag in svg.split("<rect").skip(2) {
            let v = if tag.contains("#000") { 0 } else { 255 };
            fill(
                attr(tag, "x"),
                attr(tag, "y"),
                attr(tag, "width"),
                attr(tag, "height"),
                v,
            );
        }
        img
    }

    #[test]
    fn qr_de_paiement_identique_a_la_facture() {
        let read = gedeon_core::qrbill::parse(QR_SAMPLE).unwrap();
        let svg = payment_svg(&gedeon_core::qrbill::payment_symbol(&read).unwrap());
        assert_eq!(
            svg.matches("<rect").count(),
            5,
            "fond, croix (2 carrés, 2 barres)"
        );
        let bill = gedeon_core::qrbill::decode_luma(rasterize(&svg, 6))
            .expect("le code redessiné, croix comprise, se lit");
        assert_eq!(bill.payload.as_deref(), Some(QR_SAMPLE));
        assert_eq!(bill.creditor.name, "Robert Schneider AG");
        // Code d'un autre émetteur (plus grand, autre masque, autre découpage), lu sur une
        // image avec sa croix : redessiné à l'identique (issue #115).
        let v = qrcode::Version::Normal(15);
        let mut bits = qrcode::bits::Bits::new(v);
        bits.push_byte_data(QR_SAMPLE.as_bytes()).unwrap();
        bits.push_terminator(qrcode::EcLevel::M).unwrap();
        let other = qrcode::QrCode::with_bits(bits, qrcode::EcLevel::M).unwrap();
        let original = payment_svg(&gedeon_core::qrdraw::Symbol {
            width: other.width(),
            dark: other
                .to_colors()
                .iter()
                .map(|c| *c == qrcode::Color::Dark)
                .collect(),
        });
        assert_ne!(original, svg);
        let bill = gedeon_core::qrbill::decode_luma(rasterize(&original, 6)).unwrap();
        assert!(bill.drawing.is_some());
        let again = payment_svg(&gedeon_core::qrbill::payment_symbol(&bill).unwrap());
        assert!(again == original, "même dessin, module pour module");
    }

    #[test]
    fn nom_de_fichier_encode() {
        let h = disposition("inline", "01-Été \"x\".pdf");
        let s = h.to_str().unwrap();
        assert!(s.starts_with("inline; filename=\"01-_t_ _x_.pdf\""), "{s}");
        assert!(
            s.contains("filename*=UTF-8''01-%C3%89t%C3%A9%20%22x%22.pdf"),
            "{s}"
        );
        // Retours à la ligne et points-virgules : neutralisés (pas d'injection d'en-tête).
        let h = disposition("attachment", "a\r\nSet-Cookie: x=1; b.pdf");
        let s = h.to_str().unwrap();
        assert!(!s.contains('\r') && !s.contains('\n'), "{s}");
        assert!(
            s.starts_with("attachment; filename=\"a__Set-Cookie_ x_1_ b.pdf\""),
            "{s}"
        );
    }
}
