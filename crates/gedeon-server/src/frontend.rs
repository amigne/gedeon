//! Service du frontend compilé (SPA statique) et politique de sécurité du contenu.
//!
//! SvelteKit insère un script de démarrage en ligne dans `index.html`. Plutôt
//! que d'autoriser `'unsafe-inline'`, on calcule au démarrage l'empreinte
//! SHA-256 de chaque script en ligne et on ne permet que celles-ci.
//!
//! Aucun style en ligne n'est permis (`style-src 'self'`) : ni élément `<style>`
//! ni attribut `style="…"`. Les styles dynamiques de l'interface passent par les
//! directives `style:` de Svelte, appliquées par le CSSOM, que la CSP n'encadre pas.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct Frontend {
    pub dir: PathBuf,
    pub index_html: String,
    pub csp: String,
}

impl Frontend {
    pub fn load(dir: &Path) -> std::io::Result<Self> {
        let index_html = std::fs::read_to_string(dir.join("index.html"))?;
        let csp = content_security_policy(&inline_script_hashes(&index_html));
        Ok(Self {
            dir: dir.to_owned(),
            index_html,
            csp,
        })
    }
}

/// Politique appliquée à toutes les réponses. `script_hashes` : empreintes
/// au format `sha256-…` des scripts en ligne autorisés.
pub fn content_security_policy(script_hashes: &[String]) -> String {
    let mut script_src = String::from("'self'");
    for h in script_hashes {
        script_src.push_str(&format!(" '{h}'"));
    }
    format!(
        "default-src 'self'; script-src {script_src}; style-src 'self'; \
         img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; \
         object-src 'none'; frame-src 'self'; frame-ancestors 'none'; \
         base-uri 'self'; form-action 'self'"
    )
}

/// Empreintes SHA-256 (base64) du contenu de chaque `<script>` sans `src`.
fn inline_script_hashes(html: &str) -> Vec<String> {
    let mut hashes = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<script") {
        let after = &rest[start..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let tag = &after[..tag_end];
        let body_start = tag_end + 1;
        let Some(close) = after[body_start..].find("</script>") else {
            break;
        };
        let body = &after[body_start..body_start + close];
        if !tag.contains(" src=") && !body.trim().is_empty() {
            let digest = Sha256::digest(body.as_bytes());
            hashes.push(format!("sha256-{}", STANDARD.encode(digest)));
        }
        rest = &after[body_start + close..];
    }
    hashes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empreinte_des_scripts_en_ligne_uniquement() {
        let html = r#"<script src="/a.js"></script><script>
            alert(1)
        </script><script type="module">x()</script>"#;
        let h = inline_script_hashes(html);
        assert_eq!(h.len(), 2);
        let attendu = STANDARD.encode(Sha256::digest(b"x()"));
        assert_eq!(h[1], format!("sha256-{attendu}"));
    }

    #[test]
    fn aucun_unsafe_ni_style_en_ligne() {
        let csp = content_security_policy(&["sha256-abc".into()]);
        assert!(csp.contains("script-src 'self' 'sha256-abc';"));
        assert!(csp.contains("style-src 'self';"));
        assert!(!csp.contains("unsafe"), "{csp}");
    }
}
