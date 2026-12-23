//! Lecture des QR-factures suisses (Swiss QR Code, F-12), sans IA.
//!
//! Le QR-code est décodé sur un rendu en niveaux de gris de la page, puis son
//! contenu (format « SPC », lignes séparées par des retours à la ligne) est analysé
//! selon les directives SIX (Swiss Payment Standards, version 2.x).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::qrdraw::{self, Drawing, Symbol};
use crate::qrlocate;
use crate::text::fold;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Party {
    pub name: String,
    /// Lignes d'adresse non vides (rue, numéro, NPA, localité).
    pub address: Vec<String>,
    pub country: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrBill {
    /// IBAN ou QR-IBAN, sans espaces.
    pub iban: String,
    pub creditor: Party,
    /// Montant décimal (« 1250.50 ») ; absent si laissé libre.
    pub amount: Option<String>,
    pub currency: String,
    pub debtor: Option<Party>,
    /// QRR, SCOR ou NON.
    pub reference_type: String,
    pub reference: Option<String>,
    pub message: Option<String>,
    pub billing_info: Option<String>,
    /// Contenu exact du QR-code (« SPC… »), pour réafficher un code identique à celui
    /// de la facture (issue #107). Absent des lectures antérieures à la 0.0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    /// Contenu non conforme (voir [`conforming`]) : la facture est lue, mais son code
    /// n'est pas proposé pour payer (issue #110).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub payload_rejected: bool,
    /// Dessin du code, pour le réafficher à l'identique (issue #115). Absent si le
    /// contenu l'est, si le code sort de l'ordinaire, ou des lectures d'avant la 0.0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<Drawing>,
}

fn party(lines: &[&str]) -> Option<Party> {
    // Type d'adresse, nom, 4 lignes d'adresse (structurée : rue, numéro, NPA, lieu ;
    // combinée : 2 lignes et 2 vides), pays.
    let [_kind, name, a1, a2, a3, a4, country] = lines else {
        return None;
    };
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let address = [a1, a2, a3, a4]
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    Some(Party {
        name: name.to_owned(),
        address,
        country: country.trim().to_owned(),
    })
}

fn opt(s: Option<&&str>) -> Option<String> {
    s.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Analyse le contenu d'un QR-code ; `None` s'il ne s'agit pas d'une QR-facture valide.
pub fn parse(payload: &str) -> Option<QrBill> {
    let payload = payload.trim_start_matches('\u{feff}');
    // Caractère nul : sans usage dans une QR-facture, et refusé par PostgreSQL dans du
    // JSON (le traitement du document échouerait, issue #109).
    let clean = payload.replace('\0', "");
    let lines: Vec<&str> = clean.lines().collect();
    if lines.len() < 31 || lines[0].trim() != "SPC" || !lines[1].trim().starts_with("02") {
        return None;
    }
    let iban: String = lines[3]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    if !(iban.starts_with("CH") || iban.starts_with("LI")) || iban.len() != 21 {
        return None;
    }
    let creditor = party(&lines[4..11])?;
    // lignes 11 à 17 : créancier final (réservé, vide).
    let amount = opt(lines.get(18)).filter(|a| {
        a.split_once('.')
            .map_or(a.bytes().all(|b| b.is_ascii_digit()), |(i, f)| {
                !i.is_empty()
                    && i.bytes().all(|b| b.is_ascii_digit())
                    && f.len() <= 2
                    && f.bytes().all(|b| b.is_ascii_digit())
            })
    });
    let currency = lines[19].trim().to_owned();
    if currency != "CHF" && currency != "EUR" {
        return None;
    }
    let debtor = party(&lines[20..27]);
    let reference_type = lines[27].trim().to_owned();
    if !["QRR", "SCOR", "NON"].contains(&reference_type.as_str()) {
        return None;
    }
    let reference = opt(lines.get(28)).map(|r| r.replace(' ', ""));
    let message = opt(lines.get(29));
    // ligne 30 : « EPD » (fin des données de paiement), puis informations de facturation.
    let billing_info = if lines.get(30).map(|l| l.trim()) == Some("EPD") {
        opt(lines.get(31))
    } else {
        None
    };
    let conforms = conforming(payload, &iban, lines[18], amount.as_deref());
    Some(QrBill {
        iban,
        creditor,
        amount,
        currency,
        debtor,
        reference_type,
        reference,
        message,
        billing_info,
        payload: conforms.then(|| payload.to_owned()),
        payload_rejected: !conforms,
        drawing: None,
    })
}

/// Longueur maximale du contenu d'une QR-facture (directives SIX), en caractères.
const MAX_PAYLOAD: usize = 997;

/// Le contenu peut-il être réaffiché pour payer ? L'analyse est tolérante, une appli
/// bancaire peut lire autre chose : on exige que les données montrées à côté du code
/// soient bien celles qu'il contient (issue #110). Longueur permise, aucun caractère
/// de contrôle ou invisible hors des fins de ligne (LF ou CR LF), montant vide ou bien
/// formé (`amount` : montant lu sur la ligne `raw_amount`), clé de l'IBAN juste.
fn conforming(payload: &str, iban: &str, raw_amount: &str, amount: Option<&str>) -> bool {
    payload.chars().count() <= MAX_PAYLOAD
        && !payload.replace("\r\n", "\n").chars().any(|c| {
            (c.is_control() && c != '\n')
                || matches!(c, '\u{2028}' | '\u{2029}')
                || crate::ai::prompt::is_format(c)
        })
        && raw_amount.trim() == amount.unwrap_or_default()
        && iban_checksum(iban)
}

/// Clé de contrôle d'un IBAN sans espaces (ISO 7064, modulo 97).
fn iban_checksum(iban: &str) -> bool {
    if iban.len() < 5 || !iban.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    let (head, tail) = iban.split_at(4);
    tail.chars()
        .chain(head.chars())
        .filter_map(|c| c.to_digit(36))
        .fold(0, |r, d| (if d < 10 { r * 10 } else { r * 100 } + d) % 97)
        == 1
}

/// Contenu à réafficher pour payer : le contenu d'origine, s'il est toujours une
/// QR-facture valide qui correspond aux données lues.
pub fn payment_payload(bill: &QrBill) -> Option<&str> {
    let payload = bill.payload.as_deref()?;
    let again = parse(payload)?;
    (again.payload.is_some()
        && again.iban == bill.iban
        && again.amount == bill.amount
        && again.currency == bill.currency
        && again.reference == bill.reference)
        .then_some(payload)
}

/// QR-code à réafficher pour payer : identique à celui de la facture si son dessin est
/// connu, sinon un code au même contenu.
pub fn payment_symbol(bill: &QrBill) -> Option<Symbol> {
    qrdraw::symbol(payment_payload(bill)?, bill.drawing.as_ref())
}

/// Côté maximal d'une image décodée pour la recherche de QR-facture, en pixels : le
/// rendu est limité à 16 Mpx (voir `extract::render_page`), une page très allongée
/// comprise.
const MAX_DECODE_SIDE: u32 = 16_384;
/// Mémoire maximale allouée par le décodage d'une image (issue #72) : le rendu en
/// niveaux de gris de 16 Mpx en demande 16 Mio.
const MAX_DECODE_ALLOC: u64 = 64 * 1024 * 1024;

/// Cherche une QR-facture dans une image (PNG en niveaux de gris). Le décodage est
/// borné explicitement ([`MAX_DECODE_SIDE`], [`MAX_DECODE_ALLOC`]), au cas où le rendu
/// dépasserait la taille attendue.
pub fn decode_image(path: &Path) -> Option<QrBill> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let img = reader.decode().ok()?.into_luma8();
    decode_luma(img)
}

/// Cherche une QR-facture avec `rqrr`, puis avec `rxing` s'il n'en rend aucune
/// (issue #136).
pub fn decode_luma(img: image::GrayImage) -> Option<QrBill> {
    let mut prepared = rqrr::PreparedImage::prepare(img.clone());
    let found = prepared.detect_grids().iter().find_map(read_grid);
    drop(prepared);
    found.or_else(|| qrlocate::find(img, read_grid))
}

/// QR-facture d'un code repéré, avec son dessin si le contenu permet de payer.
fn read_grid<G: rqrr::BitGrid>(g: &rqrr::Grid<G>) -> Option<QrBill> {
    let (meta, content) = g.decode().ok()?;
    let mut bill = parse(&content)?;
    if bill.payload.is_some() {
        bill.drawing = qrdraw::capture(&g.grid, &meta, &content);
    }
    Some(bill)
}

/// Indices (base 1) des pages qui mentionnent une section de paiement, d'après le
/// texte extrait (pages séparées par un saut de page). Évite de rendre toutes les pages.
pub fn candidate_pages(text: &str) -> Vec<usize> {
    const HINTS: &[&str] = &[
        "section paiement",
        "recepisse",
        "payable par",
        "compte / payable",
        "zahlteil",
        "empfangsschein",
        "zahlbar durch",
        "konto / zahlbar",
        "payment part",
        "receipt",
        "payable by",
        "account / payable",
        "sezione pagamento",
        "ricevuta",
        "qr-facture",
        "qr-rechnung",
        "qr-bill",
    ];
    text.split('\u{c}')
        .enumerate()
        .filter(|(_, page)| {
            let p = fold(page);
            HINTS.iter().any(|h| p.contains(h))
        })
        .map(|(i, _)| i + 1)
        .take(5)
        .collect()
}

/// La page contient-elle une section de paiement suisse ? Plus strict que
/// [`candidate_pages`], pour signaler un code non lu : au moins deux de ses mentions
/// (titre, récépissé, compte), une seule pouvant figurer dans n'importe quel courrier.
pub fn has_payment_part(text: &str) -> bool {
    const MENTIONS: [&[&str]; 3] = [
        &[
            "section paiement",
            "zahlteil",
            "payment part",
            "sezione pagamento",
        ],
        &["recepisse", "empfangsschein", "receipt", "ricevuta"],
        &[
            "compte / payable a",
            "konto / zahlbar an",
            "account / payable to",
            "conto / pagabile a",
        ],
    ];
    text.split('\u{c}').any(|page| {
        let p = fold(page);
        let found = MENTIONS
            .iter()
            .filter(|words| words.iter().any(|w| p.contains(w)));
        found.count() >= 2
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exemple fictif conforme aux directives SIX.
    pub const SAMPLE: &str = "SPC\r\n0200\r\n1\r\nCH44 3199 9123 0008 8901 2\r\nS\r\nRobert Schneider AG\r\nRue du Lac\r\n1268\r\n2501\r\nBiel\r\nCH\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n1949.75\r\nCHF\r\nS\r\nPia-Maria Rutschmann-Schnyder\r\nGrosse Marktgasse\r\n28\r\n9400\r\nRorschach\r\nCH\r\nQRR\r\n210000000003139471430009017\r\nOrdre du 15.10.2020\r\nEPD\r\n//S1/10/1234/11/201021/30/102673386/32/7.7/40/0:30\r\n";

    #[test]
    fn analyse_d_une_qr_facture() {
        let b = parse(SAMPLE).unwrap();
        assert_eq!(b.iban, "CH4431999123000889012");
        assert_eq!(b.creditor.name, "Robert Schneider AG");
        assert_eq!(
            b.creditor.address,
            vec!["Rue du Lac", "1268", "2501", "Biel"]
        );
        assert_eq!(b.amount.as_deref(), Some("1949.75"));
        assert_eq!(b.currency, "CHF");
        assert_eq!(b.debtor.unwrap().name, "Pia-Maria Rutschmann-Schnyder");
        assert_eq!(b.reference_type, "QRR");
        assert_eq!(b.reference.as_deref(), Some("210000000003139471430009017"));
        assert_eq!(b.message.as_deref(), Some("Ordre du 15.10.2020"));
        assert!(b.billing_info.unwrap().starts_with("//S1/"));
    }

    #[test]
    fn contenu_d_origine_conserve_pour_le_paiement() {
        let b = parse(SAMPLE).unwrap();
        assert_eq!(b.payload.as_deref(), Some(SAMPLE));
        assert_eq!(payment_payload(&b), Some(SAMPLE));
        // L'enregistrement en JSON (extraction du document) le conserve.
        let back: QrBill = serde_json::from_value(serde_json::to_value(&b).unwrap()).unwrap();
        assert_eq!(payment_payload(&back), Some(SAMPLE));
        // Marque d'ordre des octets retirée ; contenu sans rapport avec les données : refusé.
        assert_eq!(
            parse(&format!("\u{feff}{SAMPLE}"))
                .unwrap()
                .payload
                .as_deref(),
            Some(SAMPLE)
        );
        let mut other = b.clone();
        other.iban = "CH5800791123000889012".into();
        assert_eq!(payment_payload(&other), None);
        // Lecture antérieure, sans contenu d'origine.
        let mut old: serde_json::Value = serde_json::to_value(&b).unwrap();
        old.as_object_mut().unwrap().remove("payload");
        let old: QrBill = serde_json::from_value(old).unwrap();
        assert_eq!(payment_payload(&old), None);
    }

    #[test]
    fn caracteres_nuls_retires() {
        // PostgreSQL refuse U+0000 dans du jsonb : le traitement échouerait (issue #109).
        for piege in [
            SAMPLE.replace("Ordre du", "Ordre\0 du"),
            SAMPLE.replace("Robert", "Rob\0ert"),
            // Ligne réservée, ignorée par l'analyse.
            SAMPLE.replacen("CH\r\n\r\n", "CH\r\n\0\r\n", 1),
        ] {
            assert!(piege.contains('\0'));
            let b = parse(&piege).unwrap();
            assert_eq!(b.creditor.name, "Robert Schneider AG");
            assert_eq!(b.message.as_deref(), Some("Ordre du 15.10.2020"));
            assert_eq!(b.payload, None);
            assert!(!serde_json::to_string(&b).unwrap().contains("\\u0000"));
        }
    }

    #[test]
    fn contenu_non_conforme_lu_mais_pas_reaffiche() {
        for (cas, contenu) in [
            ("virgule", SAMPLE.replace("1949.75", "1949,75")),
            ("milliers", SAMPLE.replace("1949.75", "1'949.75")),
            ("clé de l'IBAN", SAMPLE.replace("CH44", "CH45")),
            ("CR isolé", SAMPLE.replace("Ordre du", "Ordre\rdu")),
            ("contrôle", SAMPLE.replace("Ordre du", "Ordre\u{1b}du")),
            (
                "sens d'écriture",
                SAMPLE.replace("Robert", "\u{202e}Robert"),
            ),
            ("trop long", format!("{SAMPLE}{}", "x".repeat(MAX_PAYLOAD))),
        ] {
            let mut b = parse(&contenu).unwrap_or_else(|| panic!("{cas} : facture lue"));
            assert!(b.payload.is_none() && b.payload_rejected, "{cas}");
            // Contenu conservé avant ce contrôle : refusé aussi à l'affichage.
            b.payload = Some(contenu);
            assert_eq!(payment_payload(&b), None, "{cas}");
        }
        for (cas, contenu) in [
            ("montant libre", SAMPLE.replace("1949.75", "")),
            ("sans décimales", SAMPLE.replace("1949.75", "1949")),
            ("LF seul", SAMPLE.replace("\r\n", "\n")),
            ("accents", SAMPLE.replace("Robert", "Zoé & Jürg")),
        ] {
            let b = parse(&contenu).unwrap();
            assert!(!b.payload_rejected, "{cas}");
            assert_eq!(payment_payload(&b), Some(contenu.as_str()), "{cas}");
        }
    }

    #[test]
    fn contenus_refuses() {
        assert!(parse("https://exemple.ch").is_none());
        assert!(parse(&SAMPLE.replace("CHF", "USD")).is_none());
        assert!(parse(&SAMPLE.replace("CH44 3199", "DE44 3199")).is_none());
        // Montant libre : accepté sans montant.
        assert_eq!(parse(&SAMPLE.replace("1949.75", "")).unwrap().amount, None);
    }

    #[test]
    fn decodage_depuis_une_image() {
        let code = qrcode::QrCode::with_error_correction_level(SAMPLE, qrcode::EcLevel::M).unwrap();
        let width = code.width();
        let scale = 4;
        let margin = 16;
        let size = u32::try_from(width * scale + 2 * margin).unwrap();
        let colors = code.to_colors();
        let img = image::GrayImage::from_fn(size, size, |x, y| {
            let (x, y) = (x as usize, y as usize);
            let inside = |v: usize| v >= margin && v < margin + width * scale;
            let dark = inside(x)
                && inside(y)
                && colors[((y - margin) / scale) * width + (x - margin) / scale]
                    == qrcode::Color::Dark;
            image::Luma([if dark { 0 } else { 255 }])
        });
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("page.png");
        img.save(&png).unwrap();
        assert_eq!(
            decode_image(&png)
                .expect("QR-facture lue dans le PNG")
                .creditor
                .name,
            "Robert Schneider AG"
        );
        let b = decode_luma(img).expect("QR-facture décodée");
        assert_eq!(b.creditor.name, "Robert Schneider AG");
    }

    #[test]
    fn code_deforme_par_la_numerisation() {
        // Avance irrégulière du scanner : lignes décalées jusqu'à 1,5 module au milieu du
        // code, coins en place. `rqrr` ne le lit pas, `rxing` relève les modules (#136).
        let original =
            qrcode::QrCode::with_version(SAMPLE, qrcode::Version::Normal(16), qrcode::EcLevel::M)
                .unwrap();
        let (n, dark) = (original.width(), original.to_colors());
        let (scale, margin) = (4.0, 40.0);
        let side = (n as f32 * scale + 2.0 * margin) as u32;
        let img = image::GrayImage::from_fn(side, side, |x, y| {
            let module = |v: u32| (v as f32 + 0.5 - margin) / scale;
            let (u, v) = (module(x), module(y));
            let v = v + 1.5 * (v / n as f32 * std::f32::consts::PI).sin();
            let inside = |a: f32| a >= 0.0 && a < n as f32;
            let on =
                inside(u) && inside(v) && dark[v as usize * n + u as usize] == qrcode::Color::Dark;
            image::Luma([if on { 40 } else { 230 }])
        });
        let mut rqrr = rqrr::PreparedImage::prepare(img.clone());
        assert!(rqrr.detect_grids().iter().all(|g| g.decode().is_err()));

        let bill = decode_luma(img).expect("QR-facture lue");
        assert_eq!(bill.payload.as_deref(), Some(SAMPLE));
        // Réaffiché module pour module, et non redessiné autrement par Gedeon.
        let shown = payment_symbol(&bill).unwrap();
        assert_eq!(shown.width, n);
        let dark: Vec<bool> = dark.iter().map(|c| *c == qrcode::Color::Dark).collect();
        assert!(shown.dark == dark);
        assert_ne!(qrdraw::symbol(SAMPLE, None).unwrap(), shown);
    }

    #[test]
    fn image_demesuree_refusee() {
        // Plus large que le côté maximal : refusée sans être décodée (issue #72).
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("large.png");
        image::GrayImage::new(MAX_DECODE_SIDE + 1, 1)
            .save(&png)
            .unwrap();
        assert!(decode_image(&png).is_none());
        // 9 000 × 9 000 : sous le côté maximal, au-delà de la mémoire permise.
        let png = dir.path().join("lourde.png");
        image::GrayImage::new(9_000, 9_000).save(&png).unwrap();
        assert!(decode_image(&png).is_none());
    }

    #[test]
    fn pages_candidates() {
        let t = "Facture\n\u{c}Section paiement\nCompte / Payable à\n\u{c}Annexe";
        assert_eq!(candidate_pages(t), vec![2]);
        assert!(candidate_pages("Lettre sans paiement").is_empty());
        assert!(has_payment_part(t));
        assert!(has_payment_part("Empfangsschein\nZahlteil"));
        // Une seule mention, ou des mentions sur des pages différentes.
        assert!(!has_payment_part("Your receipt, payable by card"));
        assert!(!has_payment_part("Section paiement\u{c}Récépissé"));
    }
}
