//! Extraction de la date d'un document depuis son texte (F-11).
//!
//! Formats reconnus : `15.03.2024`, `15/03/24`, `15-03-2024`, `2024-03-15`,
//! `15 mars 2024`, `1er avril 2024`, `15. März 2024`, `March 15, 2024`.
//! Les dates proches d'un mot comme « date », « le », « Datum » sont favorisées ;
//! celles qui suivent « échéance », « naissance », « valable »… sont écartées.

use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use regex::Regex;

use crate::text::fold;

static NUMERIC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,2})[./-](\d{1,2})[./-](\d{4}|\d{2})\b").expect("regex"));
static ISO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})\b").expect("regex"));
static DAY_MONTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(\d{1,2})(?:er)?\.?\s+([a-z]{3,9})\.?\s+(\d{4})\b").expect("regex")
});
static MONTH_DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([a-z]{3,9})\.?\s+(\d{1,2}),?\s+(\d{4})\b").expect("regex"));

/// Mois en français, allemand et anglais (texte replié : minuscules sans accents).
fn month(name: &str) -> Option<u32> {
    Some(match name {
        "janvier" | "janv" | "januar" | "january" | "jan" => 1,
        "fevrier" | "fevr" | "fev" | "februar" | "february" | "feb" => 2,
        "mars" | "marz" | "maerz" | "march" | "mar" => 3,
        "avril" | "avr" | "april" | "apr" => 4,
        "mai" | "may" => 5,
        "juin" | "juni" | "june" | "jun" => 6,
        "juillet" | "juil" | "juli" | "july" | "jul" => 7,
        "aout" | "august" | "aug" => 8,
        "septembre" | "sept" | "september" | "sep" => 9,
        "octobre" | "oct" | "oktober" | "october" | "okt" => 10,
        "novembre" | "nov" | "november" => 11,
        "decembre" | "dec" | "dezember" | "december" | "dez" => 12,
        _ => return None,
    })
}

const FAVORED: &[&str] = &[
    "date", "le", "du", "datum", "den", "emis", "etabli", "fait a", "lausanne", "geneve",
    "facture", "rechnung", "invoice", "dated",
];
const AVOIDED: &[&str] = &[
    "echeance",
    "payable",
    "naissance",
    "ne le",
    "nee le",
    "geburt",
    "valable",
    "jusqu",
    "faellig",
    "fallig",
    "zahlbar",
    "due",
    "expire",
    "bis",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub date: NaiveDate,
    /// Position (en octets) dans le texte replié.
    pub position: usize,
    pub score: i32,
}

fn year(raw: &str, today: NaiveDate) -> Option<i32> {
    let y: i32 = raw.parse().ok()?;
    Some(if raw.len() == 2 {
        let current = today.year() % 100;
        if y <= current + 1 { 2000 + y } else { 1900 + y }
    } else {
        y
    })
}

/// Toutes les dates plausibles du texte, triées de la plus probable à la moins probable.
pub fn find_dates(text: &str, today: NaiveDate) -> Vec<Found> {
    // Les premiers 20 000 caractères suffisent : la date figure en tête de document.
    let head: String = text.chars().take(20_000).collect();
    let t = fold(&head);
    let mut found = Vec::new();
    let mut push = |y: Option<i32>, m: u32, d: u32, pos: usize| {
        let Some(y) = y else { return };
        let Some(date) = NaiveDate::from_ymd_opt(y, m, d) else {
            return;
        };
        // Dates futures (échéances) et trop anciennes écartées.
        if date > today || date.year() < 1950 {
            return;
        }
        found.push(Found {
            date,
            position: pos,
            score: 0,
        });
    };
    for c in NUMERIC.captures_iter(&t) {
        let (d, m) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
        push(year(&c[3], today), m, d, c.get(0).map_or(0, |m| m.start()));
    }
    for c in ISO.captures_iter(&t) {
        push(
            c[1].parse().ok(),
            c[2].parse().unwrap_or(0),
            c[3].parse().unwrap_or(0),
            c.get(0).map_or(0, |m| m.start()),
        );
    }
    for c in DAY_MONTH.captures_iter(&t) {
        if let Some(m) = month(&c[2]) {
            push(
                c[3].parse().ok(),
                m,
                c[1].parse().unwrap_or(0),
                c.get(0).map_or(0, |m| m.start()),
            );
        }
    }
    for c in MONTH_DAY.captures_iter(&t) {
        if let Some(m) = month(&c[1]) {
            push(
                c[3].parse().ok(),
                m,
                c[2].parse().unwrap_or(0),
                c.get(0).map_or(0, |m| m.start()),
            );
        }
    }

    let total = t.len().max(1);
    for f in &mut found {
        let start = t[..f.position]
            .char_indices()
            .rev()
            .nth(40)
            .map_or(0, |(i, _)| i);
        let before = &t[start..f.position];
        let words: Vec<&str> = before
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let near = &words[words.len().saturating_sub(4)..];
        if FAVORED.iter().any(|k| keyword_near(near, k)) {
            f.score += 30;
        }
        if AVOIDED.iter().any(|k| keyword_near(near, k)) {
            f.score -= 100;
        }
        // Plus la date est haut dans le document, plus elle est probable.
        f.score += 20 - i32::try_from(f.position * 20 / total).unwrap_or(20);
    }
    found.sort_by(|a, b| b.score.cmp(&a.score).then(a.position.cmp(&b.position)));
    found.dedup_by(|a, b| a.date == b.date);
    found
}

/// Vrai si le mot-clé figure parmi les mots précédant la date : préfixe d'un mot
/// (« etabli » → « etablie ») ou suite de mots (« fait a »).
fn keyword_near(words: &[&str], keyword: &str) -> bool {
    if keyword.contains(' ') {
        format!(" {} ", words.join(" ")).contains(&format!(" {keyword} "))
    } else if keyword.len() <= 3 {
        words.contains(&keyword)
    } else {
        words.iter().any(|w| w.starts_with(keyword))
    }
}

/// Date du document la plus probable.
pub fn document_date(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    find_dates(text, today)
        .into_iter()
        .find(|f| f.score > -50)
        .map(|f| f.date)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }
    const TODAY: fn() -> NaiveDate = || NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();

    #[test]
    fn formats_usuels() {
        assert_eq!(
            document_date("Lausanne, le 15.03.2024", TODAY()),
            Some(d(2024, 3, 15))
        );
        assert_eq!(
            document_date("Date : 2024-03-15", TODAY()),
            Some(d(2024, 3, 15))
        );
        assert_eq!(
            document_date("Genève, le 1er avril 2025", TODAY()),
            Some(d(2025, 4, 1))
        );
        assert_eq!(
            document_date("Zürich, 3. März 2025", TODAY()),
            Some(d(2025, 3, 3))
        );
        assert_eq!(
            document_date("Invoice dated March 15, 2024", TODAY()),
            Some(d(2024, 3, 15))
        );
        assert_eq!(
            document_date("Facture du 05/06/24", TODAY()),
            Some(d(2024, 6, 5))
        );
        assert_eq!(
            document_date("le 17 décembre 2024", TODAY()),
            Some(d(2024, 12, 17))
        );
    }

    #[test]
    fn echeances_et_naissances_ecartees() {
        let t = "Échéance : 30.01.2024\nDate de naissance : 02.02.1980\nBerne, le 10.01.2024";
        assert_eq!(document_date(t, TODAY()), Some(d(2024, 1, 10)));
        // Date future (échéance) ignorée.
        assert_eq!(document_date("payable jusqu'au 31.01.2027", TODAY()), None);
        // Dates impossibles ignorées.
        assert_eq!(document_date("31.02.2024 et 45.13.2024", TODAY()), None);
    }

    #[test]
    fn la_premiere_date_l_emporte_a_score_egal() {
        let t = "12.11.2024 blabla\n\n\nRéf. 03.04.2023";
        assert_eq!(document_date(t, TODAY()), Some(d(2024, 11, 12)));
    }
}
