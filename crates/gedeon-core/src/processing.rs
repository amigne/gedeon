//! Traitement d'un document par le worker : extraction du texte (OCR si besoin),
//! vignettes, date, QR-facture, suggestions de classement.

use chrono::Utc;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::ai::{self, Ai};
use crate::config::ProcessingConfig;
use crate::documents::{self, Detail, DocumentFile};
use crate::extract::Tools;
use crate::jobs::{self, Job};
use crate::qrbill::{self, QrBill};
use crate::storage::Storage;
use crate::{Error, Result, candidates, dates, quality, semantic, suggest};

/// Résolution du rendu des pages pour la lecture des QR-codes.
const QR_DPI: u32 = 250;

pub struct Processor {
    pool: PgPool,
    storage: Storage,
    tools: Tools,
    /// Classification par l'IA (absente : les tâches correspondantes sont ignorées).
    ai: Option<Ai>,
}

/// Nom de la version OCR (ou du rendu PDF d'un fichier texte) :
/// `01-facture.pdf` → `01-facture.ocr.pdf`.
pub fn ocr_name(stored_name: &str) -> String {
    let stem = stored_name.rsplit_once('.').map_or(stored_name, |(s, _)| s);
    format!("{stem}.ocr.pdf")
}

impl Processor {
    pub fn new(pool: PgPool, storage: Storage, config: &ProcessingConfig) -> Result<Self> {
        Ok(Self {
            pool,
            storage,
            tools: Tools::new(config)?,
            ai: None,
        })
    }

    pub fn with_ai(mut self, ai: Ai) -> Self {
        self.ai = Some(ai);
        self
    }

    pub async fn run(&self, job: &Job) -> Result<()> {
        match (job.kind.as_str(), job.document_id) {
            (jobs::PROCESS_DOCUMENT, Some(id)) => self.process_document(id, job.priority).await,
            (jobs::AI_CLASSIFY, Some(id)) => match &self.ai {
                Some(ai) => {
                    if let Err(e) = ai.run_job(&self.pool, id).await {
                        // Dernier essai échoué : échec définitif, l'état se calcule
                        // sans l'IA.
                        if job.attempts >= job.max_attempts {
                            sqlx::query("UPDATE documents SET ai_pending = false WHERE id = $1")
                                .bind(id)
                                .execute(&self.pool)
                                .await?;
                            candidates::recompute(&self.pool, &self.storage, id).await?;
                        }
                        return Err(e);
                    }
                    candidates::recompute(&self.pool, &self.storage, id).await
                }
                None => Ok(()),
            },
            (jobs::AI_REREAD, Some(id)) => match &self.ai {
                Some(ai) => {
                    ai.run_reread(&self.pool, &self.storage, &self.tools, id)
                        .await?;
                    candidates::recompute(&self.pool, &self.storage, id).await
                }
                None => Ok(()),
            },
            (jobs::REAPPLY_RULES, Some(id)) => {
                if suggest::refresh(&self.pool, id).await? {
                    candidates::recompute(&self.pool, &self.storage, id).await?;
                }
                Ok(())
            }
            (jobs::RECOMPUTE, Some(id)) => {
                candidates::recompute(&self.pool, &self.storage, id).await
            }
            (jobs::GENERATE_TITLE, Some(id)) => {
                if crate::titles::refresh(&self.pool, id, &crate::audit::Actor::default(), false)
                    .await?
                {
                    documents::sync_metadata(&self.pool, &self.storage, id).await?;
                }
                Ok(())
            }
            (jobs::SYNC_METADATA, Some(id)) => {
                match documents::sync_metadata(&self.pool, &self.storage, id).await {
                    Err(Error::NotFound) => Ok(()),
                    r => r,
                }
            }
            (kind, _) => Err(Error::Processing(format!("type de tâche inconnu : {kind}"))),
        }
    }

    /// `priority` : celle de la tâche, transmise à la proposition de l'IA qui suit.
    pub async fn process_document(&self, id: Uuid, priority: i16) -> Result<()> {
        let doc = match documents::get(&self.pool, id).await {
            Ok(d) => d,
            // Document purgé entre-temps : rien à faire.
            Err(Error::NotFound) => return Ok(()),
            Err(e) => return Err(e),
        };
        if doc.summary.deleted_at.is_some() {
            return Ok(());
        }

        let mut errors = Vec::new();
        for f in &doc.files {
            if f.processed_at.is_some() && f.process_error.is_none() {
                continue;
            }
            if let Err(e) = self.process_file(&doc, f).await {
                tracing::warn!(document = %id, fichier = %f.stored_name, erreur = %e, "traitement d'un fichier");
                errors.push(format!("{} : {e}", f.original_name));
                sqlx::query("UPDATE document_files SET process_error = $2, processed_at = now() WHERE id = $1")
                    .bind(f.id)
                    .bind(e.to_string().chars().take(1000).collect::<String>())
                    .execute(&self.pool)
                    .await?;
            }
        }

        // Synthèse au niveau du document (pages relues par l'IA et validées comprises).
        let files: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
            "SELECT text_content, mime_type, stored_name, ocr_name FROM document_files
             WHERE document_id = $1 ORDER BY position",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let content = documents::effective_content(&self.pool, id).await?;

        let mut qr: Option<QrBill> = None;
        // Section de paiement repérée, mais aucun code lu (issue #136).
        let mut qr_unread = false;
        for (text, mime, stored, ocr) in &files {
            let pdf = match (ocr, mime.as_str()) {
                // Rendu d'un fichier texte : aucune image où lire un QR-code.
                (_, "text/plain") => continue,
                (Some(o), _) => o,
                (None, "application/pdf") => stored,
                _ => continue,
            };
            if let Some(found) = self.find_qr_bill(&doc.storage_path, pdf, text).await {
                qr = Some(found);
                qr_unread = false;
                break;
            }
            qr_unread |= qrbill::has_payment_part(text);
        }
        if qr_unread {
            tracing::warn!(document = %id, "section de paiement repérée, mais aucun QR-code de facture lu");
        }

        let today = Utc::now().date_naive();
        let found_dates = dates::find_dates(&content, today);
        let extracted = json!({
            "qr_bill": qr,
            "qr_unread": qr_unread,
            "dates": found_dates.iter().take(5).map(|f| f.date).collect::<Vec<_>>(),
        });
        sqlx::query(
            "UPDATE documents SET content = $2, extracted = $3, read_quality = $4 WHERE id = $1",
        )
        .bind(id)
        .bind(&content)
        .bind(extracted)
        .bind(quality::score(&content))
        .execute(&self.pool)
        .await?;
        // Candidats de Gedeon (F-64) ; un document confirmé n'en reçoit plus.
        if suggest::refresh(&self.pool, id).await? {
            // Documents semblables (vecteurs déjà calculés, texte inchangé).
            semantic::apply_neighbor_suggestions(&self.pool, id).await?;
        }
        // Proposition de l'IA : mise en file si besoin.
        ai::after_processing(&self.pool, id, priority).await?;
        // Valeur retenue et état (metadata.json compris).
        candidates::recompute(&self.pool, &self.storage, id).await?;

        if errors.is_empty() {
            Ok(())
        } else {
            Err(Error::Processing(errors.join(" ; ")))
        }
    }

    async fn process_file(&self, doc: &Detail, f: &DocumentFile) -> Result<()> {
        let work = self.storage.work_dir().await?;
        let result = self.process_file_in(&work, doc, f).await;
        self.storage.remove_work_dir(&work).await;
        result
    }

    async fn process_file_in(
        &self,
        work: &std::path::Path,
        doc: &Detail,
        f: &DocumentFile,
    ) -> Result<()> {
        let rel = &doc.storage_path;
        let source = self.storage.file_path(rel, &f.stored_name)?;
        let format = crate::rendering::settings(&self.pool).await?.page_format;
        let ex = self
            .tools
            .extract(work, &source, &f.mime_type, format)
            .await?;

        // Version OCR (ou rendu PDF d'un texte) rangée à côté de l'original (l'original
        // n'est jamais modifié).
        let mut render = ex.render_pdf.clone();
        let new_ocr = match &ex.ocr_pdf {
            Some(tmp) => {
                let name = ocr_name(&f.stored_name);
                self.storage.put_derived(tmp, rel, &name).await?;
                render = Some(self.storage.file_path(rel, &name)?);
                Some(name)
            }
            None => None,
        };
        let has_thumbnail = match &render {
            Some(pdf) => match self.tools.thumbnail(work, pdf).await {
                Ok(jpg) => self.storage.put_thumbnail(f.id, &jpg).await.is_ok(),
                Err(e) => {
                    tracing::warn!(fichier = %f.stored_name, erreur = %e, "vignette");
                    false
                }
            },
            None => {
                self.storage.remove_thumbnail(f.id).await;
                false
            }
        };

        // Une extraction vide ne remplace pas un texte existant (texte OCR importé
        // d'un autre logiciel, par exemple) : mieux vaut un texte imparfait que rien.
        sqlx::query(
            "UPDATE document_files SET text_content = CASE WHEN $2 = '' THEN text_content ELSE $2 END,
                    ocr_name = $3, page_count = $4,
                    has_thumbnail = $5, processed_at = now(), process_error = NULL
             WHERE id = $1",
        )
        .bind(f.id)
        .bind(&ex.text)
        .bind(&new_ocr)
        .bind(ex.page_count)
        .bind(has_thumbnail)
        .execute(&self.pool)
        .await?;
        // Ancienne version : supprimée une fois la nouvelle enregistrée. Dans l'autre sens,
        // un arrêt entre les deux laisse en base un fichier absent du disque (issue #205).
        if let Some(old) = f
            .ocr_name
            .as_deref()
            .filter(|o| Some(*o) != new_ocr.as_deref())
            && let Err(e) = self.storage.remove_file(rel, old).await
        {
            tracing::warn!(fichier = old, erreur = %e, "ancienne version OCR non supprimée");
        }
        Ok(())
    }

    /// Cherche une QR-facture sur les pages qui mentionnent une section de paiement.
    async fn find_qr_bill(&self, rel: &str, pdf_name: &str, text: &str) -> Option<QrBill> {
        let pages = qrbill::candidate_pages(text);
        if pages.is_empty() {
            return None;
        }
        let pdf = self.storage.file_path(rel, pdf_name).ok()?;
        let work = self.storage.work_dir().await.ok()?;
        let mut found = None;
        for page in pages {
            let png = match self.tools.render_page(&work, &pdf, page, QR_DPI).await {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(fichier = pdf_name, page, erreur = %e, "rendu pour QR-code");
                    continue;
                }
            };
            found = tokio::task::spawn_blocking(move || qrbill::decode_image(&png))
                .await
                .ok()
                .flatten();
            if found.is_some() {
                break;
            }
        }
        self.storage.remove_work_dir(&work).await;
        found
    }
}

/// Remet un document en traitement complet (après modification des règles, par exemple).
pub async fn reprocess(pool: &PgPool, id: Uuid) -> Result<()> {
    let n = sqlx::query("UPDATE document_files SET processed_at = NULL, process_error = NULL WHERE document_id = $1")
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(Error::NotFound);
    }
    jobs::enqueue(pool, jobs::PROCESS_DOCUMENT, id, jobs::PRIORITY_INTERACTIVE).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_des_versions_ocr() {
        assert_eq!(ocr_name("01-facture.pdf"), "01-facture.ocr.pdf");
        assert_eq!(ocr_name("02-photo.jpg"), "02-photo.ocr.pdf");
    }
}
