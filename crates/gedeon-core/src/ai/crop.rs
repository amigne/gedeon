//! Préparation des pages envoyées pour relecture : recadrage sur le contenu,
//! contraste renforcé si l'impression est pâle, puis réduction.
//!
//! Un petit ticket scanné sur une page entière, réduit d'un coup à la taille
//! envoyée, n'a plus que des caractères de quelques pixels : le modèle n'a rien à
//! lire. La page est donc rendue plus finement, recadrée, puis seulement réduite.
//! L'image produite est encodée à neuf : aucune métadonnée.

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageFormat};

use crate::{Error, Result};

/// Écart minimal de luminance avec le fond pour qu'un pixel compte comme contenu.
const MIN_CONTRAST: u8 = 32;
/// Part des pixels de contenu écartés de chaque côté (poussières, bords du scan).
const OUTLIER_SHARE: f64 = 0.002;
/// Encre plus claire que ce niveau : impression pâle, contraste renforcé.
const PALE_INK: u8 = 110;
/// Encre encore plus claire : avertissement avant l'envoi.
const VERY_PALE_INK: u8 = 190;
/// Recadrage seulement si le contenu laisse au moins cette part de la page.
const CROP_BELOW: f64 = 0.9;

/// Page préparée et remarques à montrer avant l'envoi.
#[derive(Debug)]
pub struct Prepared {
    pub jpeg: Vec<u8>,
    /// Ce qui a été fait (recadrage, contraste).
    pub notes: Vec<String>,
    /// Ce qui risque de faire échouer la lecture.
    pub warnings: Vec<String>,
}

/// Prépare une page rendue (JPEG) : `max_side` pixels au plus sur le grand côté.
/// `min_side` : taille du contenu, en pixels du rendu, sous laquelle il est jugé très
/// petit.
pub fn prepare(rendered: &[u8], max_side: u32, min_side: u32, quality: u8) -> Result<Prepared> {
    let img = image::load_from_memory_with_format(rendered, ImageFormat::Jpeg)
        .map_err(|e| Error::Processing(format!("image de la page illisible : {e}")))?;
    let gray = img.to_luma8();
    let (w, h) = gray.dimensions();
    let mut notes = Vec::new();
    let mut warnings = Vec::new();

    let bg = percentile(&histogram(gray.pixels().map(|p| p.0[0])), 0.9);
    let threshold = bg.saturating_sub(MIN_CONTRAST.max(bg / 6));
    let Some(bbox) = content_box(&gray, threshold) else {
        warnings.push("aucun contenu détecté : page blanche ou très pâle ?".into());
        return Ok(Prepared {
            jpeg: encode(&shrink(img, max_side), quality)?,
            notes,
            warnings,
        });
    };

    // Marge autour du contenu, pour ne pas couper un caractère.
    let margin = (bbox.w.max(bbox.h) / 50).max(8);
    let x = bbox.x.saturating_sub(margin);
    let y = bbox.y.saturating_sub(margin);
    let cw = (bbox.x + bbox.w + margin).min(w) - x;
    let ch = (bbox.y + bbox.h + margin).min(h) - y;
    let mut page = if f64::from(cw) * f64::from(ch) < CROP_BELOW * f64::from(w) * f64::from(h) {
        notes.push("recadrée sur le contenu".into());
        img.crop_imm(x, y, cw, ch)
    } else {
        img
    };
    if cw.max(ch) < min_side {
        warnings.push("contenu très petit : la lecture risque d'échouer".into());
    }

    // Encre : niveau médian des pixels de contenu.
    let cropped = page.to_luma8();
    let ink_hist = histogram(cropped.pixels().map(|p| p.0[0]).filter(|&v| v <= threshold));
    let ink = percentile(&ink_hist, 0.5);
    if ink > PALE_INK && bg > ink {
        notes.push("impression pâle : contraste renforcé".into());
        if ink > VERY_PALE_INK {
            warnings.push("impression très pâle : la lecture risque d'échouer".into());
        }
        page = DynamicImage::ImageLuma8(stretch(cropped, ink, bg));
    }

    Ok(Prepared {
        jpeg: encode(&shrink(page, max_side), quality)?,
        notes,
        warnings,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Box {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn histogram(values: impl Iterator<Item = u8>) -> [u64; 256] {
    let mut h = [0u64; 256];
    for v in values {
        h[usize::from(v)] += 1;
    }
    h
}

/// Niveau sous lequel se trouve la part `q` des valeurs (0 si aucune).
fn percentile(h: &[u64; 256], q: f64) -> u8 {
    let total: u64 = h.iter().sum();
    let target = (total as f64 * q).ceil() as u64;
    let mut seen = 0;
    for (v, n) in h.iter().enumerate() {
        seen += n;
        if seen >= target.max(1) {
            return u8::try_from(v).unwrap_or(u8::MAX);
        }
    }
    0
}

/// Cadre des pixels plus sombres que `threshold`, sans les plus isolés de chaque côté.
fn content_box(gray: &GrayImage, threshold: u8) -> Option<Box> {
    let (w, h) = gray.dimensions();
    let mut cols = vec![0u64; w as usize];
    let mut rows = vec![0u64; h as usize];
    for (x, y, p) in gray.enumerate_pixels() {
        if p.0[0] <= threshold {
            cols[x as usize] += 1;
            rows[y as usize] += 1;
        }
    }
    let total: u64 = cols.iter().sum();
    if total == 0 {
        return None;
    }
    let (x0, x1) = span(&cols, total)?;
    let (y0, y1) = span(&rows, total)?;
    Some(Box {
        x: x0,
        y: y0,
        w: x1 - x0 + 1,
        h: y1 - y0 + 1,
    })
}

/// Premier et dernier indices au-delà de la part écartée de chaque côté.
fn span(counts: &[u64], total: u64) -> Option<(u32, u32)> {
    let cut = (total as f64 * OUTLIER_SHARE) as u64;
    let mut acc = 0;
    let start = counts.iter().position(|&n| {
        acc += n;
        acc > cut
    })?;
    let mut acc = 0;
    let end = counts.len()
        - 1
        - counts.iter().rev().position(|&n| {
            acc += n;
            acc > cut
        })?;
    Some((
        u32::try_from(start).ok()?,
        u32::try_from(end.max(start)).ok()?,
    ))
}

/// Étire les niveaux de gris : l'encre (médiane) devient noire, le fond blanc.
fn stretch(mut img: GrayImage, ink: u8, bg: u8) -> GrayImage {
    let (lo, hi) = (f32::from(ink), f32::from(bg));
    let range = (hi - lo).max(1.0);
    for p in img.pixels_mut() {
        let v = (f32::from(p.0[0]) - lo) / range * 255.0;
        p.0[0] = v.clamp(0.0, 255.0) as u8;
    }
    img
}

/// Réduit l'image à `max_side` pixels au plus sur le grand côté, sans jamais l'agrandir.
fn shrink(img: DynamicImage, max_side: u32) -> DynamicImage {
    if img.width().max(img.height()) <= max_side {
        img
    } else {
        img.resize(max_side, max_side, FilterType::CatmullRom)
    }
}

fn encode(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let img = match img {
        DynamicImage::ImageLuma8(_) => img.clone(),
        other => DynamicImage::ImageRgb8(other.to_rgb8()),
    };
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&img)
        .map_err(|e| Error::Processing(format!("encodage de l'image de la page : {e}")))?;
    Ok(out)
}

/// Page de test : fond `bg`, rectangles de « texte » de niveau `ink`.
#[cfg(any(test, feature = "testing"))]
pub fn test_page(w: u32, h: u32, bg: u8, ink: u8, blocks: &[(u32, u32, u32, u32)]) -> Vec<u8> {
    let img = GrayImage::from_fn(w, h, |x, y| {
        let inside = blocks.iter().any(|&(bx, by, bw, bh)| {
            // Lignes de texte : une ligne de pixels sur trois.
            x >= bx && x < bx + bw && y >= by && y < by + bh && (y - by) % 3 == 0
        });
        image::Luma([if inside { ink } else { bg }])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&DynamicImage::ImageLuma8(img))
        .expect("encodage JPEG");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(jpeg: &[u8]) -> (u32, u32) {
        let img = image::load_from_memory(jpeg).unwrap();
        (img.width(), img.height())
    }

    #[test]
    fn petit_ticket_pale_recadre_et_contraste() {
        // Page A4 rendue à 4704 px ; ticket pâle dans un tiers de la largeur, en haut.
        let page = test_page(3326, 4704, 250, 175, &[(200, 300, 1000, 1400)]);
        let p = prepare(&page, 1568, 784, 85).unwrap();
        let (w, h) = size(&p.jpeg);
        assert!(w.max(h) <= 1568);
        // Le ticket occupe l'essentiel de l'image envoyée (et non plus un tiers).
        let img = image::load_from_memory(&p.jpeg).unwrap().to_luma8();
        let bbox = content_box(&img, 128).expect("contenu");
        assert!(f64::from(bbox.w) > 0.85 * f64::from(w), "{bbox:?} sur {w}");
        assert!(f64::from(bbox.h) > 0.85 * f64::from(h), "{bbox:?} sur {h}");
        // Contraste étiré : l'encre est désormais sombre.
        assert!(img.pixels().any(|q| q.0[0] < 60));
        assert_eq!(
            p.notes,
            [
                "recadrée sur le contenu",
                "impression pâle : contraste renforcé"
            ]
        );
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    }

    #[test]
    fn page_pleine_ni_recadree_ni_agrandie() {
        let page = test_page(800, 1100, 255, 20, &[(30, 30, 740, 1040)]);
        let p = prepare(&page, 1568, 784, 85).unwrap();
        assert_eq!(size(&p.jpeg), (800, 1100));
        assert!(p.notes.is_empty(), "{:?}", p.notes);
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn poussieres_ignorees() {
        // Contenu au centre, deux points isolés dans les coins.
        let page = test_page(
            2000,
            2000,
            250,
            20,
            &[(700, 700, 600, 600), (5, 5, 3, 3), (1990, 1990, 3, 3)],
        );
        let gray = image::load_from_memory(&page).unwrap().to_luma8();
        let b = content_box(&gray, 200).unwrap();
        assert!(b.x > 600 && b.y > 600 && b.x + b.w < 1400, "{b:?}");
    }

    #[test]
    fn page_blanche_et_contenu_minuscule_signales() {
        let blank = test_page(1000, 1400, 252, 252, &[]);
        let p = prepare(&blank, 1568, 784, 85).unwrap();
        assert!(p.warnings[0].contains("aucun contenu"));
        let tiny = test_page(3326, 4704, 250, 30, &[(100, 100, 300, 200)]);
        let p = prepare(&tiny, 1568, 784, 85).unwrap();
        assert!(
            p.warnings.iter().any(|w| w.contains("très petit")),
            "{:?}",
            p.warnings
        );
    }
}
