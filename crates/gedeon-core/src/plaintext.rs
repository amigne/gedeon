//! Fichiers texte (`text/plain`) : reconnaissance, encodage et rendu PDF.
//!
//! - **Reconnaissance** : extension `.txt` ou `.md`, aucun octet nul ; contenu en UTF-8
//!   (avec ou sans BOM), sinon en Windows-1252 / Latin-1 sans caractère de contrôle.
//! - **Encodage** : le texte est normalisé en UTF-8 (NFC) pour l'extraction et le rendu ;
//!   l'original est conservé tel quel.
//! - **Rendu** : PDF A4 écrit directement par Gedeon (aucun outil externe, aucune
//!   dépendance), police Courier (l'une des 14 polices standard des lecteurs PDF, non
//!   incorporée), retour à la ligne et pagination. Les caractères hors de Windows-1252
//!   (alphabets non latins, émojis…) y sont remplacés par « ? » : le texte extrait et
//!   l'original les gardent.
//!
//! Le Markdown est traité comme du texte brut (affiché tel quel, jamais interprété).
//! Le HTML n'est pas accepté : scripts et ressources distantes.

use unicode_normalization::UnicodeNormalization;

/// Taille maximale d'un fichier texte accepté : celle du texte conservé par fichier
/// (`extract`), pour que le texte soit indexé et rendu en entier.
pub const MAX_BYTES: usize = 5 * 1024 * 1024;

/// Nombre maximal de pages du rendu : au-delà (fichier fait de lignes très courtes),
/// le rendu est tronqué, avec une mention ; le texte extrait reste complet.
const MAX_PAGES: usize = 2000;

/// Page A4, en points (1/72 de pouce).
const PAGE_WIDTH: f64 = 595.28;
const PAGE_HEIGHT: f64 = 841.89;
const MARGIN: f64 = 50.0;
const FONT_SIZE: f64 = 10.0;
const LEADING: f64 = 12.0;
/// Chasse de Courier : 600/1000 em.
const CHAR_WIDTH: f64 = FONT_SIZE * 0.6;
/// Taquets de tabulation.
const TAB: usize = 8;

/// Caractères Windows-1252 des octets 0x80 à 0x9F (`None` : octet non attribué).
const CP1252_HIGH: [Option<char>; 32] = [
    Some('€'),
    None,
    Some('‚'),
    Some('ƒ'),
    Some('„'),
    Some('…'),
    Some('†'),
    Some('‡'),
    Some('ˆ'),
    Some('‰'),
    Some('Š'),
    Some('‹'),
    Some('Œ'),
    None,
    Some('Ž'),
    None,
    None,
    Some('‘'),
    Some('’'),
    Some('“'),
    Some('”'),
    Some('•'),
    Some('–'),
    Some('—'),
    Some('˜'),
    Some('™'),
    Some('š'),
    Some('›'),
    Some('œ'),
    None,
    Some('ž'),
    Some('Ÿ'),
];

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Encodage reconnu d'un fichier texte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    Utf8,
    Windows1252,
}

impl Charset {
    /// Nom pour l'en-tête `Content-Type`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Windows1252 => "windows-1252",
        }
    }
}

/// Encodage d'un texte (ou de son début : un caractère UTF-8 coupé en fin de tampon
/// est toléré). `None` : pas du texte (octet nul, caractère de contrôle, octet non
/// attribué en Windows-1252).
pub fn charset(bytes: &[u8]) -> Option<Charset> {
    if bytes.contains(&0) {
        return None;
    }
    let body = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let utf8 = match std::str::from_utf8(body) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && body.len() - e.valid_up_to() < 4,
    };
    if utf8 {
        return Some(Charset::Utf8);
    }
    // Repli sur Windows-1252 (sur-ensemble de Latin-1 pour le texte) : un fichier
    // binaire contient presque toujours des octets de contrôle.
    let text = body.iter().all(|&b| match b {
        b'\t' | b'\n' | b'\r' | 0x0c => true,
        0..0x20 | 0x7f => false,
        0x80..0xa0 => CP1252_HIGH[usize::from(b - 0x80)].is_some(),
        _ => true,
    });
    text.then_some(Charset::Windows1252)
}

/// Texte UTF-8 normalisé (NFC) d'un fichier texte : BOM retiré, Windows-1252 converti,
/// octets nuls supprimés, tronqué à [`MAX_BYTES`].
pub fn decode(bytes: &[u8]) -> String {
    let bytes = &bytes[..bytes.len().min(MAX_BYTES)];
    let body = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let raw: String = match std::str::from_utf8(body) {
        Ok(s) => s.to_owned(),
        // Caractère UTF-8 coupé par la troncature : il est retiré.
        Err(e) if e.error_len().is_none() => {
            String::from_utf8_lossy(&body[..e.valid_up_to()]).into_owned()
        }
        Err(_) => body.iter().map(|&b| cp1252_char(b)).collect(),
    };
    let mut text: String = raw.nfc().filter(|&c| c != '\0').collect();
    if text.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

fn cp1252_char(b: u8) -> char {
    match b {
        0x80..0xa0 => CP1252_HIGH[usize::from(b - 0x80)].unwrap_or('\u{fffd}'),
        _ => char::from(b),
    }
}

/// Octet Windows-1252 d'un caractère (`?` s'il n'y figure pas).
fn cp1252_byte(c: char) -> u8 {
    match u32::from(c) {
        0x20..0x7f | 0xa0..=0xff => u8::try_from(u32::from(c)).unwrap_or(b'?'),
        _ => CP1252_HIGH
            .iter()
            .position(|&x| x == Some(c))
            .and_then(|i| u8::try_from(0x80 + i).ok())
            .unwrap_or(b'?'),
    }
}

/// Rendu PDF d'un texte.
#[derive(Debug)]
pub struct Rendered {
    pub pdf: Vec<u8>,
    pub pages: usize,
    /// Rendu tronqué à [`MAX_PAGES`] pages.
    pub truncated: bool,
}

/// Lignes de chaque page : tabulations développées, lignes trop longues coupées (de
/// préférence à une espace), saut de page (`\f`) respecté.
fn paginate(text: &str) -> (Vec<Vec<String>>, bool) {
    let columns = ((PAGE_WIDTH - 2.0 * MARGIN) / CHAR_WIDTH).floor() as usize;
    let rows = ((PAGE_HEIGHT - 2.0 * MARGIN) / LEADING).floor() as usize;
    let mut pages: Vec<Vec<String>> = vec![Vec::new()];
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for (i, block) in text.split('\u{c}').enumerate() {
        if i > 0 {
            pages.push(Vec::new());
        }
        for line in block.split('\n') {
            for row in wrap(line, columns) {
                if pages.last().is_some_and(|p| p.len() >= rows) {
                    pages.push(Vec::new());
                }
                if pages.len() > MAX_PAGES {
                    pages.truncate(MAX_PAGES);
                    return (pages, true);
                }
                if let Some(p) = pages.last_mut() {
                    p.push(row);
                }
            }
        }
    }
    (pages, false)
}

/// Coupe une ligne en morceaux de `columns` caractères au plus.
fn wrap(line: &str, columns: usize) -> Vec<String> {
    let mut chars: Vec<char> = Vec::with_capacity(line.len());
    for c in line.chars() {
        match c {
            '\t' => {
                let n = TAB - chars.len() % TAB;
                chars.extend(std::iter::repeat_n(' ', n));
            }
            c if c.is_control() => chars.push(' '),
            c => chars.push(c),
        }
    }
    let mut out = Vec::new();
    let mut rest: &[char] = &chars;
    while rest.len() > columns {
        // Dernière espace de la ligne ; à défaut, coupure au milieu du mot.
        let cut = rest[..=columns]
            .iter()
            .rposition(|&c| c == ' ')
            .filter(|&p| p > 0)
            .unwrap_or(columns);
        out.push(rest[..cut].iter().collect::<String>().trim_end().to_owned());
        rest = &rest[cut..];
        if rest.first() == Some(&' ') {
            rest = &rest[1..];
        }
    }
    out.push(rest.iter().collect::<String>().trim_end().to_owned());
    out
}

/// Chaîne PDF littérale : texte en Windows-1252, parenthèses et barres obliques
/// inverses échappées, octets non ASCII en octal (fichier ASCII de bout en bout).
fn pdf_string(s: &str, out: &mut Vec<u8>) {
    out.push(b'(');
    for c in s.chars() {
        match cp1252_byte(c) {
            b @ (b'(' | b')' | b'\\') => out.extend_from_slice(&[b'\\', b]),
            b @ 0x20..0x7f => out.push(b),
            b => out.extend_from_slice(format!("\\{b:03o}").as_bytes()),
        }
    }
    out.push(b')');
}

/// Rendu PDF du texte : A4, Courier 10 points, au moins une page.
pub fn render_pdf(text: &str) -> Rendered {
    let (mut pages, truncated) = paginate(text);
    if truncated && let Some(last) = pages.last_mut() {
        last.pop();
        last.push(format!(
            "[Aperçu limité à {MAX_PAGES} pages : texte complet dans le fichier original.]"
        ));
    }
    let count = pages.len();
    let mut pdf: Vec<u8> = b"%PDF-1.4\n".to_vec();
    // Objets : 1 catalogue, 2 arbre des pages, 3 police, 4 informations, puis pour
    // chaque page son dictionnaire (5 + 2i) et son contenu (6 + 2i).
    let total = 4 + 2 * count;
    let mut offsets = vec![0usize; total + 1];
    let mut object = |pdf: &mut Vec<u8>, n: usize, body: &[u8]| {
        offsets[n] = pdf.len();
        pdf.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };
    object(&mut pdf, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..count).map(|i| format!("{} 0 R", 5 + 2 * i)).collect();
    object(
        &mut pdf,
        2,
        format!(
            "<< /Type /Pages /Count {count} /Kids [{}] /MediaBox [0 0 {PAGE_WIDTH} {PAGE_HEIGHT}] \
             /Resources << /Font << /F1 3 0 R >> >> >>",
            kids.join(" ")
        )
        .as_bytes(),
    );
    object(
        &mut pdf,
        3,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
    );
    object(&mut pdf, 4, b"<< /Producer (Gedeon) >>");
    for (i, lines) in pages.iter().enumerate() {
        object(
            &mut pdf,
            5 + 2 * i,
            format!(
                "<< /Type /Page /Parent 2 0 R /Contents {} 0 R >>",
                6 + 2 * i
            )
            .as_bytes(),
        );
        let mut content = format!(
            "BT\n/F1 {FONT_SIZE} Tf\n{LEADING} TL\n{MARGIN} {:.2} Td\n",
            PAGE_HEIGHT - MARGIN - FONT_SIZE
        )
        .into_bytes();
        for (j, line) in lines.iter().enumerate() {
            if j > 0 {
                content.extend_from_slice(b"T*\n");
            }
            if !line.is_empty() {
                pdf_string(line, &mut content);
                content.extend_from_slice(b" Tj\n");
            }
        }
        content.extend_from_slice(b"ET");
        let mut body = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        body.extend_from_slice(&content);
        body.extend_from_slice(b"\nendstream");
        object(&mut pdf, 6 + 2 * i, &body);
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", total + 1).as_bytes());
    for offset in &offsets[1..] {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            total + 1
        )
        .as_bytes(),
    );
    Rendered {
        pdf,
        pages: count,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodages_reconnus() {
        assert_eq!(charset("Facture d’été".as_bytes()), Some(Charset::Utf8));
        assert_eq!(charset(b"\xEF\xBB\xBFBonjour"), Some(Charset::Utf8));
        // « Été 2026 : 12 € » en Latin-1 / Windows-1252.
        assert_eq!(
            charset(b"\xC9t\xE9 2026 : 12 \x80"),
            Some(Charset::Windows1252)
        );
        // Caractère UTF-8 coupé en fin de tampon : toujours de l'UTF-8.
        assert_eq!(charset(&"été".as_bytes()[..4]), Some(Charset::Utf8));
        // Binaire : octet nul, caractère de contrôle, octet non attribué.
        assert_eq!(charset(b"abc\0def"), None);
        assert_eq!(charset(b"\xC9t\xE9\x01"), None);
        assert_eq!(charset(b"\xC9t\xE9\x81"), None);
        assert_eq!(charset(b""), Some(Charset::Utf8));
    }

    #[test]
    fn decodage_en_utf8() {
        assert_eq!(decode("Facture d’été\n".as_bytes()), "Facture d’été\n");
        assert_eq!(decode(b"\xEF\xBB\xBFBonjour"), "Bonjour");
        assert_eq!(
            decode(b"\xC9t\xE9 : 12 \x80, \x93ok\x94"),
            "Été : 12 €, “ok”"
        );
        // Forme décomposée (e + accent) normalisée en NFC.
        assert_eq!(decode("e\u{301}te\u{301}".as_bytes()), "été");
        assert_eq!(decode(b""), "");
    }

    #[test]
    fn decodage_tronque() {
        let mut big = "é".repeat(MAX_BYTES / 2).into_bytes();
        big.extend_from_slice("fin".as_bytes());
        let text = decode(&big);
        assert!(text.len() <= MAX_BYTES);
        assert!(text.ends_with('é'));
        // Latin-1 : un octet devient deux en UTF-8, le texte reste borné.
        let text = decode(&vec![0xe9; MAX_BYTES]);
        assert_eq!(text.len(), MAX_BYTES);
    }

    #[test]
    fn retour_a_la_ligne() {
        assert_eq!(wrap("", 10), [""]);
        assert_eq!(wrap("a\tb", 20), ["a       b"]);
        assert_eq!(
            wrap("un deux trois quatre", 10),
            ["un deux", "trois", "quatre"]
        );
        assert_eq!(wrap("abcdefghijklmnop", 10), ["abcdefghij", "klmnop"]);
    }

    #[test]
    fn pagination() {
        let (pages, truncated) = paginate("a\r\nb\rc\u{c}d");
        assert!(!truncated);
        assert_eq!(pages, [vec!["a", "b", "c"], vec!["d"]]);
        let long = "ligne\n".repeat(200);
        let (pages, _) = paginate(&long);
        assert_eq!(pages.len(), 4);
        // Fichier pathologique : rendu borné.
        let (pages, truncated) = paginate(&"\u{c}".repeat(MAX_PAGES + 10));
        assert!(truncated);
        assert_eq!(pages.len(), MAX_PAGES);
    }

    #[test]
    fn rendu_pdf() {
        let r = render_pdf("Facture (mars) \\ été : 12 €\nĀ 日本");
        assert_eq!(r.pages, 1);
        assert!(!r.truncated);
        let pdf = String::from_utf8(r.pdf).expect("PDF entièrement ASCII");
        assert!(pdf.starts_with("%PDF-1.4\n"));
        assert!(pdf.ends_with("%%EOF\n"));
        assert!(pdf.contains(r"(Facture \(mars\) \\ \351t\351 : 12 \200) Tj"));
        assert!(pdf.contains("(? ??) Tj"));
        // Table des références : chaque décalage pointe sur son objet.
        let xref = pdf.rfind("xref\n").unwrap();
        for (n, line) in pdf[xref..].lines().skip(3).take(6).enumerate() {
            let offset: usize = line[..10].parse().unwrap();
            assert!(
                pdf[offset..].starts_with(&format!("{} 0 obj", n + 1)),
                "{n}"
            );
        }
        assert_eq!(render_pdf("").pages, 1);
    }

    #[test]
    fn rendu_tronque_mentionne() {
        let r = render_pdf(&"\u{c}".repeat(MAX_PAGES + 1));
        assert!(r.truncated);
        assert_eq!(r.pages, MAX_PAGES);
        assert!(String::from_utf8_lossy(&r.pdf).contains("texte complet dans le fichier original"));
    }
}
