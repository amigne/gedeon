//! Dimensions d'une image lues dans son en-tête, sans la décoder.
//!
//! Une image de quelques Ko peut déclarer 20 000 × 20 000 pixels : Tesseract
//! (Leptonica) ou libheif alloueraient alors plusieurs Go pour la décoder. Les
//! dimensions sont donc vérifiées avant tout décodage par un outil externe, et
//! l'image est refusée au-delà de [`MAX_IMAGE_PIXELS`].
//!
//! PNG et JPEG passent par le crate `image` (lecture de l'en-tête seulement) ;
//! TIFF, WebP et HEIF sont lus ici, sans dépendance supplémentaire. Pour les
//! formats à plusieurs images (pages TIFF, éléments HEIF), la plus grande compte.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// Nombre maximal de pixels d'une image confiée à un outil externe (100 Mpx).
pub const MAX_IMAGE_PIXELS: u64 = 100_000_000;

/// Nombre maximal de pages TIFF examinées (au-delà : fichier refusé).
const MAX_TIFF_PAGES: usize = 10_000;
/// Taille maximale de la boîte `meta` d'un HEIF lue en mémoire.
const MAX_HEIF_META: u64 = 16 * 1024 * 1024;

/// Vérifie qu'une image de type `mime` ne dépasse pas [`MAX_IMAGE_PIXELS`].
/// Une image dont l'en-tête est illisible est refusée elle aussi.
pub async fn check(path: &Path, mime: &str) -> Result<()> {
    let path: PathBuf = path.to_owned();
    let mime = mime.to_owned();
    let (w, h) = tokio::task::spawn_blocking(move || dimensions(&path, &mime)).await??;
    check_size(w, h)
}

/// Refuse des dimensions au-delà du plafond, avec un message pour l'utilisateur.
pub fn check_size(width: u64, height: u64) -> Result<()> {
    let pixels = width.saturating_mul(height);
    if pixels > MAX_IMAGE_PIXELS {
        return Err(Error::Processing(format!(
            "image trop grande ({width} × {height} pixels, {} Mpx) : au-delà de {} Mpx, \
             elle n'est pas analysée ; réduisez sa résolution puis déposez-la de nouveau",
            pixels / 1_000_000,
            MAX_IMAGE_PIXELS / 1_000_000
        )));
    }
    Ok(())
}

/// Dimensions (largeur, hauteur) de la plus grande image du fichier.
pub fn dimensions(path: &Path, mime: &str) -> Result<(u64, u64)> {
    let found = match mime {
        "image/png" | "image/jpeg" => image::ImageReader::open(path)?
            .with_guessed_format()?
            .into_dimensions()
            .ok()
            .map(|(w, h)| (u64::from(w), u64::from(h))),
        "image/tiff" => tiff(&mut File::open(path)?)?,
        "image/webp" => webp(&read_head(path, 30)?),
        "image/heif" => heif(&mut File::open(path)?)?,
        _ => None,
    };
    found.ok_or_else(|| {
        Error::Processing("image illisible : dimensions absentes de l'en-tête".into())
    })
}

fn read_head(path: &Path, len: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    File::open(path)?.take(len).read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_at<R: Read + Seek>(r: &mut R, offset: u64, len: usize) -> Option<Vec<u8>> {
    r.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0; len];
    r.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn larger(a: Option<(u64, u64)>, b: (u64, u64)) -> Option<(u64, u64)> {
    match a {
        Some(a) if a.0.saturating_mul(a.1) >= b.0.saturating_mul(b.1) => Some(a),
        _ => Some(b),
    }
}

/// WebP : en-tête `VP8 ` (avec perte), `VP8L` (sans perte) ou `VP8X` (étendu).
fn webp(b: &[u8]) -> Option<(u64, u64)> {
    if b.len() < 30 || &b[0..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return None;
    }
    let d = &b[20..];
    let u16le = |i: usize| u64::from(u16::from_le_bytes([d[i], d[i + 1]]));
    let u24le = |i: usize| u64::from(u32::from_le_bytes([d[i], d[i + 1], d[i + 2], 0]));
    match &b[12..16] {
        b"VP8 " if d[3..6] == [0x9d, 0x01, 0x2a] => Some((u16le(6) & 0x3fff, u16le(8) & 0x3fff)),
        b"VP8L" if d[0] == 0x2f => {
            let bits = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
            Some((
                u64::from(bits & 0x3fff) + 1,
                u64::from((bits >> 14) & 0x3fff) + 1,
            ))
        }
        b"VP8X" => Some((u24le(4) + 1, u24le(7) + 1)),
        _ => None,
    }
}

/// TIFF (classique ou BigTIFF) : balises ImageWidth et ImageLength de chaque page.
fn tiff<R: Read + Seek>(r: &mut R) -> Result<Option<(u64, u64)>> {
    let Some(head) = read_at(r, 0, 16) else {
        return Ok(None);
    };
    let le = match &head[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Ok(None),
    };
    let u16_ = |b: &[u8]| {
        let a = [b[0], b[1]];
        u64::from(if le {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        })
    };
    let u32_ = |b: &[u8]| {
        let a = [b[0], b[1], b[2], b[3]];
        u64::from(if le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    };
    let u64_ = |b: &[u8]| {
        let a: [u8; 8] = b[..8].try_into().unwrap_or_default();
        if le {
            u64::from_le_bytes(a)
        } else {
            u64::from_be_bytes(a)
        }
    };
    // Classique : compteurs 16 bits, entrées de 12 octets ; BigTIFF : 64 bits, 20 octets.
    let (big, mut next) = match u16_(&head[2..]) {
        42 => (false, u32_(&head[4..])),
        43 => (true, u64_(&head[8..])),
        _ => return Ok(None),
    };
    let (count_len, entry_len, offset_len): (u64, usize, usize) =
        if big { (8, 20, 8) } else { (2, 12, 4) };
    let mut seen = std::collections::HashSet::new();
    let mut best = None;
    while next != 0 {
        if !seen.insert(next) || seen.len() > MAX_TIFF_PAGES {
            return Err(Error::Processing(
                "image TIFF illisible : chaîne de pages invalide".into(),
            ));
        }
        let Some(c) = read_at(r, next, usize::from(big) * 6 + 2) else {
            return Ok(None);
        };
        let count = if big { u64_(&c) } else { u16_(&c) };
        let len = usize::try_from(count)
            .ok()
            .and_then(|n| n.checked_mul(entry_len))
            .filter(|&n| n <= 20 * 65_535)
            .ok_or_else(|| Error::Processing("image TIFF illisible".into()))?;
        let Some(entries) = read_at(r, next.saturating_add(count_len), len + offset_len) else {
            return Ok(None);
        };
        let unreadable = || {
            Error::Processing(
                "image TIFF illisible : largeur ou hauteur d'une page absente ou invalide".into(),
            )
        };
        let (mut w, mut h) = (None, None);
        for e in entries[..len].chunks_exact(entry_len) {
            let tag = u16_(e);
            if tag != 256 && tag != 257 {
                continue;
            }
            let count = if big { u64_(&e[4..]) } else { u32_(&e[4..]) };
            let value = &e[if big { 12 } else { 8 }..];
            // Tout type entier accepté par libtiff (issue #73), valeur unique : BYTE (1),
            // SHORT (3), LONG (4), SBYTE (6), SSHORT (8), SLONG (9), IFD (13), LONG8
            // (16), SLONG8 (17), IFD8 (18). Les types signés négatifs sont refusés.
            let v = match (count, u16_(&e[2..])) {
                (1, 1) => Some(u64::from(value[0])),
                (1, 6) => u64::try_from(i8::from_ne_bytes([value[0]])).ok(),
                (1, 3) => Some(u16_(value)),
                (1, 8) => u64::try_from(u16_(value) as u16 as i16).ok(),
                (1, 4 | 13) => Some(u32_(value)),
                (1, 9) => u64::try_from(u32_(value) as u32 as i32).ok(),
                (1, t @ (16..=18)) => {
                    // 8 octets : dans l'entrée en BigTIFF, à l'adresse indiquée sinon.
                    let raw = if big {
                        Some(u64_(value))
                    } else {
                        read_at(r, u32_(value), 8).map(|b| u64_(&b))
                    };
                    match (t, raw) {
                        (17, Some(v)) => u64::try_from(v as i64).ok(),
                        (_, raw) => raw,
                    }
                }
                _ => None,
            };
            let v = v.ok_or_else(unreadable)?;
            if tag == 256 {
                w = Some(v);
            } else {
                h = Some(v);
            }
        }
        // Page sans largeur ou hauteur : refusée plutôt qu'ignorée, l'outil qui la
        // décoderait pouvant la lire autrement.
        let (Some(w), Some(h)) = (w, h) else {
            return Err(unreadable());
        };
        best = larger(best, (w, h));
        let tail = &entries[len..];
        next = if big { u64_(tail) } else { u32_(tail) };
    }
    Ok(best)
}

/// En-tête d'une boîte ISOBMFF : (type, début des données, fin de la boîte).
fn box_at<R: Read + Seek>(r: &mut R, offset: u64, end: u64) -> Option<([u8; 4], u64, u64)> {
    let h = read_at(r, offset, 8)?;
    let size = u64::from(u32::from_be_bytes([h[0], h[1], h[2], h[3]]));
    let kind = [h[4], h[5], h[6], h[7]];
    let (data, size) = match size {
        0 => (offset + 8, end - offset),
        1 => {
            let l = read_at(r, offset + 8, 8)?;
            (offset + 16, u64::from_be_bytes(l.try_into().ok()?))
        }
        n => (offset + 8, n),
    };
    let stop = offset.checked_add(size)?;
    (size >= data - offset && stop <= end).then_some((kind, data, stop))
}

/// HEIF/HEIC : propriétés `ispe` (dimensions de chaque élément image) de
/// `meta/iprp/ipco`. La norme les rend obligatoires pour chaque image.
fn heif<R: Read + Seek>(r: &mut R) -> Result<Option<(u64, u64)>> {
    let end = r.seek(SeekFrom::End(0))?;
    let mut offset = 0;
    while offset < end {
        let Some((kind, data, stop)) = box_at(r, offset, end) else {
            return Ok(None);
        };
        if &kind == b"meta" {
            if stop - data > MAX_HEIF_META {
                return Err(Error::Processing(
                    "image HEIF illisible : métadonnées trop volumineuses".into(),
                ));
            }
            // FullBox : version et drapeaux (4 octets) avant les boîtes filles.
            let Some(meta) = read_at(r, data, usize::try_from(stop - data).unwrap_or(0)) else {
                return Ok(None);
            };
            let mut cur = std::io::Cursor::new(meta);
            return Ok(heif_ispe(&mut cur, 4, stop - data, 0));
        }
        offset = stop;
    }
    Ok(None)
}

fn heif_ispe<R: Read + Seek>(r: &mut R, start: u64, end: u64, depth: u8) -> Option<(u64, u64)> {
    let mut best = None;
    let mut offset = start;
    while offset + 8 <= end {
        let (kind, data, stop) = box_at(r, offset, end)?;
        match &kind {
            b"iprp" | b"ipco" if depth < 2 => {
                if let Some(found) = heif_ispe(r, data, stop, depth + 1) {
                    best = larger(best, found);
                }
            }
            b"ispe" if depth == 2 => {
                let b = read_at(r, data + 4, 8)?;
                let w = u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
                let h = u64::from(u32::from_be_bytes([b[4], b[5], b[6], b[7]]));
                best = larger(best, (w, h));
            }
            _ => {}
        }
        offset = stop;
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn tiff_bytes(le: bool, pages: &[(u32, u32)]) -> Vec<u8> {
        let p16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let p32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut b = Vec::new();
        b.extend_from_slice(if le { b"II" } else { b"MM" });
        b.extend_from_slice(&p16(42));
        b.extend_from_slice(&p32(8));
        for (i, (w, h)) in pages.iter().enumerate() {
            b.extend_from_slice(&p16(2));
            for (tag, v) in [(256u16, *w), (257, *h)] {
                b.extend_from_slice(&p16(tag));
                b.extend_from_slice(&p16(4));
                b.extend_from_slice(&p32(1));
                b.extend_from_slice(&p32(v));
            }
            let next = if i + 1 < pages.len() {
                u32::try_from(b.len() + 4).unwrap()
            } else {
                0
            };
            b.extend_from_slice(&p32(next));
        }
        b
    }

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = u32::try_from(body.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    }

    fn heif_bytes(sizes: &[(u32, u32)]) -> Vec<u8> {
        let ispe: Vec<u8> = sizes
            .iter()
            .flat_map(|(w, h)| {
                let mut body = vec![0; 4];
                body.extend_from_slice(&w.to_be_bytes());
                body.extend_from_slice(&h.to_be_bytes());
                bx(b"ispe", &body)
            })
            .collect();
        let mut meta = vec![0; 4];
        meta.extend(bx(b"hdlr", &[0; 24]));
        meta.extend(bx(b"iprp", &bx(b"ipco", &ispe)));
        let mut file = bx(b"ftyp", b"heic\0\0\0\0mif1heic");
        file.extend(bx(b"meta", &meta));
        file.extend(bx(b"mdat", &[0; 16]));
        file
    }

    #[test]
    fn dimensions_tiff() {
        for le in [true, false] {
            let b = tiff_bytes(le, &[(2480, 3508), (20_000, 20_000), (100, 100)]);
            assert_eq!(tiff(&mut Cursor::new(b)).unwrap(), Some((20_000, 20_000)));
        }
        // Boucle dans la chaîne des pages : refusée sans boucler.
        let mut b = tiff_bytes(true, &[(10, 10)]);
        let n = b.len();
        b[n - 4..].copy_from_slice(&8u32.to_le_bytes());
        assert!(tiff(&mut Cursor::new(b)).is_err());
        assert_eq!(tiff(&mut Cursor::new(b"II*\0".to_vec())).unwrap(), None);
    }

    /// Remplace le type de la balise `tag` de la page `page` (la n-ième IFD de
    /// `tiff_bytes`, entrées LONG), et sa valeur.
    fn retype(b: &mut [u8], page: usize, tag: u16, kind: u16, value: [u8; 4]) {
        let ifd = 8 + page * (2 + 2 * 12 + 4);
        let entry = ifd + 2 + if tag == 256 { 0 } else { 12 };
        assert_eq!(u16::from_le_bytes([b[entry], b[entry + 1]]), tag);
        b[entry + 2..entry + 4].copy_from_slice(&kind.to_le_bytes());
        b[entry + 8..entry + 12].copy_from_slice(&value);
    }

    #[test]
    fn tiff_types_entiers() {
        // Page 2 géante déclarée en SLONG (9) : lue, donc refusée par le plafond
        // (issue #73), au lieu d'être sautée.
        let mut b = tiff_bytes(true, &[(10, 10), (12_000, 12_000)]);
        retype(&mut b, 1, 256, 9, 12_000i32.to_le_bytes());
        assert_eq!(tiff(&mut Cursor::new(b)).unwrap(), Some((12_000, 12_000)));
        // BYTE, SSHORT et IFD.
        let mut b = tiff_bytes(true, &[(1, 1)]);
        retype(&mut b, 0, 256, 1, [200, 0, 0, 0]);
        retype(&mut b, 0, 257, 8, [0x10, 0x27, 0, 0]);
        assert_eq!(tiff(&mut Cursor::new(b)).unwrap(), Some((200, 10_000)));
        let mut b = tiff_bytes(true, &[(1, 1)]);
        retype(&mut b, 0, 256, 13, 7u32.to_le_bytes());
        assert_eq!(tiff(&mut Cursor::new(b)).unwrap(), Some((7, 1)));
        // Valeur négative, type inconnu ou valeur multiple : refusés.
        for (kind, value) in [(9, (-5i32).to_le_bytes()), (2, *b"abc\0"), (11, [0; 4])] {
            let mut b = tiff_bytes(true, &[(10, 10), (10, 10)]);
            retype(&mut b, 1, 257, kind, value);
            assert!(tiff(&mut Cursor::new(b)).is_err(), "type {kind}");
        }
        let mut b = tiff_bytes(true, &[(10, 10)]);
        b[8 + 2 + 4..8 + 2 + 8].copy_from_slice(&2u32.to_le_bytes());
        assert!(tiff(&mut Cursor::new(b)).is_err());
        // Page sans hauteur (balise remplacée par une autre) : refusée.
        let mut b = tiff_bytes(true, &[(10, 10), (10, 10)]);
        let entry = 8 + (2 + 2 * 12 + 4) + 2 + 12;
        b[entry..entry + 2].copy_from_slice(&258u16.to_le_bytes());
        assert!(tiff(&mut Cursor::new(b)).is_err());
    }

    #[test]
    fn dimensions_webp() {
        let mut vp8x = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        vp8x.extend_from_slice(&[0x1f, 0x4e, 0x00, 0x1f, 0x4e, 0x00, 0, 0]);
        assert_eq!(webp(&vp8x), Some((20_000, 20_000)));
        let mut vp8 = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0".to_vec();
        vp8.extend_from_slice(&[0, 0, 0, 0x9d, 0x01, 0x2a, 0x40, 0x06, 0xb0, 0x04]);
        assert_eq!(webp(&vp8), Some((1600, 1200)));
        let mut vp8l = b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0".to_vec();
        let bits: u32 = 799 | (599 << 14);
        vp8l.push(0x2f);
        vp8l.extend_from_slice(&bits.to_le_bytes());
        vp8l.extend_from_slice(&[0; 5]);
        assert_eq!(webp(&vp8l), Some((800, 600)));
        assert_eq!(webp(b"RIFF"), None);
    }

    #[test]
    fn dimensions_heif() {
        let b = heif_bytes(&[(512, 512), (4032, 3024), (320, 240)]);
        assert_eq!(heif(&mut Cursor::new(b)).unwrap(), Some((4032, 3024)));
        let b = heif_bytes(&[]);
        assert_eq!(heif(&mut Cursor::new(b)).unwrap(), None);
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[tokio::test]
    async fn image_geante_refusee() {
        let dir = tempfile::tempdir().unwrap();
        // PNG de quelques octets qui déclare 20 000 × 20 000 pixels.
        let chunk = |kind: &[u8; 4], data: &[u8]| {
            let mut c = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
            c.extend_from_slice(kind);
            c.extend_from_slice(data);
            let crc = crc32(&c[4..]);
            c.extend_from_slice(&crc.to_be_bytes());
            c
        };
        let mut ihdr = 20_000u32.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&20_000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"IHDR", &ihdr));
        png.extend(chunk(
            b"IDAT",
            &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        ));
        png.extend(chunk(b"IEND", &[]));
        let path = dir.path().join("bombe.png");
        std::fs::write(&path, &png).unwrap();
        let err = check(&path, "image/png").await.unwrap_err().to_string();
        assert!(err.contains("image trop grande"), "{err}");
        assert!(err.contains("20000 × 20000"), "{err}");

        // Même refus pour TIFF et HEIF ; une page A4 à 300 dpi passe.
        let path = dir.path().join("bombe.tif");
        std::fs::write(&path, tiff_bytes(true, &[(20_000, 20_000)])).unwrap();
        assert!(check(&path, "image/tiff").await.is_err());
        let path = dir.path().join("bombe.heic");
        std::fs::write(&path, heif_bytes(&[(20_000, 20_000)])).unwrap();
        assert!(check(&path, "image/heif").await.is_err());
        let path = dir.path().join("a4.tif");
        std::fs::write(&path, tiff_bytes(true, &[(2480, 3508)])).unwrap();
        check(&path, "image/tiff").await.unwrap();

        // Une vraie image ordinaire passe.
        let path = dir.path().join("petite.png");
        image::GrayImage::new(2480, 3508).save(&path).unwrap();
        check(&path, "image/png").await.unwrap();

        // En-tête illisible : refusé.
        let path = dir.path().join("vide.png");
        std::fs::write(&path, b"pas une image").unwrap();
        assert!(check(&path, "image/png").await.is_err());
    }
}
