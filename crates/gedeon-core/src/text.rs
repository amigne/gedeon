//! Outils de texte : repliement (minuscules sans accents) et recherche de mots.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Minuscules, sans accents, ligatures « œ/æ » développées, « ß » → « ss ».
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.nfd() {
        if is_combining_mark(c) {
            continue;
        }
        match c {
            'œ' | 'Œ' => out.push_str("oe"),
            'æ' | 'Æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '\u{2019}' | '\u{2018}' => out.push('\''),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Nombre d'occurrences de `needle` (déjà replié) dans `haystack` (déjà replié),
/// comme mot ou suite de mots entiers.
pub fn count_words(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    haystack
        .match_indices(needle)
        .filter(|(i, _)| {
            boundary(haystack[..*i].chars().next_back())
                && boundary(haystack[i + needle.len()..].chars().next())
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repliement() {
        assert_eq!(
            fold("Électricité  ŒUVRE Straße"),
            "electricite  oeuvre strasse"
        );
        assert_eq!(fold("Impôts l’État"), "impots l'etat");
    }

    #[test]
    fn mots_entiers() {
        let t = fold("Swisscom SA, Swisscom (Suisse) — swisscomblue");
        assert_eq!(count_words(&t, "swisscom"), 2);
        assert_eq!(count_words(&t, "swisscom sa"), 1);
        assert_eq!(count_words(&t, "sa"), 1);
    }
}
