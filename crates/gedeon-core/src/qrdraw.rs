//! Redessin d'un QR-code identique, module pour module, à celui qui a été lu (#115).
//!
//! Un même contenu se dessine de nombreuses façons : taille (version), masque et
//! découpage en segments sont au choix de l'émetteur. À la lecture, on conserve donc la
//! version, le masque et les octets de données du code, une fois les erreurs de lecture
//! corrigées ; la correction d'erreur et les motifs fixes s'en déduisent. Seul le niveau
//! de correction M est traité, le seul permis pour une QR-facture.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use qrcode::bits::Bits;
use qrcode::canvas::{self, Canvas, MaskPattern};
use qrcode::{Color, EcLevel, QrCode, Version, ec};
use rqrr::{BitGrid, MetaData, SimpleGrid};
use serde::{Deserialize, Serialize};

/// Plus grande version permise pour une QR-facture (directives SIX) : 117 × 117 modules.
const MAX_VERSION: u8 = 25;
/// Niveau de correction M, tel que codé dans les informations de format.
const FORMAT_M: u16 = 0b00;

/// De quoi redessiner un code à l'identique.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drawing {
    pub version: u8,
    pub mask: u8,
    /// Octets de données (en-têtes de segments et remplissage compris), en base64.
    pub data: String,
}

/// Modules d'un QR-code, ligne par ligne, sans marge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub width: usize,
    pub dark: Vec<bool>,
}

impl Symbol {
    fn new(width: usize, colors: &[Color]) -> Self {
        Self {
            width,
            dark: colors.iter().map(|c| *c == Color::Dark).collect(),
        }
    }

    /// Contenu lu dans le code.
    fn content(&self) -> Option<String> {
        let grid = SimpleGrid::from_func(self.width, |x, y| self.dark[y * self.width + x]);
        rqrr::Grid::new(grid).decode().ok().map(|(_, text)| text)
    }
}

/// Relève le dessin d'un code lu, si le code redessiné donne bien `content`.
pub fn capture(grid: &impl BitGrid, meta: &MetaData, content: &str) -> Option<Drawing> {
    let version = u8::try_from(meta.version.0).ok()?;
    let mask = u8::try_from(meta.mask).ok()?;
    if meta.ecc_level != FORMAT_M {
        return None;
    }
    let layout = Layout::new(version)?;
    if grid.size() != layout.width {
        return None;
    }
    let data = layout.data(&layout.codewords(grid, mask))?;
    let drawing = Drawing {
        version,
        mask,
        data: BASE64.encode(data),
    };
    (redraw(&drawing)?.content()? == content).then_some(drawing)
}

/// Code à afficher pour `payload` : celui de la facture s'il est connu et donne bien ce
/// contenu, sinon un code au même contenu, dessiné par Gedeon.
pub fn symbol(payload: &str, drawing: Option<&Drawing>) -> Option<Symbol> {
    drawing
        .and_then(redraw)
        .filter(|s| {
            s.content()
                .is_some_and(|c| c.trim_start_matches('\u{feff}') == payload)
        })
        .or_else(|| {
            let code = QrCode::with_error_correction_level(payload, EcLevel::M).ok()?;
            Some(Symbol::new(code.width(), &code.to_colors()))
        })
}

fn redraw(d: &Drawing) -> Option<Symbol> {
    let layout = Layout::new(d.version)?;
    let data = BASE64.decode(&d.data).ok()?;
    if data.len() != layout.data_len() {
        return None;
    }
    let (data, ec) = ec::construct_codewords(&data, layout.version, EcLevel::M).ok()?;
    let mut canvas = Canvas::new(layout.version, EcLevel::M);
    canvas.draw_all_functional_patterns();
    canvas.draw_data(&data, &ec);
    canvas.apply_mask(mask_pattern(d.mask)?);
    Some(Symbol::new(layout.width, &canvas.into_colors()))
}

fn mask_pattern(mask: u8) -> Option<MaskPattern> {
    Some(match mask {
        0 => MaskPattern::Checkerboard,
        1 => MaskPattern::HorizontalLines,
        2 => MaskPattern::VerticalLines,
        3 => MaskPattern::DiagonalLines,
        4 => MaskPattern::LargeCheckerboard,
        5 => MaskPattern::Fields,
        6 => MaskPattern::Diamonds,
        7 => MaskPattern::Meadow,
        _ => return None,
    })
}

/// Le masque `mask` inverse-t-il le module (`x`, `y`) ?
fn masked(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => (y / 2 + x / 3).is_multiple_of(2),
        5 => (x * y) % 2 + (x * y) % 3 == 0,
        6 => ((x * y) % 2 + (x * y) % 3).is_multiple_of(2),
        _ => ((x + y) % 2 + (x * y) % 3).is_multiple_of(2),
    }
}

/// Répartition des octets d'un code de niveau M.
struct Layout {
    version: Version,
    width: usize,
    /// Pour chaque octet de données dans l'ordre du dessin, sa place dans les données.
    order: Vec<usize>,
    /// Début de chaque bloc dans les données.
    starts: Vec<usize>,
    /// Octets de correction par bloc.
    ec_len: usize,
}

impl Layout {
    fn new(version: u8) -> Option<Self> {
        if !(1..=MAX_VERSION).contains(&version) {
            return None;
        }
        let v = Version::Normal(i16::from(version));
        let len = Bits::new(v).max_len(EcLevel::M).ok()? / 8;
        // L'entrelacement des blocs se déduit de celui de données numérotées (octet
        // faible, puis octet fort du numéro).
        let numbers = |shift: usize| -> Option<(Vec<u8>, usize)> {
            let data: Vec<u8> = (0..len).map(|i| ((i >> shift) & 0xff) as u8).collect();
            let (data, ec) = ec::construct_codewords(&data, v, EcLevel::M).ok()?;
            Some((data, ec.len()))
        };
        let ((low, ec_total), (high, _)) = (numbers(0)?, numbers(8)?);
        let order: Vec<usize> = low
            .iter()
            .zip(&high)
            .map(|(l, h)| usize::from(*l) | usize::from(*h) << 8)
            .collect();
        // Premier octet de chaque bloc, puis le deuxième du premier bloc (numéro 1).
        let blocks = order.iter().position(|i| *i == 1)?;
        Some(Self {
            version: v,
            width: usize::from(version) * 4 + 17,
            starts: order[..blocks].to_vec(),
            ec_len: ec_total / blocks,
            order,
        })
    }

    fn data_len(&self) -> usize {
        self.order.len()
    }

    /// Module d'un motif fixe, de format ou de version : ne porte pas de données.
    fn is_fixed(&self, x: usize, y: usize) -> bool {
        // `canvas::is_functional` ignore les deux zones d'information de version (6 × 3
        // modules), présentes à partir de la version 7 (45 modules).
        let n = self.width;
        let version_area = |a: usize, b: usize| a < 6 && (n - 11..n - 8).contains(&b);
        (n >= 45 && (version_area(x, y) || version_area(y, x)))
            || canvas::is_functional(self.version, n as i16, x as i16, y as i16)
    }

    /// Octets du code dans l'ordre du dessin (données puis correction), démasqués.
    fn codewords(&self, grid: &impl BitGrid, mask: u8) -> Vec<u8> {
        let n = self.width;
        let mut out = vec![0u8; self.data_len() + self.ec_len * self.starts.len()];
        let mut bit = 0;
        // Colonnes par paires, de droite à gauche, en montant puis en descendant ; la
        // colonne 6 (motif de synchronisation) est sautée.
        let pairs = (1..n)
            .rev()
            .step_by(2)
            .map(|x| if x <= 6 { x - 1 } else { x });
        for (i, right) in pairs.enumerate() {
            for row in 0..n {
                let y = if i % 2 == 0 { n - 1 - row } else { row };
                for x in [right, right - 1] {
                    if self.is_fixed(x, y) {
                        continue;
                    }
                    // Derniers modules : bits de reste, hors des octets.
                    if let Some(byte) = out.get_mut(bit / 8)
                        && grid.bit(y, x) != masked(mask, x, y)
                    {
                        *byte |= 0x80 >> (bit % 8);
                    }
                    bit += 1;
                }
            }
        }
        out
    }

    /// Octets de données, erreurs de lecture corrigées ; `None` si trop d'erreurs.
    fn data(&self, codewords: &[u8]) -> Option<Vec<u8>> {
        let (drawn, ec) = codewords.split_at(self.data_len());
        let mut data = vec![0u8; self.data_len()];
        for (byte, i) in drawn.iter().zip(&self.order) {
            data[*i] = *byte;
        }
        let blocks = self.starts.len();
        for (b, start) in self.starts.iter().enumerate() {
            let end = self.starts.get(b + 1).copied().unwrap_or(data.len());
            let mut block = data[*start..end].to_vec();
            block.extend(ec.iter().skip(b).step_by(blocks));
            correct(&mut block, self.ec_len)?;
            data[*start..end].copy_from_slice(&block[..end - start]);
        }
        Some(data)
    }
}

// --- Correction de Reed-Solomon dans GF(256), polynôme 0x11d --------------------------

const EXP: [u8; 255] = {
    let mut t = [0u8; 255];
    let mut x = 1u16;
    let mut i = 0;
    while i < 255 {
        t[i] = x as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
        i += 1;
    }
    t
};

const LOG: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 255 {
        t[EXP[i] as usize] = i as u8;
        i += 1;
    }
    t
};

fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    EXP[(usize::from(LOG[usize::from(a)]) + usize::from(LOG[usize::from(b)])) % 255]
}

/// Quotient ; `b` non nul.
fn div(a: u8, b: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    EXP[(255 + usize::from(LOG[usize::from(a)]) - usize::from(LOG[usize::from(b)])) % 255]
}

/// Valeur en `x` d'un polynôme donné par degrés croissants.
fn eval(poly: &[u8], x: u8) -> u8 {
    poly.iter().rev().fold(0, |acc, c| mul(acc, x) ^ c)
}

/// Restes du bloc (premier octet : plus haut degré) ; tous nuls si le bloc est juste.
fn syndromes(block: &[u8], ec_len: usize) -> Vec<u8> {
    (0..ec_len)
        .map(|i| block.iter().fold(0, |acc, c| mul(acc, EXP[i]) ^ c))
        .collect()
}

/// Corrige un bloc (données puis `ec_len` octets de correction) ; `None` si les erreurs
/// sont trop nombreuses.
fn correct(block: &mut [u8], ec_len: usize) -> Option<()> {
    let synd = syndromes(block, ec_len);
    if synd.iter().all(|s| *s == 0) {
        return Some(());
    }
    // Berlekamp-Massey : polynôme localisateur des erreurs, par degrés croissants.
    let (mut loc, mut prev) = (vec![1u8], vec![1u8]);
    let (mut errors, mut shift, mut last) = (0usize, 1usize, 1u8);
    for i in 0..ec_len {
        let gap = (0..=errors.min(loc.len() - 1)).fold(0, |acc, j| acc ^ mul(loc[j], synd[i - j]));
        if gap == 0 {
            shift += 1;
            continue;
        }
        let before = loc.clone();
        let factor = div(gap, last);
        loc.resize(loc.len().max(prev.len() + shift), 0);
        for (j, c) in prev.iter().enumerate() {
            loc[j + shift] ^= mul(factor, *c);
        }
        if 2 * errors <= i {
            errors = i + 1 - errors;
            (prev, last, shift) = (before, gap, 1);
        } else {
            shift += 1;
        }
    }
    if errors > ec_len / 2 {
        return None;
    }
    // Forney : valeur de chaque erreur, aux racines du localisateur.
    let values: Vec<u8> = (0..ec_len)
        .map(|i| (0..loc.len().min(i + 1)).fold(0, |acc, j| acc ^ mul(loc[j], synd[i - j])))
        .collect();
    let derivative: Vec<u8> = (1..loc.len())
        .map(|i| if i % 2 == 1 { loc[i] } else { 0 })
        .collect();
    let mut found = 0;
    for degree in 0..block.len() {
        let inverse = EXP[(255 - degree % 255) % 255];
        if eval(&loc, inverse) != 0 {
            continue;
        }
        let slope = eval(&derivative, inverse);
        if slope == 0 {
            return None;
        }
        let at = block.len() - 1 - degree;
        block[at] ^= mul(EXP[degree % 255], div(eval(&values, inverse), slope));
        found += 1;
    }
    (found == errors && syndromes(block, ec_len).iter().all(|s| *s == 0)).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Code dessiné autrement que par Gedeon : version, masque et segments choisis.
    fn foreign(text: &str, version: u8, mask: u8, split: usize) -> Symbol {
        let v = Version::Normal(i16::from(version));
        let mut bits = Bits::new(v);
        bits.push_byte_data(&text.as_bytes()[..split]).unwrap();
        bits.push_byte_data(&text.as_bytes()[split..]).unwrap();
        bits.push_terminator(EcLevel::M).unwrap();
        redraw(&Drawing {
            version,
            mask,
            data: BASE64.encode(bits.into_bytes()),
        })
        .unwrap()
    }

    fn read(s: &Symbol) -> Option<(String, Option<Drawing>)> {
        let grid = SimpleGrid::from_func(s.width, |x, y| s.dark[y * s.width + x]);
        let grid = rqrr::Grid::new(grid);
        let (meta, text) = grid.decode().ok()?;
        let drawing = capture(&grid.grid, &meta, &text);
        Some((text, drawing))
    }

    #[test]
    fn redessine_a_l_identique() {
        // Toutes les versions permises, et tous les masques.
        for version in 1..=MAX_VERSION {
            let text = "Zoé 12345678".to_owned();
            let masks = if version == 7 {
                0..8
            } else {
                version % 8..version % 8 + 1
            };
            for mask in masks {
                let original = foreign(&text, version, mask, 4);
                let (read, drawing) = read(&original).unwrap();
                assert_eq!(read, text);
                let drawing = drawing.unwrap_or_else(|| panic!("v{version} masque {mask}"));
                assert_eq!((drawing.version, drawing.mask), (version, mask));
                assert!(symbol(&text, Some(&drawing)).unwrap() == original);
            }
        }
    }

    #[test]
    fn erreurs_de_lecture_corrigees() {
        let text = "Facture fictive ".repeat(12);
        for version in [10, 15, 25] {
            let original = foreign(&text, version, 3, 50);
            // Croix suisse au centre (7/46 du code), puis des taches éparses.
            let n = original.width;
            let mut damaged = original.clone();
            let half = n * 7 / 92;
            for y in n / 2 - half..=n / 2 + half {
                for x in n / 2 - half..=n / 2 + half {
                    damaged.dark[y * n + x] = (x + y) % 5 != 0;
                }
            }
            for k in 0..6 {
                let (x, y) = (12 + k * 5, n - 12 - k * 3);
                damaged.dark[y * n + x] ^= true;
            }
            assert_ne!(damaged, original);
            let (_, drawing) = read(&damaged).unwrap();
            assert!(drawing.is_some(), "v{version}");
            assert!(symbol(&text, drawing.as_ref()).unwrap() == original);
        }
    }

    #[test]
    fn dessin_inutilisable_remplace_par_un_code_au_meme_contenu() {
        let text = "Facture fictive";
        let ordinary = symbol(text, None).unwrap();
        assert_eq!(ordinary.content().as_deref(), Some(text));
        let good = read(&foreign(text, 5, 2, 3)).unwrap().1.unwrap();
        assert_ne!(symbol(text, Some(&good)).unwrap(), ordinary);
        // Dessin d'un autre contenu, ou valeurs impossibles : jamais affiché.
        let other = read(&foreign("Autre facture", 5, 2, 3)).unwrap().1.unwrap();
        for bad in [
            other,
            Drawing {
                version: 0,
                ..good.clone()
            },
            Drawing {
                version: 41,
                ..good.clone()
            },
            Drawing {
                version: 6,
                ..good.clone()
            },
            Drawing {
                mask: 8,
                ..good.clone()
            },
            Drawing {
                data: "&".into(),
                ..good.clone()
            },
            Drawing {
                data: BASE64.encode([0xff; 86]),
                ..good
            },
        ] {
            assert!(symbol(text, Some(&bad)).unwrap() == ordinary, "{bad:?}");
        }
    }

    #[test]
    fn trop_d_erreurs_refusees() {
        let layout = Layout::new(10).unwrap();
        let original = foreign("Facture fictive", 10, 0, 3);
        let grid =
            SimpleGrid::from_func(original.width, |x, y| original.dark[y * original.width + x]);
        let words = layout.codewords(&grid, 0);
        let good = layout.data(&words).unwrap();
        // Rafales de plus en plus longues : corrigées ou refusées, jamais fausses en deçà
        // de la capacité, jamais de panique au-delà.
        let capacity = layout.ec_len / 2 * layout.starts.len();
        for burst in 0..words.len() {
            let mut w = words.clone();
            w[..burst].iter_mut().for_each(|b| *b ^= 0x5a);
            let read = layout.data(&w);
            if burst <= capacity {
                assert_eq!(read.as_ref(), Some(&good), "{burst}");
            }
        }
    }
}
