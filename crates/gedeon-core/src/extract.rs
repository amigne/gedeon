//! Extraction du contenu d'un fichier par des outils externes :
//!
//! - PDF : couche texte (`pdftotext`) ; OCR (`ocrmypdf --skip-text`) si elle est absente ;
//! - images : OCR (`tesseract … pdf txt`) produisant aussi un PDF cherchable ;
//! - texte brut : lecture directe et rendu PDF par Gedeon (`plaintext`) ;
//! - DOCX, ODT : lecture directe ;
//! - vignette de la première page (`pdftoppm`).
//!
//! Chaque outil tourne avec une priorité basse, une durée maximale, une mémoire
//! et un temps de calcul plafonnés (`prlimit`) et un dossier temporaire dédié.
//! Les images trop grandes sont refusées avant tout décodage (`imagesize`). Les
//! fichiers traités ne sont jamais exécutés ni interprétés par Gedeon lui-même.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::config::ProcessingConfig;
use crate::rendering::PageFormat;
use crate::{Error, Result, imagesize};

/// Taille maximale du texte conservé par fichier.
const MAX_TEXT_BYTES: usize = 5 * 1024 * 1024;
/// Taille maximale décompressée lue dans une archive DOCX/ODT.
const MAX_XML_BYTES: u64 = 20 * 1024 * 1024;
/// Sortie d'un outil gardée en mémoire : début de la sortie standard, fin de la sortie
/// d'erreur. Le reste est lu et jeté (issue #189).
const MAX_STDOUT_BYTES: usize = 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
/// Mémoire maximale de chaque processus d'un outil externe (2 Gio), appliquée par
/// `prlimit --data` (RLIMIT_DATA) : tas, `mmap` anonymes inscriptibles. Une image ou
/// une page piégée fait échouer l'outil au lieu d'épuiser la mémoire de l'hôte.
///
/// RLIMIT_DATA plutôt que RLIMIT_AS : la limite d'espace d'adressage compte aussi
/// les réservations jamais utilisées (arènes de 64 Mio de la glibc par fil
/// d'exécution, piles, bibliothèques et modèles projetés en mémoire par Python,
/// Tesseract ou Ghostscript), ce qui ferait échouer des traitements ordinaires
/// sans mieux protéger l'hôte. La limite `mem_limit` du conteneur (compose.yaml)
/// reste le dernier rempart.
const TOOL_MEMORY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Rendu pour la QR-facture : nombre maximal de pixels. Une page A4 à 250 dpi en
/// compte 6 millions, une page A3 12 millions : leur rendu est inchangé ; une
/// `MediaBox` de plusieurs mètres est rendue à une résolution réduite.
const MAX_RENDER_PIXELS: f64 = 16_000_000.0;
/// Rendu QR sans taille de page connue : plus grand côté en pixels.
const RENDER_FALLBACK_SIDE: u32 = 4000;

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

    /// Commande d'un outil externe : limites de ressources (`prlimit`, hérité par
    /// les sous-processus), puis priorité basse (`nice`), sans entrée, dans `work`.
    /// Le plafond de calcul (RLIMIT_CPU) vaut le délai : un processus qui
    /// échapperait au groupe tué après le délai s'arrête quand même.
    fn command(&self, work: &Path, program: &str, args: &[&std::ffi::OsStr]) -> Command {
        let mut cmd = Command::new("prlimit");
        cmd.arg(format!("--data={TOOL_MEMORY_BYTES}"))
            .arg(format!("--cpu={}", self.timeout.as_secs().max(1)))
            .arg("--")
            .arg("nice")
            .arg("-n")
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
        cmd
    }

    /// Lance un programme sous les limites de [`Self::command`].
    async fn run(&self, work: &Path, program: &str, args: &[&std::ffi::OsStr]) -> Result<Vec<u8>> {
        let mut child = self.command(work, program, args).spawn().map_err(|e| {
            Error::Processing(format!(
                "prlimit (util-linux) introuvable ou non exécutable, {program} non lancé : {e}"
            ))
        })?;
        let mut group = ProcessGroup(child.id());
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let finished = async {
            tokio::try_join!(
                child.wait(),
                read_bounded(stdout, MAX_STDOUT_BYTES, false),
                read_bounded(stderr, MAX_STDERR_BYTES, true),
            )
        };
        let (status, stdout, stderr) = tokio::time::timeout(self.timeout, finished)
            .await
            .map_err(|_| {
                Error::Processing(format!(
                    "{program} : délai de {} s dépassé",
                    self.timeout.as_secs()
                ))
            })??;
        // Terminé normalement : son numéro de groupe peut déjà être réutilisé.
        group.0 = None;
        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr);
            let last: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).collect();
            let tail = last[last.len().saturating_sub(3)..].join(" / ");
            return Err(Error::Processing(format!(
                "{program} a échoué ({}) : {}",
                status.code().map_or("signal".into(), |c| c.to_string()),
                tail.chars().take(500).collect::<String>()
            )));
        }
        Ok(stdout)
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

    /// Extrait le contenu d'un fichier. `mime` est le type validé au dépôt ; `format`,
    /// celui des pages que Gedeon produit lui-même (fichiers texte).
    pub async fn extract(
        &self,
        work: &Path,
        source: &Path,
        mime: &str,
        format: PageFormat,
    ) -> Result<Extraction> {
        match mime {
            "application/pdf" => self.extract_pdf(work, source).await,
            "image/jpeg" | "image/png" | "image/tiff" | "image/webp" => {
                // Dimensions lues dans l'en-tête : une image géante est refusée
                // avant que Tesseract ne la décode.
                imagesize::check(source, mime).await?;
                self.extract_image(work, source).await
            }
            "image/heif" => {
                // Photos HEIC (smartphones) : conversion en JPEG, puis OCR comme une image.
                imagesize::check(source, mime).await?;
                let jpg = self.heic_to_jpeg(work, source).await?;
                imagesize::check(&jpg, "image/jpeg").await?;
                self.extract_image(work, &jpg).await
            }
            "text/plain" => self.extract_plain_text(work, source, format).await,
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

    /// Texte brut : le contenu lui-même (UTF-8 ou Windows-1252, normalisé en UTF-8),
    /// sans OCR, et son rendu PDF pour l'aperçu, la vignette et l'archive. Le rendu est
    /// écrit par Gedeon (`plaintext`) : aucun outil externe.
    async fn extract_plain_text(
        &self,
        work: &Path,
        source: &Path,
        format: PageFormat,
    ) -> Result<Extraction> {
        use tokio::io::AsyncReadExt;
        let mut bytes = Vec::new();
        tokio::fs::File::open(source)
            .await?
            .take(crate::plaintext::MAX_BYTES as u64)
            .read_to_end(&mut bytes)
            .await?;
        let (text, rendered) = tokio::task::spawn_blocking(move || {
            let text = crate::plaintext::decode(&bytes);
            let rendered = crate::plaintext::render_pdf(&text, format);
            (text, rendered)
        })
        .await?;
        let pdf = work.join("texte.pdf");
        tokio::fs::write(&pdf, &rendered.pdf).await?;
        Ok(Extraction {
            text,
            render_pdf: Some(pdf.clone()),
            ocr_pdf: Some(pdf),
            page_count: i32::try_from(rendered.pages).ok(),
            note: rendered
                .truncated
                .then(|| "aperçu PDF tronqué : texte complet dans l'original".into()),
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
                "-cropbox".as_ref(),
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

    /// Taille d'une page en points (1/72 de pouce), d'après `pdfinfo`.
    async fn page_size(&self, work: &Path, pdf: &Path, page: usize) -> Option<(f64, f64)> {
        let page_s = page.to_string();
        let out = self
            .run(
                work,
                "pdfinfo",
                &[
                    "-f".as_ref(),
                    page_s.as_ref(),
                    "-l".as_ref(),
                    page_s.as_ref(),
                    pdf.as_os_str(),
                ],
            )
            .await
            .ok()?;
        parse_page_size(&String::from_utf8_lossy(&out))
    }

    /// Rendu d'une page en niveaux de gris (pour la lecture des QR-codes), à `dpi`
    /// au plus : la résolution est réduite pour une page démesurée (voir
    /// [`render_resolution`]).
    pub async fn render_page(
        &self,
        work: &Path,
        pdf: &Path,
        page: usize,
        dpi: u32,
    ) -> Result<PathBuf> {
        let base = work.join(format!("page-{page}"));
        let (flag, value) = match render_resolution(self.page_size(work, pdf, page).await, dpi) {
            Resolution::Dpi(d) => ("-r", d.to_string()),
            Resolution::ScaleTo(s) => ("-scale-to", s.to_string()),
        };
        let page = page.to_string();
        self.run(
            work,
            "pdftoppm",
            &[
                "-png".as_ref(),
                "-gray".as_ref(),
                // Boîte mesurée par `pdfinfo` (CropBox) : sans cette option, pdftoppm
                // rend la MediaBox, qui peut être bien plus grande et déjouer le
                // plafond de pixels (issue #72).
                "-cropbox".as_ref(),
                flag.as_ref(),
                value.as_ref(),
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

/// Résolution du rendu d'une page.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Resolution {
    Dpi(u32),
    /// Plus grand côté, en pixels (taille de page inconnue).
    ScaleTo(u32),
}

/// Résolution du rendu d'une page de `size` points : `dpi`, réduite si l'image
/// dépasserait [`MAX_RENDER_PIXELS`] ; sans taille connue, côté borné.
fn render_resolution(size: Option<(f64, f64)>, dpi: u32) -> Resolution {
    let Some((w, h)) = size.filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
    else {
        return Resolution::ScaleTo(RENDER_FALLBACK_SIDE);
    };
    // Pixels à `dpi` : (w / 72 × dpi) × (h / 72 × dpi).
    let inches = (w / 72.0) * (h / 72.0);
    let max_dpi = (MAX_RENDER_PIXELS / inches).sqrt().floor();
    if f64::from(dpi) <= max_dpi {
        Resolution::Dpi(dpi)
    } else if max_dpi >= 1.0 {
        // Inférieur à `dpi` : la conversion ne déborde pas.
        Resolution::Dpi(max_dpi as u32)
    } else {
        // Page démesurée même à 1 dpi : plus grand côté borné.
        Resolution::ScaleTo(RENDER_FALLBACK_SIDE)
    }
}

/// Taille de page lue dans la sortie de `pdfinfo` (`Page    3 size: 595.28 x 841.89 pts…`).
fn parse_page_size(out: &str) -> Option<(f64, f64)> {
    let line = out
        .lines()
        .find(|l| l.starts_with("Page") && l.contains("size:"))?;
    let mut it = line.split_once("size:")?.1.split_whitespace();
    let w = it.next()?.parse().ok()?;
    (it.next()? == "x").then_some(())?;
    let h = it.next()?.parse().ok()?;
    Some((w, h))
}

/// Lit un fichier texte (UTF-8 avec remplacement), tronqué à `MAX_TEXT_BYTES`.
async fn read_text(path: &Path) -> Result<String> {
    use tokio::io::AsyncReadExt;
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await?
        .take(MAX_TEXT_BYTES as u64)
        .read_to_end(&mut bytes)
        .await?;
    Ok(String::from_utf8_lossy(&bytes).replace('\0', ""))
}

/// Lit un tube jusqu'au bout, pour ne jamais bloquer l'outil, en ne gardant que `max`
/// octets : les derniers (`tail`) ou les premiers.
async fn read_bounded(
    pipe: Option<impl tokio::io::AsyncRead + Unpin>,
    max: usize,
    tail: bool,
) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut kept = Vec::new();
    let Some(mut pipe) = pipe else {
        return Ok(kept);
    };
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if tail {
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > 2 * max {
                kept.drain(..kept.len() - max);
            }
        } else {
            let room = max - kept.len();
            kept.extend_from_slice(&buf[..n.min(room)]);
        }
    }
    if kept.len() > max {
        kept.drain(..kept.len() - max);
    }
    Ok(kept)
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

    /// Sortie d'un outil : lue jusqu'au bout, gardée en partie seulement (#189).
    #[tokio::test]
    async fn sortie_d_outil_plafonnee() {
        let data: Vec<u8> = (0..500_000u32).map(|i| (i % 251) as u8).collect();
        let head = read_bounded(Some(&data[..]), 1000, false).await.unwrap();
        assert_eq!(head, data[..1000]);
        let tail = read_bounded(Some(&data[..]), 1000, true).await.unwrap();
        assert_eq!(tail, data[data.len() - 1000..]);
        let small = read_bounded(Some(&data[..10]), 1000, true).await.unwrap();
        assert_eq!(small, data[..10]);
        assert!(
            read_bounded(None::<&[u8]>, 10, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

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

    fn tools() -> Tools {
        Tools {
            languages: "fra".into(),
            timeout: Duration::from_secs(900),
            min_chars_per_page: 0,
        }
    }

    #[test]
    fn outils_lances_sous_prlimit() {
        let cmd = tools().command(Path::new("/tmp"), "tesseract", &["image.png".as_ref()]);
        let cmd = cmd.as_std();
        assert_eq!(cmd.get_program(), "prlimit");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                "--data=2147483648",
                "--cpu=900",
                "--",
                "nice",
                "-n",
                "10",
                "tesseract",
                "image.png"
            ]
        );
    }

    #[tokio::test]
    async fn limites_appliquees_aux_outils() {
        let work = tempfile::tempdir().unwrap();
        // `ulimit` donne la mémoire en Kio et le temps de calcul en secondes.
        let out = tools()
            .run(
                work.path(),
                "sh",
                &["-c".as_ref(), "ulimit -d; ulimit -t".as_ref()],
            )
            .await
            .unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "2097152\n900\n");
        // Une allocation de 3 Gio échoue au lieu d'épuiser la mémoire.
        let err = tools()
            .run(
                work.path(),
                "python3",
                &["-c".as_ref(), "b = bytearray(3 * 1024 ** 3)".as_ref()],
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("MemoryError"), "{err}");
    }

    #[test]
    fn rendu_qr_borne() {
        // A4 et A3 : 250 dpi comme avant.
        let a4 = Some((595.276, 841.89));
        assert_eq!(render_resolution(a4, 250), Resolution::Dpi(250));
        assert_eq!(
            render_resolution(Some((841.89, 1190.55)), 250),
            Resolution::Dpi(250)
        );
        // MediaBox de 5 m × 5 m : résolution réduite, image sous le plafond.
        let giant = (14_173.0, 14_173.0);
        let Resolution::Dpi(dpi) = render_resolution(Some(giant), 250) else {
            panic!("résolution attendue");
        };
        let side = giant.0 / 72.0 * f64::from(dpi);
        assert!(dpi < 250 && side * side <= MAX_RENDER_PIXELS, "{dpi}");
        // Taille inconnue, absurde ou démesurée même à 1 dpi : côté borné.
        for size in [
            None,
            Some((0.0, 10.0)),
            Some((f64::NAN, 1.0)),
            Some((1e9, 1e9)),
        ] {
            assert_eq!(
                render_resolution(size, 250),
                Resolution::ScaleTo(RENDER_FALLBACK_SIDE)
            );
        }
        let out = "Producer:       x\nPages:          3\nPage    2 size: 595.276 x 841.89 pts (A4)\nPage    2 rot:  0\n";
        assert_eq!(parse_page_size(out), Some((595.276, 841.89)));
        assert_eq!(
            parse_page_size("Page size: 612 x 792 pts (letter)"),
            Some((612.0, 792.0))
        );
        assert_eq!(parse_page_size("Pages: 2"), None);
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
