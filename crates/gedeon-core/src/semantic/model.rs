//! Fichiers du modèle d'embeddings : téléchargement unique et vérification.
//!
//! Le modèle est `voyage-4-nano` (Apache 2.0) en ONNX quantifié 4 bits, tel que publié
//! par `onnx-community/voyage-4-nano-ONNX`, à une révision figée. Chaque fichier est
//! vérifié par sa taille et son empreinte SHA-256, inscrites ici : un miroir ou une
//! copie manuelle (installation hors ligne) conviennent s'ils sont identiques.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{Error, Result};

/// Identifiant enregistré avec chaque vecteur : un changement relance la vectorisation.
pub const MODEL_ID: &str = "voyage-4-nano-q4-512";

/// Révision figée du dépôt Hugging Face.
pub const DEFAULT_URL: &str = "https://huggingface.co/onnx-community/voyage-4-nano-ONNX/resolve/fb6f32cceb63b6eac92e1fdc08e00d03c41cdf5a/";

pub struct ModelFile {
    /// Chemin relatif à l'adresse de téléchargement.
    pub remote: &'static str,
    /// Nom dans le dossier du modèle.
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub const FILES: &[ModelFile] = &[
    ModelFile {
        remote: "tokenizer.json",
        name: "tokenizer.json",
        size: 9_116_486,
        sha256: "c40c3736449ad0f4084a187dfe16f6850b2a2933dfe041394f850608b2890140",
    },
    ModelFile {
        remote: "onnx/model_q4.onnx",
        name: "model_q4.onnx",
        size: 265_959,
        sha256: "2a2f390055b2ab4f17e9e57ee8a8f948f905ea33e9111af0b297c9d8d372b99a",
    },
    // Poids externes du graphe : même dossier, nom attendu par le graphe.
    ModelFile {
        remote: "onnx/model_q4.onnx_data",
        name: "model_q4.onnx_data",
        size: 243_001_344,
        sha256: "38e29a9146c9f94bacee268002d453d146fb21805826b0dd26074e2f0e886abf",
    },
];

pub const MODEL_FILE: &str = "model_q4.onnx";
pub const TOKENIZER_FILE: &str = "tokenizer.json";

/// Dossier propre à cette version du modèle.
pub fn dir(base: &Path) -> PathBuf {
    base.join(MODEL_ID)
}

async fn sha256_file(path: &Path) -> Result<String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || -> Result<String> {
        let mut f = std::fs::File::open(&path)?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = std::io::Read::read(&mut f, &mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(hex(&h.finalize()))
    })
    .await?
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Présence et taille de chaque fichier (contrôle rapide, au chargement).
pub fn present(dir: &Path) -> bool {
    FILES.iter().all(|f| {
        std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.is_file() && m.len() == f.size)
    })
}

/// Vérifie l'empreinte de chaque fichier présent ; retourne les fichiers manquants ou
/// invalides (ces derniers sont supprimés).
pub async fn verify(dir: &Path) -> Result<Vec<&'static ModelFile>> {
    let mut missing = Vec::new();
    for f in FILES {
        let path = dir.join(f.name);
        match tokio::fs::metadata(&path).await {
            Ok(m) if m.len() == f.size => {
                if sha256_file(&path).await? != f.sha256 {
                    tracing::warn!(fichier = f.name, "empreinte incorrecte : fichier supprimé");
                    tokio::fs::remove_file(&path).await?;
                    missing.push(f);
                }
            }
            Ok(_) => {
                tracing::warn!(fichier = f.name, "taille incorrecte : fichier supprimé");
                tokio::fs::remove_file(&path).await?;
                missing.push(f);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing.push(f),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(missing)
}

fn client() -> Result<reqwest::Client> {
    // Lecture : pas de délai global (fichier de 243 Mo), mais pas de blocage.
    crate::http::client(
        Duration::from_secs(120),
        None,
        crate::http::Redirects::HttpsOnly,
    )
}

async fn download(http: &reqwest::Client, base_url: &str, dir: &Path, f: &ModelFile) -> Result<()> {
    let url = format!("{}/{}", base_url.trim_end_matches('/'), f.remote);
    let part = dir.join(format!("{}.part", f.name));
    let fail = |e: String| Error::Processing(format!("téléchargement de {} : {e}", f.name));
    let mut resp = http
        .get(&url)
        .send()
        .await
        .map_err(|e| fail(e.without_url().to_string()))?;
    if !resp.status().is_success() {
        return Err(fail(format!("réponse HTTP {}", resp.status())));
    }
    let mut out = tokio::fs::File::create(&part).await?;
    let mut h = Sha256::new();
    let mut size = 0u64;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| fail(e.without_url().to_string()))?
    {
        size += chunk.len() as u64;
        if size > f.size {
            drop(out);
            let _ = tokio::fs::remove_file(&part).await;
            return Err(fail("fichier plus grand que prévu".into()));
        }
        h.update(&chunk);
        out.write_all(&chunk).await?;
    }
    out.sync_all().await?;
    drop(out);
    if size != f.size || hex(&h.finalize()) != f.sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(fail("empreinte SHA-256 incorrecte".into()));
    }
    tokio::fs::rename(&part, dir.join(f.name)).await?;
    Ok(())
}

/// Vérifie le modèle et télécharge ce qui manque. Retourne `true` si un
/// téléchargement a eu lieu.
pub async fn ensure(base: &Path, base_url: &str) -> Result<bool> {
    let dir = dir(base);
    tokio::fs::create_dir_all(&dir).await?;
    let missing = verify(&dir).await?;
    if missing.is_empty() {
        return Ok(false);
    }
    let http = client()?;
    for f in missing {
        tracing::info!(
            fichier = f.name,
            octets = f.size,
            "téléchargement du modèle"
        );
        download(&http, base_url, &dir, f).await?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn erreur_de_telechargement_sans_url() {
        // Miroir injoignable, avec des identifiants dans l'adresse : l'erreur (journalisée
        // et enregistrée en base) ne doit pas les contenir.
        let dir = tempfile::tempdir().unwrap();
        let err = download(
            &client().unwrap(),
            "https://utilisateur:motdepasse@127.0.0.1:1/miroir",
            dir.path(),
            &FILES[0],
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("téléchargement de tokenizer.json"), "{err}");
        assert!(!err.contains("motdepasse"), "{err}");
        assert!(!err.contains("127.0.0.1"), "{err}");
    }
}
