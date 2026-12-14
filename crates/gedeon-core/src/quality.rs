//! Qualité de lecture estimée sans IA (F-63) : part de mots « plausibles » dans le
//! texte lu. Une lecture ratée (ticket thermique pâli, photo de travers) produit des
//! fragments sans voyelle, des majuscules au milieu des mots, des lettres isolées et
//! des signes parasites ; un texte bien lu, presque uniquement des mots ordinaires.
//!
//! Les nombres, montants et dates ne comptent pas : ils ne disent rien de la lecture.

/// En dessous : lecture douteuse.
pub const DOUBTFUL_BELOW: f32 = 0.7;
/// Nombre minimal de mots comptés pour juger.
const MIN_WORDS: usize = 12;

const VOWELS: &str = "aeiouyàâäéèêëîïôöùûüÿæœáíóú";

#[derive(Debug, PartialEq, Eq)]
enum Token {
    /// Mot ordinaire.
    Plausible,
    /// Fragment improbable.
    Noise,
    /// Ne compte pas (nombre, montant, sigle court…).
    Neutral,
}

fn is_vowel(c: char) -> bool {
    VOWELS.contains(c.to_lowercase().next().unwrap_or(c))
}

fn classify(raw: &str) -> Token {
    // Ponctuation autour du mot retirée ; reste seulement de la ponctuation : bruit.
    let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
    if w.is_empty() {
        let lone = raw.chars().all(|c| {
            matches!(
                c,
                '-' | '–' | '—' | ':' | '/' | '+' | '*' | '=' | '#' | '%' | '&' | '€' | '$'
            )
        });
        return if lone && raw.chars().count() <= 3 {
            Token::Neutral
        } else {
            Token::Noise
        };
    }
    let letters = w.chars().filter(|c| c.is_alphabetic()).count();
    let digits = w.chars().filter(char::is_ascii_digit).count();
    if letters == 0 {
        return Token::Neutral;
    }
    if digits > 0 {
        // « 500g », « 2x », « 12h30 », « CHE-123… » : nombre et unité, ou référence.
        let trailing_unit =
            w.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '\''));
        if trailing_unit.chars().all(char::is_alphabetic) && trailing_unit.chars().count() <= 3 {
            return Token::Neutral;
        }
        if w.contains('-') || w.contains('.') || w.contains('/') {
            return Token::Neutral;
        }
        return Token::Noise;
    }
    // Mot composé ou élidé : chaque partie doit être plausible.
    let parts: Vec<&str> = w
        .split(['\'', '’', '-'])
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > 1 {
        let all = parts.iter().all(|p| {
            p.chars().count() == 1 && "ldjnmstcqu".contains(p.to_lowercase().as_str())
                || classify(p) != Token::Noise
        });
        return if all { Token::Plausible } else { Token::Noise };
    }
    let n = w.chars().count();
    if n == 1 {
        // Lettres isolées courantes en français, allemand et anglais.
        return if "aàyoIi".contains(w) {
            Token::Plausible
        } else {
            Token::Noise
        };
    }
    if n > 30 || !w.chars().all(char::is_alphabetic) {
        return Token::Noise;
    }
    let upper = w.chars().filter(|c| c.is_uppercase()).count();
    if upper == n {
        // Sigle ou titre en capitales : il lui faut une voyelle s'il est long.
        return if n <= 4 || w.chars().any(is_vowel) {
            Token::Plausible
        } else {
            Token::Noise
        };
    }
    // Majuscule après une minuscule (« hrTicle ») : lecture ratée.
    let mut prev_lower = false;
    for c in w.chars() {
        if c.is_uppercase() && prev_lower {
            return Token::Noise;
        }
        prev_lower = c.is_lowercase();
    }
    if !w.chars().any(is_vowel) {
        return Token::Noise;
    }
    // Plus de cinq consonnes de suite (« Angstschweiß » en a sept, mais c'est rare).
    let mut run = 0;
    for c in w.chars() {
        run = if is_vowel(c) { 0 } else { run + 1 };
        if run > 5 {
            return Token::Noise;
        }
    }
    Token::Plausible
}

/// Qualité d'un texte : part de mots plausibles, `None` s'il y a trop peu de mots.
pub fn score(text: &str) -> Option<f32> {
    let (mut good, mut counted) = (0usize, 0usize);
    for t in text.split_whitespace() {
        match classify(t) {
            Token::Plausible => {
                good += 1;
                counted += 1;
            }
            Token::Noise => counted += 1,
            Token::Neutral => {}
        }
    }
    if counted < MIN_WORDS {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let s = good as f32 / counted as f32;
    Some((s * 1000.0).round() / 1000.0)
}

/// Qualité de chaque page (pages séparées par un saut de page).
pub fn page_scores(text: &str) -> Vec<Option<f32>> {
    text.split('\u{c}').map(score).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texte_bien_lu() {
        let t = "Madame, nous vous confirmons la modification de votre contrat d'assurance \
                 ménage au 1er janvier 2027. La somme d'assurance passe à CHF 80'000.– \
                 Les autres conditions restent inchangées. Meilleures salutations. \
                 Sehr geehrte Damen und Herren, vielen Dank für Ihre Bestellung.";
        assert!(score(t).unwrap() > 0.95, "{:?}", score(t));
    }

    #[test]
    fn ticket_mal_lu() {
        let t = "hrTicle duant Prin 12.90 niyau ('afrosage 1 Durgg garantie |l ,. \
                 ii— tl1 rrnn Q0 BOULANGFRIE d.u PONT vvx 14.50 Crsnt ~~ ;; Tqrte \
                 aux pmmmmes 6.90 ^^ lI1l TOTAI CHE 14.5O";
        assert!(score(t).unwrap() < DOUBTFUL_BELOW, "{:?}", score(t));
    }

    #[test]
    fn nombres_neutres_et_peu_de_mots() {
        assert_eq!(score("12.50 14.03.2025 CHF 2x 500g"), None);
        assert_eq!(classify("500g"), Token::Neutral);
        assert_eq!(classify("l'assurance"), Token::Plausible);
        assert_eq!(classify("hrTicle"), Token::Noise);
        assert_eq!(classify("TVA"), Token::Plausible);
        let pages = page_scores("un deux\u{c}texte");
        assert_eq!(pages.len(), 2);
    }
}
