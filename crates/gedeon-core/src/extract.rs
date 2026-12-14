//! Extraction du contenu d'un fichier par des outils externes :
//!
//! - PDF : couche texte (`pdftotext`) ; OCR (`ocrmypdf --skip-text`) si elle est absente ;
//! - images : OCR (`tesseract … pdf txt`) produisant aussi un PDF cherchable ;
//! - texte brut, DOCX, ODT : lecture directe ;
//! - vignette de la première page (`pdftoppm`).
//!
//! Chaque outil tourne avec une priorité basse, une durée maximale et un dossier
//! temporaire dédié. Les fichiers traités ne sont jamais exécutés ni interprétés
//! par Gedeon lui-même.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::config::ProcessingConfig;
use crate::{Error, Result};

/// Taille maximale du texte conservé par fichier.
const MAX_TEXT_BYTES: usize = 5 * 1024 * 1024;
/// Taille maximale décompressée lue dans une archive DOCX/ODT.
const MAX_XML_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Tools {
    languages: String,
    timeout: Duration,
    min_chars_per_page: usize,
}

/// Résultat de l'extraction d'un fichier, produit dans le dossier de travail.
#[derive(Debug, Default)]
pub struct Extraction {
    pub text: String,
    /// PDF cherchable produit par l'OCR (à conserver à côté de l'original).
    pub ocr_pdf: Option<PathBuf>,
    /// PDF à utiliser pour la vignette et la recherche de QR-facture.
    pub render_pdf: Option<PathBuf>,
    pub page_count: Option<i32>,
    /// Remarque non bloquante (format sans OCR possible…).
    pub note: Option<String>,
}

impl Tools {
    pub fn new(config: &ProcessingConfig) -> Result<Self> {
        Ok(Self {
            languages: config.languages()?.to_owned(),
            timeout: Duration::from_secs(config.timeout_secs.max(10)),
            min_chars_per_page: config.min_chars_per_page,
        })
    }

    /// Lance un programme avec priorité basse, sans entrée, dans `work`.
    async fn run(&self, work: &Path, program: &str, args: &[&std::ffi::OsStr]) -> Result<Vec<u8>> {
        let mut cmd = Command::new("nice");
        cmd.arg("-n")
            .arg("10")
            .arg(program)
            .args(args)
            .current_dir(work)
            .env("TMPDIR", work)
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Groupe de processus propre : ocrmypdf lance Tesseract, Ghostscript…
            .process_group(0)
            .kill_on_drop(true);
        let child = cmd.spawn().map_err(|e| {
            Error::Processing(format!("{program} introuvable ou non exécutable : {e}"))
        })?;
        let mut group = ProcessGroup(child.id());
        let out = tokio::time::timeout(self.timeout, child.wait_with_output())
            .await
            .map_err(|_| {
                Error::Processing(format!(
                    "{program} : délai de {} s dépassé",
                    self.timeout.as_secs()
                ))
            })??;
        // Terminé normalement : son numéro de groupe peut déjà être réutilisé.
        group.0 = None;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let last: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).collect();
            let tail = last[last.len().saturating_sub(3)..].join(" / ");
            return Err(Error::Processing(format!(
                "{program} a échoué ({}) : {}",
                out.status.code().map_or("signal".into(), |c| c.to_string()),
                tail.chars().take(500).collect::<String>()
            )));
        }
        Ok(out.stdout)
    }

    async fn pdf_text(&self, work: &Path, pdf: &Path) -> Result<String> {
        let out = work.join(format!("text-{}.txt", uuid::Uuid::now_v7()));
        self.run(
            work,
            "pdftotext",
            &[
                "-enc".as_ref(),
                "UTF-8".as_ref(),
                pdf.as_os_str(),
                out.as_os_str(),
            ],
        )
        .await?;
        let text = read_text(&out).await?;
        let _ = tokio::fs::remove_file(&out).await;
        Ok(text)
    }

    pub async fn pdf_pages(&self, work: &Path, pdf: &Path) -> Option<i32> {
        let out = self.run(work, "pdfinfo", &[pdf.as_os_str()]).await.ok()?;
        String::from_utf8_lossy(&out)
            .lines()
            .find_map(|l| l.strip_prefix("Pages:"))
            .and_then(|n| n.trim().parse().ok())
    }

    /// Extrait le contenu d'un fichier. `mime` est le type validé au dépôt.
    pub async fn extract(&self, work: &Path, source: &Path, mime: &str) -> Result<Extraction> {
        match mime {
            "application/pdf" => self.extract_pdf(work, source).await,
            "image/jpeg" | "image/png" | "image/tiff" | "image/webp" => {
                self.extract_image(work, source).await
            }
            "image/heif" => {
                // Photos HEIC (smartphones) : conversion en JPEG, puis OCR comme une image.
                let jpg = self.heic_to_jpeg(work, source).await?;
                self.extract_image(work, &jpg).await
            }
            "text/plain" => Ok(Extraction {
                text: read_text(source).await?,
                ..Default::default()
            }),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
                office_text(source.to_owned(), "word/document.xml", "w:p").await
            }
            "application/vnd.oasis.opendocument.text" => {
                office_text(source.to_owned(), "content.xml", "text:p").await
            }
            _ => Ok(Extraction {
                note: Some("format sans OCR ni aperçu (convertissez-le en JPEG ou PDF)".into()),
                ..Default::default()
            }),
        }
    }

    async fn extract_pdf(&self, work: &Path, source: &Path) -> Result<Extraction> {
        let pages = self.pdf_pages(work, source).await;
        let text = self.pdf_text(work, source).await.unwrap_or_default();
        let chars = text.chars().filter(|c| !c.is_whitespace()).count();
        let per_page = chars / usize::try_from(pages.unwrap_or(1).max(1)).unwrap_or(1);
        if per_page >= self.min_chars_per_page {
            // PDF natif : la couche texte suffit, pas d'OCR.
            return Ok(Extraction {
                text,
                render_pdf: Some(source.to_owned()),
                page_count: pages,
                ..Default::default()
            });
        }
        let out = work.join("ocr.pdf");
        self.run(
            work,
            "ocrmypdf",
            &[
                "--quiet".as_ref(),
                "-l".as_ref(),
                self.languages.as_ref(),
                "--skip-text".as_ref(),
                "--rotate-pages".as_ref(),
                // PDF simple : évite la conversion PDF/A par Ghostscript.
                "--output-type".as_ref(),
                "pdf".as_ref(),
                "--jobs".as_ref(),
                "1".as_ref(),
                source.as_os_str(),
                out.as_os_str(),
            ],
        )
        .await?;
        let text = self.pdf_text(work, &out).await?;
        Ok(Extraction {
            text,
            render_pdf: Some(out.clone()),
            ocr_pdf: Some(out),
            page_count: pages,
            note: None,
        })
    }

    /// Convertit une image HEIC/HEIF (image principale) en JPEG dans le dossier de travail.
    async fn heic_to_jpeg(&self, work: &Path, source: &Path) -> Result<PathBuf> {
        let out = work.join("heic.jpg");
        self.run(
            work,
            "heif-dec",
            &[
                "--quality".as_ref(),
                "92".as_ref(),
                source.as_os_str(),
                out.as_os_str(),
            ],
        )
        .await?;
        if !tokio::fs::try_exists(&out).await? {
            return Err(Error::Processing(
                "conversion HEIC : aucune image produite".into(),
            ));
        }
        Ok(out)
    }

    async fn extract_image(&self, work: &Path, source: &Path) -> Result<Extraction> {
        // Tesseract produit en une passe le PDF cherchable (image + texte) et le texte.
        let base = work.join("ocr");
        self.run(
            work,
            "tesseract",
            &[
                source.as_os_str(),
                base.as_os_str(),
                "-l".as_ref(),
                self.languages.as_ref(),
                "pdf".as_ref(),
                "txt".as_ref(),
            ],
        )
        .await?;
        let pdf = work.join("ocr.pdf");
        let text = read_text(&work.join("ocr.txt")).await?;
        let pages = self.pdf_pages(work, &pdf).await;
        Ok(Extraction {
            text,
            render_pdf: Some(pdf.clone()),
            ocr_pdf: Some(pdf),
            page_count: pages,
            note: None,
        })
    }

    /// Vignette JPEG de la première page (400 px de large au plus).
    pub async fn thumbnail(&self, work: &Path, pdf: &Path) -> Result<PathBuf> {
        self.page_thumbnail(work, pdf, 1, 400).await
    }

    /// Miniature JPEG d'une page (`size` px pour le plus grand côté).
    pub async fn page_thumbnail(
        &self,
        work: &Path,
        pdf: &Path,
        page: usize,
        size: u32,
    ) -> Result<PathBuf> {
        self.page_jpeg(work, pdf, page, size, 75).await
    }

    /// Image JPEG d'une page, `size` pixels au plus sur le grand côté. L'image est
    /// produite à neuf par le rendu : aucune métadonnée de l'original.
    pub async fn page_jpeg(
        &self,
        work: &Path,
        pdf: &Path,
        page: usize,
        size: u32,
        quality: u8,
    ) -> Result<PathBuf> {
        let base = work.join(format!("thumb-{page}-{size}"));
        let page_s = page.to_string();
        let size_s = size.to_string();
        let quality_s = format!("quality={quality}");
        self.run(
            work,
            "pdftoppm",
            &[
                "-jpeg".as_ref(),
                "-jpegopt".as_ref(),
                quality_s.as_ref(),
                "-f".as_ref(),
                page_s.as_ref(),
                "-l".as_ref(),
                page_s.as_ref(),
                "-scale-to".as_ref(),
                size_s.as_ref(),
                "-singlefile".as_ref(),
                pdf.as_os_str(),
                base.as_os_str(),
            ],
        )
        .await?;
        Ok(base.with_extension("jpg"))
    }

    /// Découpe un PDF en morceaux de pages consécutives (`ranges` : bornes incluses,
    /// base 1). Retourne un PDF par morceau, dans l'ordre.
    pub async fn split_pdf(
        &self,
        work: &Path,
        pdf: &Path,
        ranges: &[(usize, usize)],
    ) -> Result<Vec<PathBuf>> {
        let pages_dir = work.join("pages");
        tokio::fs::create_dir_all(&pages_dir).await?;
        let pattern = pages_dir.join("p-%d.pdf");
        self.run(work, "pdfseparate", &[pdf.as_os_str(), pattern.as_os_str()])
            .await?;
        let mut parts = Vec::new();
        for (i, (a, b)) in ranges.iter().enumerate() {
            let out = work.join(format!("part-{}.pdf", i + 1));
            let inputs: Vec<PathBuf> = (*a..=*b)
                .map(|p| pages_dir.join(format!("p-{p}.pdf")))
                .collect();
            if inputs.len() == 1 {
                tokio::fs::copy(&inputs[0], &out).await?;
            } else {
                let mut args: Vec<&std::ffi::OsStr> =
                    inputs.iter().map(|p| p.as_os_str()).collect();
                args.push(out.as_os_str());
                self.run(work, "pdfunite", &args).await?;
            }
            parts.push(out);
        }
        Ok(parts)
    }

    /// Rendu d'une page en niveaux de gris (pour la lecture des QR-codes).
    pub async fn render_page(
        &self,
        work: &Path,
        pdf: &Path,
        page: usize,
        dpi: u32,
    ) -> Result<PathBuf> {
        let base = work.join(format!("page-{page}"));
        let page = page.to_string();
        let dpi = dpi.to_string();
        self.run(
            work,
            "pdftoppm",
            &[
                "-png".as_ref(),
                "-gray".as_ref(),
                "-r".as_ref(),
                dpi.as_ref(),
                "-f".as_ref(),
                page.as_ref(),
                "-l".as_ref(),
                page.as_ref(),
                "-singlefile".as_ref(),
                pdf.as_os_str(),
                base.as_os_str(),
            ],
        )
        .await?;
        Ok(base.with_extension("png"))
    }
}

/// Lit un fichier texte (UTF-8 avec remplacement), tronqué à `MAX_TEXT_BYTES`.
async fn read_text(path: &Path) -> Result<String> {
    let bytes = tokio::fs::read(path).await?;
    let bytes = &bytes[..bytes.len().min(MAX_TEXT_BYTES)];
    Ok(String::from_utf8_lossy(bytes).replace('\0', ""))
}

/// Texte d'un document bureautique (DOCX/ODT) : XML du corps sans les balises,
/// un saut de ligne par paragraphe.
async fn office_text(
    path: PathBuf,
    entry: &'static str,
    paragraph: &'static str,
) -> Result<Extraction> {
    tokio::task::spawn_blocking(move || -> Result<Extraction> {
        let file = std::fs::File::open(&path)?;
        let mut zip = zip::ZipArchive::new(file)
            .map_err(|e| Error::Processing(format!("archive illisible : {e}")))?;
        let mut xml = String::new();
        zip.by_name(entry)
            .map_err(|e| Error::Processing(format!("{entry} absent : {e}")))?
            .take(MAX_XML_BYTES)
            .read_to_string(&mut xml)?;
        Ok(Extraction {
            text: xml_to_text(&xml, paragraph),
            ..Default::default()
        })
    })
    .await?
}

fn xml_to_text(xml: &str, paragraph: &str) -> String {
    let close = format!("</{paragraph}>");
    let mut out = String::with_capacity(xml.len() / 4);
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start..start + end + 1];
        // Nom de l'élément, sans attributs.
        let element = tag[1..]
            .trim_end_matches('>')
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        if tag == close || matches!(element, "w:br" | "w:cr" | "text:line-break") {
            out.push('\n');
        } else if element == "text:tab" || matches!(tag, "<w:tab/>" | "<w:tab>") {
            // `<w:tab w:pos=…/>` (avec attributs) définit un taquet, pas une tabulation.
            out.push('\t');
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    let decoded = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    decoded.chars().take(MAX_TEXT_BYTES).collect()
}

/// Tue tout le groupe d'un outil externe, sous-processus compris, s'il est
/// abandonné (délai dépassé, tâche annulée).
struct ProcessGroup(Option<u32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        let Some(pid) = self.0.and_then(|p| i32::try_from(p).ok()) else {
            return;
        };
        // ESRCH : le groupe est déjà vide.
        let _ = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(pid),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn delai_depasse_tue_les_sous_processus() {
        let work = tempfile::tempdir().unwrap();
        let tools = Tools {
            languages: "fra".into(),
            timeout: Duration::from_millis(500),
            min_chars_per_page: 0,
        };
        // Le shell lance un sous-processus qui écrirait un témoin après 2 s.
        let marker = work.path().join("temoin");
        let script = format!("(sleep 2; touch '{}') & sleep 30", marker.display());
        let err = tools
            .run(work.path(), "sh", &["-c".as_ref(), script.as_ref()])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("délai"), "{err}");
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(
            !marker.exists(),
            "sous-processus encore en vie après le délai"
        );
    }

    #[test]
    fn texte_bureautique() {
        let xml = r#"<w:document><w:body><w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t>Facture n° 12</w:t></w:r></w:p><w:p><w:r><w:t>Total &amp; TVA</w:t><w:tab/><w:t>12.50</w:t></w:r></w:p></w:body></w:document>"#;
        assert_eq!(
            xml_to_text(xml, "w:p"),
            "Facture n° 12\nTotal & TVA\t12.50\n"
        );
    }

    #[test]
    fn langues_validees() {
        let mut c = ProcessingConfig::default();
        assert!(Tools::new(&c).is_ok());
        c.ocr_languages = "fra+deu".into();
        assert!(Tools::new(&c).is_ok());
        c.ocr_languages = "fra --tesseract-config x".into();
        assert!(Tools::new(&c).is_err());
        c.ocr_languages = "fra++eng".into();
        assert!(Tools::new(&c).is_err());
    }
}
