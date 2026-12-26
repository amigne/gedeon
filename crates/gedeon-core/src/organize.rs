//! Réorganisation des documents : découpage (F-21), détachement d'un fichier,
//! fusion (F-22) et modification en lot (F-25).
//!
//! Les fichiers sont toujours copiés vers leur nouveau document avant toute
//! suppression : une erreur en cours de route ne fait jamais perdre de fichier.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::ai::reread;
use crate::documents::{self, Incoming, IngestOptions, Update};
use crate::extract::Tools;
use crate::folders;
use crate::jobs;
use crate::shipments;
use crate::storage::Storage;
use crate::titles;
use crate::{Error, Result};

fn deserialize_some<'de, D, T>(d: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// Crée un document à partir d'un fichier existant (copié).
async fn new_document_from(
    pool: &PgPool,
    storage: &Storage,
    incoming: Incoming,
    // Titre et son origine (issue #91).
    (title, title_source): (String, titles::Source),
    source: &str,
    created_by: Option<Uuid>,
) -> Result<Uuid> {
    let ingested = documents::ingest(
        pool,
        storage,
        vec![incoming],
        IngestOptions {
            title: Some(&title),
            source,
            created_by,
            allow_duplicates: true,
            priority: jobs::PRIORITY_INTERACTIVE,
            title_source: Some(title_source),
            arrival: None,
        },
    )
    .await?;
    match (ingested.document, ingested.rejected.first()) {
        (Some(d), _) => Ok(d.summary.id),
        (None, Some(r)) => Err(Error::Validation(format!("{} : {}", r.name, r.reason))),
        (None, None) => Err(Error::Validation("aucun document créé".into())),
    }
}

// --- Découpage --------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SplitRequest {
    /// Le document est coupé après chacune de ces pages (base 1).
    pub after_pages: Vec<usize>,
}

#[derive(Debug, Serialize)]
pub struct SplitResult {
    pub documents: Vec<Uuid>,
}

/// Bornes des morceaux à partir des coupures (`after_pages`) et du nombre de pages.
pub fn ranges(after_pages: &[usize], page_count: usize) -> Result<Vec<(usize, usize)>> {
    let mut cuts: Vec<usize> = after_pages.to_vec();
    cuts.sort_unstable();
    cuts.dedup();
    if cuts.is_empty() {
        return Err(Error::Validation("indiquez au moins une coupure".into()));
    }
    if cuts.iter().any(|&c| c == 0 || c >= page_count) {
        return Err(Error::Validation("coupure hors du document".into()));
    }
    let mut out = Vec::with_capacity(cuts.len() + 1);
    let mut start = 1;
    for c in cuts {
        out.push((start, c));
        start = c + 1;
    }
    out.push((start, page_count));
    Ok(out)
}

/// Découpe un document PDF d'un seul fichier en plusieurs documents. L'original
/// part à la corbeille (restaurable).
pub async fn split(
    pool: &PgPool,
    storage: &Storage,
    tools: &Tools,
    id: Uuid,
    req: &SplitRequest,
    created_by: Option<Uuid>,
) -> Result<SplitResult> {
    let doc = documents::get(pool, id).await?;
    if doc.summary.deleted_at.is_some() {
        return Err(Error::Validation(
            "le document est dans la corbeille".into(),
        ));
    }
    let [file] = doc.files.as_slice() else {
        return Err(Error::Validation(
            "le découpage porte sur un document d'un seul fichier : détachez d'abord les autres fichiers".into(),
        ));
    };
    if file.mime_type != "application/pdf" {
        return Err(Error::Validation(
            "seuls les PDF peuvent être découpés".into(),
        ));
    }
    let source = storage.file_path(&doc.storage_path, &file.stored_name)?;
    if storage.sha256(&source).await?.as_slice() != file.sha256.as_slice() {
        return Err(documents::altered(&file.original_name));
    }
    let work = storage.work_dir().await?;
    let mut created = Vec::new();
    let result = async {
        let pages = match file.page_count {
            Some(n) => usize::try_from(n).unwrap_or(0),
            None => tools
                .pdf_pages(&work, &source)
                .await
                .map_or(0, |n| usize::try_from(n).unwrap_or(0)),
        };
        let ranges = ranges(&req.after_pages, pages)?;
        // Titre des morceaux : celui de l'original numéroté ; un titre tiré du fichier
        // ou généré reste remplaçable par le modèle (issue #91).
        let split_source = match titles::Source::parse(&doc.title_source) {
            Some(titles::Source::File | titles::Source::Generated) => titles::Source::File,
            Some(titles::Source::Import) => titles::Source::Import,
            _ => titles::Source::User,
        };
        let parts = tools.split_pdf(&work, &source, &ranges).await?;
        let reread: serde_json::Value =
            sqlx::query_scalar("SELECT reread FROM document_files WHERE id = $1")
                .bind(file.id)
                .fetch_one(pool)
                .await?;
        let n = parts.len();
        for (i, (part, (a, b))) in parts.iter().zip(&ranges).enumerate() {
            let pages = if a == b {
                format!("page-{a}")
            } else {
                format!("pages-{a}-{b}")
            };
            let name = format!("{}-{pages}.pdf", stem(&file.original_name));
            let title: String = format!("{} ({}/{n})", doc.summary.title, i + 1)
                .chars()
                .take(300)
                .collect();
            created.push(
                new_document_from(
                    pool,
                    storage,
                    Incoming::new(name, storage.stage_copy(part).await?)
                        .with_reread(reread_range(&reread, *a, *b)),
                    (title, split_source),
                    "split",
                    created_by,
                )
                .await?,
            );
        }
        // Les morceaux d'un même scan forment un envoi (celui de l'original s'il en a un).
        match doc.shipment_id {
            Some(_) => shipments::join(pool, storage, id, &created).await?,
            None => {
                shipments::group(pool, storage, &created).await?;
            }
        }
        documents::trash(pool, storage, id).await
    }
    .await;
    storage.remove_work_dir(&work).await;
    if let Err(e) = result {
        // Tout ou rien : les morceaux déjà créés sont effacés (issue #182).
        if original_kept(pool, id, &e).await {
            for part in created {
                documents::discard_created(pool, storage, part).await;
            }
            let _ = shipments::cleanup(pool, storage).await;
        }
        return Err(e);
    }
    Ok(SplitResult { documents: created })
}

/// Après une découpe en échec : l'original est-il resté tel quel ? Non s'il est parti à la
/// corbeille avant l'erreur, s'il n'existe plus, ou si la base ne répond pas : les morceaux
/// sont alors gardés.
async fn original_kept(pool: &PgPool, id: Uuid, e: &Error) -> bool {
    let trashed: std::result::Result<Option<bool>, _> =
        sqlx::query_scalar("SELECT deleted_at IS NOT NULL FROM documents WHERE id = $1")
            .bind(id)
            .fetch_optional(pool)
            .await;
    match trashed {
        Ok(Some(false)) => true,
        // Mis à la corbeille par quelqu'un d'autre (autre découpe simultanée…).
        Ok(Some(true)) => matches!(e, Error::NotFound),
        Ok(None) | Err(_) => false,
    }
}

/// Pages relues d'un morceau (`a` à `b`, base 1), renumérotées à partir de 1.
fn reread_range(reread: &serde_json::Value, a: usize, b: usize) -> serde_json::Value {
    reread
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(page, text)| {
            let page: usize = page.parse().ok()?;
            (a..=b)
                .contains(&page)
                .then(|| ((page - a + 1).to_string(), text.clone()))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

// --- Détachement d'un fichier --------------------------------------------------------

/// Fait d'un fichier d'un document multi-fichiers un document à part.
pub async fn detach_file(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    file_id: Uuid,
    created_by: Option<Uuid>,
) -> Result<Uuid> {
    let doc = documents::get(pool, id).await?;
    if doc.summary.deleted_at.is_some() {
        return Err(Error::Validation(
            "le document est dans la corbeille".into(),
        ));
    }
    let file = doc
        .files
        .iter()
        .find(|f| f.id == file_id)
        .ok_or(Error::NotFound)?;
    if doc.files.len() < 2 {
        return Err(Error::Validation("le document n'a qu'un fichier".into()));
    }
    let title = stem(&file.original_name).replace(['_', '-'], " ");
    let title = if title.trim().is_empty() {
        doc.summary.title.clone()
    } else {
        title
    };
    let new_id = new_document_from(
        pool,
        storage,
        Incoming::copy_of(pool, storage, &doc.storage_path, file).await?,
        (title, titles::Source::File),
        "detach",
        created_by,
    )
    .await?;
    if let Err(e) = documents::remove_file(pool, storage, id, file_id).await {
        // Retrait refusé (retrait simultané d'un autre fichier, dernier fichier) : la
        // copie ne doit pas rester comme un document de plus (issue #176). Mais si le
        // fichier a quitté le document avant l'erreur, elle est le seul exemplaire.
        let refused = matches!(e, Error::Validation(_));
        if refused || still_there(pool, id, file_id).await {
            documents::discard_created(pool, storage, new_id).await;
        }
        return Err(e);
    }
    // Reçu avec le document d'origine : même envoi.
    shipments::join(pool, storage, id, &[new_id]).await?;
    Ok(new_id)
}

/// Le fichier est-il toujours dans ce document ? Non, si la base ne répond pas.
async fn still_there(pool: &PgPool, id: Uuid, file_id: Uuid) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM document_files WHERE id = $1 AND document_id = $2)",
    )
    .bind(file_id)
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap_or(false)
}

/// Retire un fichier d'un document sans l'effacer (issue #65) : il devient un
/// document à part, placé aussitôt dans la corbeille. Seule la purge (vidage de la
/// corbeille, administrateurs) l'efface du disque ; un éditeur ne peut donc pas
/// effacer définitivement du contenu en fusionnant puis en retirant des fichiers.
/// Retourne le document créé dans la corbeille.
pub async fn remove_file_to_trash(
    pool: &PgPool,
    storage: &Storage,
    id: Uuid,
    file_id: Uuid,
    removed_by: Option<Uuid>,
) -> Result<Uuid> {
    let new_id = detach_file(pool, storage, id, file_id, removed_by).await?;
    documents::trash(pool, storage, new_id).await?;
    Ok(new_id)
}

// --- Fusion -----------------------------------------------------------------------

/// Réunit les fichiers de `sources` dans `target` ; étiquettes, dossiers et notes
/// sont repris, puis les documents sources sont supprimés.
pub async fn merge(
    pool: &PgPool,
    storage: &Storage,
    target: Uuid,
    sources: &[Uuid],
) -> Result<documents::Detail> {
    if sources.len() > MAX_BULK {
        return Err(Error::Validation(format!(
            "fusion : {MAX_BULK} documents au plus"
        )));
    }
    let mut seen = Vec::new();
    for s in sources {
        if *s == target || seen.contains(s) {
            return Err(Error::Validation(
                "liste de documents à fusionner invalide".into(),
            ));
        }
        seen.push(*s);
    }
    if sources.is_empty() {
        return Err(Error::Validation(
            "choisissez au moins un document à fusionner".into(),
        ));
    }
    let target_doc = documents::get(pool, target).await?;
    if target_doc.summary.deleted_at.is_some() {
        return Err(Error::Validation(
            "le document cible est dans la corbeille".into(),
        ));
    }
    let mut docs = Vec::new();
    for s in sources {
        let d = documents::get(pool, *s).await?;
        if d.summary.deleted_at.is_some() {
            return Err(Error::Validation(format!(
                "« {} » est dans la corbeille",
                d.summary.title
            )));
        }
        docs.push(d);
    }

    // Copies préparées hors verrou (des centaines de Mo peut-être), puis contrôlées.
    let mut merged = Vec::with_capacity(docs.len());
    for d in &docs {
        let mut copies = Vec::with_capacity(d.files.len());
        for f in &d.files {
            copies.push(Incoming::copy_of(pool, storage, &d.storage_path, f).await?);
        }
        merged.push((d.summary.id, copies));
    }

    // Tout ou rien : fichiers, étiquettes, dossiers, notes et suppression des sources.
    let rel_dir = target_doc.storage_path.as_str();
    let mut placed = Vec::new();
    let mut deleted = Vec::new();
    let mut tx = pool.begin().await?;
    let done = merge_locked(
        &mut tx,
        storage,
        (target, rel_dir),
        merged,
        &mut placed,
        &mut deleted,
    )
    .await;
    let done = match done {
        Ok(()) => tx.commit().await.map_err(Error::from),
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        }
    };
    if let Err(e) = done {
        for id in sources {
            documents::undo_delete(pool, storage, *id).await;
        }
        documents::discard_placed(pool, storage, target, rel_dir, &placed).await;
        return Err(e);
    }
    for d in deleted {
        d.finish(storage).await;
    }
    // Envois réduits à un seul document : dissous.
    shipments::cleanup(pool, storage).await?;
    documents::sync_metadata(pool, storage, target).await?;
    documents::get(pool, target).await
}

/// Fusion proprement dite. Les documents sont verrouillés, puis relus : ce qui a été
/// modifié depuis le début de la demande est pris en compte, ou la fait refuser (#211).
async fn merge_locked(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    storage: &Storage,
    (target, rel_dir): (Uuid, &str),
    merged: Vec<(Uuid, Vec<Incoming>)>,
    placed: &mut Vec<String>,
    deleted: &mut Vec<documents::Deleted>,
) -> Result<()> {
    let sources: Vec<Uuid> = merged.iter().map(|(id, _)| *id).collect();
    // Toujours dans le même ordre : deux fusions croisées ne se bloquent pas.
    sqlx::query("SELECT 1 FROM documents WHERE id = $1 OR id = ANY($2) ORDER BY id FOR UPDATE")
        .bind(target)
        .bind(&sources)
        .execute(&mut **tx)
        .await?;
    let target_doc = documents::Locked::read(tx, target).await?;
    reread::none_running(tx, target, &sources).await?;
    let mut docs = Vec::with_capacity(sources.len());
    for (id, copies) in merged {
        let d = documents::Locked::read(tx, id).await?;
        let before = reread::page_total(tx, target).await?;
        let files = documents::append_copies(
            tx,
            storage,
            (target, rel_dir),
            (id, &d.title),
            copies,
            placed,
        )
        .await?;
        reread::hand_over(tx, (id, target), &files, before).await?;
        docs.push(d);
    }

    // Les étiquettes reprises deviennent des valeurs finales de la cible (fusion demandée
    // par un humain, F-64).
    let mut merged_tags: Vec<(crate::candidates::Key, crate::candidates::Val)> = Vec::new();
    for t in docs.iter().flat_map(|d| &d.tag_ids) {
        let key = crate::candidates::Key::Tag(*t);
        if !target_doc.tag_ids.contains(t) && !merged_tags.iter().any(|(k, _)| *k == key) {
            merged_tags.push((key, crate::candidates::Val::Tag(true)));
        }
    }
    crate::candidates::add_human(tx, target, &merged_tags, None, "merge").await?;
    sqlx::query(
        "INSERT INTO document_tags (document_id, tag_id)
         SELECT $1, tag_id FROM document_tags WHERE document_id = ANY($2) ON CONFLICT DO NOTHING",
    )
    .bind(target)
    .bind(&sources)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO folder_documents (folder_id, document_id, position)
         SELECT folder_id, $1, position FROM folder_documents WHERE document_id = ANY($2)
         ON CONFLICT DO NOTHING",
    )
    .bind(target)
    .bind(&sources)
    .execute(&mut **tx)
    .await?;
    // Identifiants d'origine (migration) et liens libres des sources : repris par la cible.
    sqlx::query("UPDATE document_external_refs SET document_id = $1 WHERE document_id = ANY($2)")
        .bind(target)
        .bind(&sources)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO document_links (a_id, b_id, note)
         SELECT least(o, $1), greatest(o, $1), note FROM (
             SELECT CASE WHEN a_id = ANY($2) THEN b_id ELSE a_id END AS o, note
             FROM document_links WHERE a_id = ANY($2) OR b_id = ANY($2)
         ) l
         WHERE o <> $1 AND NOT (o = ANY($2))
         ON CONFLICT (a_id, b_id) DO NOTHING",
    )
    .bind(target)
    .bind(&sources)
    .execute(&mut **tx)
    .await?;
    let extra: Vec<String> = docs
        .iter()
        .filter(|d| !d.notes.trim().is_empty())
        .map(|d| format!("[{}] {}", d.title, d.notes.trim()))
        .collect();
    if !extra.is_empty() {
        let notes = [target_doc.notes.trim().to_owned()]
            .into_iter()
            .chain(extra)
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        sqlx::query("UPDATE documents SET notes = $2 WHERE id = $1")
            .bind(target)
            .bind(notes)
            .execute(&mut **tx)
            .await?;
    }
    // Leurs fichiers sont désormais dans la cible.
    for s in &sources {
        deleted.push(documents::delete_locked(tx, storage, *s).await?);
    }
    Ok(())
}

// --- Modification en lot -------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BulkUpdate {
    pub ids: Vec<Uuid>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub category_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub correspondent_id: Option<Option<Uuid>>,
    #[serde(default)]
    pub add_tag_ids: Vec<Uuid>,
    #[serde(default)]
    pub remove_tag_ids: Vec<Uuid>,
    /// Ajoute les documents à ce dossier.
    pub folder_id: Option<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct BulkError {
    pub id: Uuid,
    pub title: String,
    pub message: String,
}

#[derive(Debug, Default, Serialize)]
pub struct BulkResult {
    pub updated: usize,
    pub errors: Vec<BulkError>,
}

pub const MAX_BULK: usize = 500;

/// Applique les mêmes modifications à chaque document (F-25) : les valeurs appliquées
/// deviennent finales pour ces champs, sans valider les documents. Un document refusé
/// n'empêche pas les autres.
pub async fn bulk_update(
    pool: &PgPool,
    storage: &Storage,
    req: &BulkUpdate,
    actor: &crate::audit::Actor,
) -> Result<BulkResult> {
    if req.ids.is_empty() || req.ids.len() > MAX_BULK {
        return Err(Error::Validation(format!(
            "sélection : 1 à {MAX_BULK} documents"
        )));
    }
    documents::check_tag_count(&[&req.add_tag_ids, &req.remove_tag_ids])?;
    let mut out = BulkResult::default();
    let mut updated = Vec::with_capacity(req.ids.len());
    for id in &req.ids {
        let upd = Update {
            category_id: req.category_id,
            correspondent_id: req.correspondent_id,
            add_tag_ids: req.add_tag_ids.clone(),
            remove_tag_ids: req.remove_tag_ids.clone(),
            ..Default::default()
        };
        match documents::update(pool, storage, *id, upd, actor).await {
            Ok(_) => {
                out.updated += 1;
                updated.push(*id);
            }
            Err(Error::NotFound) => {}
            Err(Error::Validation(message)) => {
                let title: String = sqlx::query_scalar("SELECT title FROM documents WHERE id = $1")
                    .bind(id)
                    .fetch_optional(pool)
                    .await?
                    .unwrap_or_default();
                out.errors.push(BulkError {
                    id: *id,
                    title,
                    message,
                });
            }
            Err(e) => return Err(e),
        }
    }
    if let Some(folder) = req.folder_id {
        // Seuls les documents effectivement modifiés rejoignent le dossier.
        folders::add_documents(pool, storage, folder, &updated).await?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_relues_d_un_morceau() {
        let all = serde_json::json!({ "1": "un", "3": "trois", "4": "quatre" });
        assert_eq!(
            reread_range(&all, 3, 5),
            serde_json::json!({ "1": "trois", "2": "quatre" })
        );
        assert_eq!(reread_range(&all, 2, 2), serde_json::json!({}));
    }

    #[test]
    fn bornes_des_morceaux() {
        assert_eq!(ranges(&[2], 5).unwrap(), vec![(1, 2), (3, 5)]);
        assert_eq!(ranges(&[4, 1, 4], 5).unwrap(), vec![(1, 1), (2, 4), (5, 5)]);
        assert!(ranges(&[], 5).is_err());
        assert!(ranges(&[5], 5).is_err());
        assert!(ranges(&[0], 5).is_err());
    }
}
