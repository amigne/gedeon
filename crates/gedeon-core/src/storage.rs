//! Stockage des fichiers sur disque, dans une arborescence lisible :
//!
//! ```text
//! <data_dir>/documents/AAAA/MM/<id>/01-facture.pdf
//!                                  /metadata.json
//! <data_dir>/tmp/                  (téléversements en cours)
//! ```
//!
//! Les fichiers sont d'abord écrits dans `tmp/` (empreinte et taille calculées
//! au fil de l'eau), puis déplacés atomiquement à leur place définitive.

use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Datelike, Utc};
use sha2::{Digest, Sha256};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::{Error, Result};

/// Crée un dossier (et ses parents manquants) accessible au seul propriétaire (0700).
pub async fn create_private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .await?;
    Ok(())
}

/// Crée un fichier neuf lisible par son seul propriétaire (0600) ; erreur s'il existe.
pub fn create_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Préfixe, dans `tmp/`, du dossier d'un document en cours de suppression définitive.
const PURGED: &str = "purge-";

/// Nombre d'octets conservés pour identifier le type réel du fichier.
const SNIFF_LEN: usize = 8192;

#[derive(Debug, Clone)]
pub struct Storage {
    root: PathBuf,
}

impl Storage {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            root: data_dir.into(),
        }
    }

    fn documents_dir(&self) -> PathBuf {
        self.root.join("documents")
    }

    fn tmp_dir(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// Données régénérables (vignettes) : exclues des sauvegardes.
    fn thumbnails_dir(&self) -> PathBuf {
        self.root.join("cache").join("thumbnails")
    }

    pub fn thumbnail_path(&self, file_id: Uuid) -> PathBuf {
        self.thumbnails_dir().join(format!("{file_id}.jpg"))
    }

    /// Range une vignette produite dans un dossier de travail.
    pub async fn put_thumbnail(&self, file_id: Uuid, src: &Path) -> Result<()> {
        fs::create_dir_all(self.thumbnails_dir()).await?;
        fs::rename(src, self.thumbnail_path(file_id)).await?;
        Ok(())
    }

    pub async fn remove_thumbnail(&self, file_id: Uuid) {
        let _ = fs::remove_file(self.thumbnail_path(file_id)).await;
        let _ = fs::remove_dir_all(self.page_thumbnails_dir(file_id)).await;
    }

    fn page_thumbnails_dir(&self, file_id: Uuid) -> PathBuf {
        self.root
            .join("cache")
            .join("pages")
            .join(file_id.to_string())
    }

    /// Miniature d'une page (outil de découpage), en cache.
    pub fn page_thumbnail_path(&self, file_id: Uuid, page: u32) -> PathBuf {
        self.page_thumbnails_dir(file_id)
            .join(format!("{page}.jpg"))
    }

    pub async fn put_page_thumbnail(&self, file_id: Uuid, page: u32, src: &Path) -> Result<()> {
        fs::create_dir_all(self.page_thumbnails_dir(file_id)).await?;
        fs::rename(src, self.page_thumbnail_path(file_id, page)).await?;
        Ok(())
    }

    /// Dossier de travail temporaire (sur le même disque que les documents,
    /// pour des déplacements atomiques). À supprimer avec `remove_work_dir`.
    /// Accessible au seul compte de Gedeon (0700) : il peut contenir l'export de la
    /// base pendant une sauvegarde ou une restauration.
    pub async fn work_dir(&self) -> Result<PathBuf> {
        let dir = self.tmp_dir().join(format!("work-{}", Uuid::now_v7()));
        create_private_dir(&dir).await?;
        Ok(dir)
    }

    /// Supprime les dossiers de travail abandonnés (au démarrage du worker uniquement :
    /// le serveur peut redémarrer pendant qu'un traitement est en cours).
    pub async fn clean_work_dirs(&self) -> Result<()> {
        let tmp = self.tmp_dir();
        fs::create_dir_all(&tmp).await?;
        let mut entries = fs::read_dir(&tmp).await?;
        while let Some(e) = entries.next_entry().await? {
            if e.file_name().to_string_lossy().starts_with("work-") {
                let _ = fs::remove_dir_all(e.path()).await;
            }
        }
        Ok(())
    }

    pub async fn remove_work_dir(&self, dir: &Path) {
        if dir.starts_with(self.tmp_dir()) {
            let _ = fs::remove_dir_all(dir).await;
        }
    }

    /// Place un fichier dérivé (version OCR) dans le dossier du document, en
    /// remplaçant une version précédente.
    pub async fn put_derived(&self, src: &Path, rel_dir: &str, name: &str) -> Result<()> {
        let dest = self.file_path(rel_dir, name)?;
        fs::rename(src, dest).await?;
        Ok(())
    }

    /// Crée les dossiers de travail. Ne supprime rien : les commandes d'administration
    /// l'appellent pendant que le serveur reçoit des fichiers (issue #173).
    pub async fn init(&self) -> Result<()> {
        fs::create_dir_all(self.documents_dir()).await?;
        fs::create_dir_all(self.tmp_dir()).await?;
        Ok(())
    }

    /// Supprime les téléversements abandonnés par un arrêt brutal : fichiers `.part` que
    /// plus rien n'écrit depuis `max_age`. Le serveur et le worker en écrivent tous deux ;
    /// l'âge seul distingue ceux qui sont en cours.
    pub async fn clean_uploads(&self, max_age: std::time::Duration) -> Result<u64> {
        let mut removed = 0;
        let mut entries = fs::read_dir(self.tmp_dir()).await?;
        while let Some(e) = entries.next_entry().await? {
            if !e.file_name().to_string_lossy().ends_with(".part") {
                continue;
            }
            // Fichier placé ou supprimé entre-temps : ignoré.
            let Ok(modified) = e.metadata().await.and_then(|m| m.modified()) else {
                continue;
            };
            if modified.elapsed().is_ok_and(|age| age >= max_age)
                && fs::remove_file(e.path()).await.is_ok()
            {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Dossier relatif d'un document : `AAAA/MM/<id>`.
    pub fn document_rel_dir(id: Uuid, at: DateTime<Utc>) -> String {
        format!("{:04}/{:02}/{id}", at.year(), at.month())
    }

    /// Chemin absolu d'un dossier de document. Refuse tout chemin sortant de la racine.
    pub fn document_dir(&self, rel: &str) -> Result<PathBuf> {
        let rel_path = Path::new(rel);
        if rel.is_empty()
            || !rel_path
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(Error::Validation(format!(
                "chemin de stockage invalide : {rel}"
            )));
        }
        Ok(self.documents_dir().join(rel_path))
    }

    pub fn file_path(&self, rel_dir: &str, stored_name: &str) -> Result<PathBuf> {
        if stored_name.is_empty()
            || stored_name.contains(['/', '\\'])
            || stored_name.starts_with('.')
        {
            return Err(Error::Validation("nom de fichier invalide".into()));
        }
        Ok(self.document_dir(rel_dir)?.join(stored_name))
    }

    /// Ouvre un téléversement limité à `max_size` octets.
    pub async fn begin_upload(&self, max_size: u64) -> Result<Upload> {
        let tmp = self.tmp_dir();
        fs::create_dir_all(&tmp).await?;
        let path = tmp.join(format!("{}.part", Uuid::now_v7()));
        let file = fs::File::create(&path).await?;
        Ok(Upload {
            path,
            file: Some(file),
            hasher: Sha256::new(),
            size: 0,
            max_size,
            head: Vec::with_capacity(SNIFF_LEN),
            text: Some(crate::plaintext::TextScan::default()),
        })
    }

    /// Place des octets en mémoire (pièce jointe d'un courriel) dans la zone de dépôt.
    pub async fn stage_bytes(&self, data: &[u8], limit: u64) -> Result<StagedFile> {
        let mut up = self.begin_upload(limit).await?;
        for chunk in data.chunks(64 * 1024) {
            up.write(chunk).await?;
        }
        up.finish().await
    }

    /// Copie un fichier existant dans la zone de dépôt (découpage, fusion, détachement).
    pub async fn stage_copy(&self, src: &Path) -> Result<StagedFile> {
        let input = fs::File::open(src).await?.into_std().await;
        self.stage_file(input, u64::MAX).await
    }

    /// Empreinte SHA-256 d'un fichier enregistré.
    pub async fn sha256(&self, path: &Path) -> Result<[u8; 32]> {
        use tokio::io::AsyncReadExt;
        let mut input = fs::File::open(path).await?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = input.read(&mut buf).await?;
            if n == 0 {
                return Ok(hasher.finalize().into());
            }
            hasher.update(&buf[..n]);
        }
    }

    /// Copie dans la zone de dépôt depuis un fichier déjà ouvert (dossier surveillé :
    /// ouvert sans suivre de lien, puis contrôlé), dans la limite de `limit` octets.
    pub async fn stage_file(&self, input: std::fs::File, limit: u64) -> Result<StagedFile> {
        use tokio::io::AsyncReadExt;
        let mut input = fs::File::from_std(input);
        let mut up = self.begin_upload(limit).await?;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = input.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            up.write(&buf[..n]).await?;
        }
        up.finish().await
    }

    /// Place un fichier téléversé dans le dossier du document, sans jamais écraser un
    /// fichier existant : si le nom est pris, un numéro est ajouté. Retourne le nom
    /// donné.
    pub async fn commit(
        &self,
        mut staged: StagedFile,
        rel_dir: &str,
        stored_name: &str,
    ) -> Result<String> {
        let (stem, ext) = stored_name.rsplit_once('.').unwrap_or((stored_name, ""));
        for n in 1..=50 {
            let name = match n {
                1 => stored_name.to_owned(),
                _ if ext.is_empty() => format!("{stem}-{n}"),
                _ => format!("{stem}-{n}.{ext}"),
            };
            let dest = self.file_path(rel_dir, &name)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).await?;
            }
            // Nom réservé par un fichier vide (création exclusive), puis remplacé : un
            // renommage seul écraserait un fichier créé entre-temps.
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
                .await
            {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
            if let Err(e) = fs::rename(&staged.path, &dest).await {
                let _ = fs::remove_file(&dest).await;
                return Err(e.into());
            }
            // Placé : rien à supprimer à la destruction.
            staged.path = PathBuf::new();
            return Ok(name);
        }
        Err(Error::Conflict(format!(
            "le fichier {stored_name} existe déjà"
        )))
    }

    /// Écrit `metadata.json` de façon atomique (fichier temporaire puis renommage). Le nom
    /// temporaire est propre à chaque écriture : le serveur et le worker peuvent écrire en
    /// même temps (issue #179).
    pub async fn write_metadata(&self, rel_dir: &str, metadata: &serde_json::Value) -> Result<()> {
        let dir = self.document_dir(rel_dir)?;
        fs::create_dir_all(&dir).await?;
        let bytes = serde_json::to_vec_pretty(metadata)
            .map_err(|e| Error::Validation(format!("métadonnées : {e}")))?;
        let tmp = dir.join(format!(".metadata.json.{}.tmp", Uuid::now_v7()));
        let written = async {
            let mut f = fs::File::create(&tmp).await?;
            f.write_all(&bytes).await?;
            f.sync_all().await?;
            drop(f);
            fs::rename(&tmp, dir.join("metadata.json")).await
        }
        .await;
        if written.is_err() {
            let _ = fs::remove_file(&tmp).await;
        }
        Ok(written?)
    }

    pub async fn remove_file(&self, rel_dir: &str, stored_name: &str) -> Result<()> {
        match fs::remove_file(self.file_path(rel_dir, stored_name)?).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    fn purged_dir(&self, id: Uuid) -> PathBuf {
        self.tmp_dir().join(format!("{PURGED}{id}"))
    }

    /// Écarte le dossier d'un document à supprimer : déplacé d'un coup dans `tmp/`, hors
    /// de l'arborescence des documents (une reconstruction ne le recréerait pas). Un
    /// dossier déjà absent n'est pas une erreur.
    pub async fn set_aside(&self, id: Uuid, rel_dir: &str) -> Result<()> {
        let src = self.document_dir(rel_dir)?;
        fs::create_dir_all(self.tmp_dir()).await?;
        match fs::rename(src, self.purged_dir(id)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Remet en place un dossier écarté dont le document n'a finalement pas été supprimé.
    /// Si le dossier a été recréé entre-temps (`metadata.json`), ses fichiers sont gardés.
    pub async fn put_back(&self, id: Uuid, rel_dir: &str) -> Result<()> {
        let src = self.purged_dir(id);
        let dest = self.document_dir(rel_dir)?;
        if !fs::try_exists(&src).await? {
            return Ok(());
        }
        fs::create_dir_all(&dest).await?;
        let mut entries = fs::read_dir(&src).await?;
        while let Some(e) = entries.next_entry().await? {
            let to = dest.join(e.file_name());
            if !fs::try_exists(&to).await? {
                fs::rename(e.path(), to).await?;
            }
        }
        fs::remove_dir_all(&src).await?;
        Ok(())
    }

    /// Efface un dossier écarté, une fois le document supprimé de la base.
    pub async fn remove_set_aside(&self, id: Uuid) -> Result<()> {
        match fs::remove_dir_all(self.purged_dir(id)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Documents dont le dossier est écarté (suppression en cours ou interrompue).
    pub async fn list_set_aside(&self) -> Result<Vec<Uuid>> {
        let mut out = Vec::new();
        let mut entries = match fs::read_dir(self.tmp_dir()).await {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        while let Some(e) = entries.next_entry().await? {
            let name = e.file_name().to_string_lossy().into_owned();
            out.extend(
                name.strip_prefix(PURGED)
                    .and_then(|n| n.parse::<Uuid>().ok()),
            );
        }
        Ok(out)
    }

    /// Supprime définitivement le dossier d'un document.
    pub async fn remove_document_dir(&self, rel_dir: &str) -> Result<()> {
        match fs::remove_dir_all(self.document_dir(rel_dir)?).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

/// Téléversement en cours d'écriture.
pub struct Upload {
    path: PathBuf,
    file: Option<fs::File>,
    hasher: Sha256,
    size: u64,
    max_size: u64,
    head: Vec<u8>,
    /// Examen du contenu comme texte, tant que la taille permise pour un fichier texte
    /// n'est pas dépassée.
    text: Option<crate::plaintext::TextScan>,
}

impl Upload {
    pub async fn write(&mut self, chunk: &[u8]) -> Result<()> {
        self.size += chunk.len() as u64;
        if self.size > self.max_size {
            return Err(Error::Validation(format!(
                "fichier trop volumineux (maximum {} Mo)",
                self.max_size / 1024 / 1024
            )));
        }
        if self.head.len() < SNIFF_LEN {
            let n = (SNIFF_LEN - self.head.len()).min(chunk.len());
            self.head.extend_from_slice(&chunk[..n]);
        }
        if self.size > crate::plaintext::MAX_BYTES as u64 {
            self.text = None;
        } else if let Some(t) = self.text.as_mut() {
            t.update(chunk);
        }
        self.hasher.update(chunk);
        self.file
            .as_mut()
            .expect("téléversement ouvert")
            .write_all(chunk)
            .await?;
        Ok(())
    }

    pub async fn finish(mut self) -> Result<StagedFile> {
        let file = self.file.take().expect("téléversement ouvert");
        file.sync_all().await?;
        drop(file);
        Ok(StagedFile {
            path: std::mem::take(&mut self.path),
            sha256: std::mem::take(&mut self.hasher).finalize().into(),
            size: self.size,
            head: std::mem::take(&mut self.head),
            // Au-delà de la taille d'un fichier texte, le début seul en décide : le
            // fichier est alors refusé comme texte trop volumineux (message plus clair
            // que « type non pris en charge »).
            text: match self.text.take() {
                Some(t) => t.finish(),
                None => crate::plaintext::charset(&self.head),
            },
        })
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        // Téléversement interrompu : le fichier partiel est supprimé.
        if !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Fichier téléversé, en attente de placement.
#[derive(Debug)]
pub struct StagedFile {
    path: PathBuf,
    pub sha256: [u8; 32],
    pub size: u64,
    pub head: Vec<u8>,
    /// Encodage du fichier entier s'il peut être du texte ; au-delà de 5 Mo, de son
    /// début seulement (le fichier sera refusé comme trop volumineux).
    pub text: Option<crate::plaintext::Charset>,
}

impl StagedFile {
    /// Abandonne le fichier (doublon, type refusé…).
    pub async fn discard(mut self) {
        let _ = fs::remove_file(std::mem::take(&mut self.path)).await;
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        // Fichier ni placé ni abandonné explicitement (erreur en cours de dépôt) :
        // il ne doit pas rester dans la zone temporaire.
        if !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Types de fichiers acceptés, identifiés par leur contenu (et non leur extension).
/// `head` : début du fichier ; `text` : encodage du fichier **entier** s'il est du
/// texte (voir [`StagedFile::text`]). Retourne le type MIME et l'extension normalisée.
pub fn detect_mime(
    head: &[u8],
    text: Option<crate::plaintext::Charset>,
    original_name: &str,
) -> Option<(&'static str, &'static str)> {
    const ALLOWED: &[(&str, &str)] = &[
        ("application/pdf", "pdf"),
        ("image/jpeg", "jpg"),
        ("image/png", "png"),
        ("image/tiff", "tif"),
        ("image/heif", "heic"),
        ("image/webp", "webp"),
        (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "docx",
        ),
        ("application/vnd.oasis.opendocument.text", "odt"),
    ];
    if let Some(kind) = infer::get(head) {
        return ALLOWED
            .iter()
            .copied()
            .find(|(m, _)| *m == kind.mime_type());
    }
    // Texte brut (Markdown compris, jamais interprété) : extension, puis contenu en
    // UTF-8 ou Windows-1252 / Latin-1 (voir `plaintext`). Le HTML n'est pas accepté.
    let lower = original_name.to_lowercase();
    let is_text = (lower.ends_with(".txt") || lower.ends_with(".md")) && text.is_some();
    is_text.then_some(("text/plain", "txt"))
}

/// Taille maximale d'un fichier accepté selon son type, au-delà de la limite générale
/// (`storage.max_file_mb`) : [`crate::plaintext::MAX_BYTES`] pour le texte, dont le
/// contenu est entièrement indexé et rendu en PDF. Retourne le motif du refus.
pub fn check_type_size(mime: &str, size: u64) -> std::result::Result<(), String> {
    let max = crate::plaintext::MAX_BYTES as u64;
    if mime == "text/plain" && size > max {
        return Err(format!(
            "fichier texte trop volumineux ({} Mo au plus)",
            max / (1024 * 1024)
        ));
    }
    Ok(())
}

/// Nom de fichier lisible et sûr : `NN-nom-original.ext`.
pub fn stored_name(position: usize, original_name: &str, ext: &str) -> String {
    let base = Path::new(original_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut clean: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    while clean.contains("--") {
        clean = clean.replace("--", "-");
    }
    // Bornes en caractères et en octets : 255 octets par nom sur disque, dont le numéro,
    // l'extension et le suffixe de la version OCR (issue #150).
    let clean = clean.trim_matches(['-', '.']);
    let end = clean
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .take(100)
        .take_while(|end| *end <= 200)
        .last()
        .unwrap_or(0);
    let clean = clean[..end].to_owned();
    let clean = if clean.is_empty() {
        "fichier".to_owned()
    } else {
        clean
    };
    format!("{:02}-{clean}.{ext}", position + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sniff(bytes: &[u8], name: &str) -> Option<(&'static str, &'static str)> {
        detect_mime(bytes, crate::plaintext::charset(bytes), name)
    }

    #[test]
    fn noms_de_fichiers_surs() {
        assert_eq!(
            stored_name(0, "Facture EDF (mars).PDF", "pdf"),
            "01-Facture-EDF-mars.pdf"
        );
        assert_eq!(stored_name(1, "../../etc/passwd", "txt"), "02-passwd.txt");
        assert_eq!(stored_name(2, "", "pdf"), "03-fichier.pdf");
        assert_eq!(stored_name(0, "Été_2025.jpg", "jpg"), "01-Été_2025.jpg");
        // Écriture à 3 ou 4 octets par caractère : le nom tient sur le disque.
        let long = stored_name(0, &format!("{}.pdf", "領収書".repeat(80)), "pdf");
        assert!(long.len() <= 210 && long.ends_with(".pdf"), "{long}");
        assert_eq!(stored_name(0, &"a".repeat(300), "pdf").len(), 107);
    }

    #[test]
    fn chemins_contenus_dans_la_racine() {
        let s = Storage::new("/data");
        assert!(s.document_dir("2026/12/abc").is_ok());
        assert!(s.document_dir("../etc").is_err());
        assert!(s.document_dir("/etc").is_err());
        assert!(s.file_path("2026/12/abc", "../x").is_err());
        assert!(s.file_path("2026/12/abc", ".metadata.json.tmp").is_err());
    }

    #[test]
    fn detection_du_type_par_le_contenu() {
        assert_eq!(
            sniff(b"%PDF-1.7\n...", "x.bin"),
            Some(("application/pdf", "pdf"))
        );
        assert_eq!(
            sniff(b"\x89PNG\r\n\x1a\n....", "x.pdf").map(|m| m.0),
            Some("image/png")
        );
        assert_eq!(
            sniff("Bonjour, été".as_bytes(), "note.txt").map(|m| m.0),
            Some("text/plain")
        );
        // Exécutable renommé : refusé.
        assert_eq!(sniff(b"MZ\x90\x00\x03\x00\x00\x00", "facture.pdf"), None);
        assert_eq!(sniff(b"<html><script>", "page.html"), None);
        // Texte en Latin-1 / Windows-1252 (corps de courriel, ancien fichier) : accepté.
        assert_eq!(
            sniff(b"Re\xE7u le 3 ao\xFBt : 12 \x80", "message.txt").map(|m| m.0),
            Some("text/plain")
        );
        assert_eq!(
            sniff(b"\xEF\xBB\xBF# Notes", "notes.md").map(|m| m.0),
            Some("text/plain")
        );
        // Binaire renommé en .txt, ou texte sans extension reconnue : refusé.
        assert_eq!(sniff(b"\x01\x02\xFF\xFE", "x.txt"), None);
        assert_eq!(sniff(b"abc\0def", "x.txt"), None);
        assert_eq!(sniff(b"Bonjour", "x.csv"), None);
        // Fichier vide : reconnu (le refus « fichier vide » vient ensuite).
        assert_eq!(sniff(b"", "vide.txt").map(|m| m.0), Some("text/plain"));
    }

    #[test]
    fn taille_maximale_du_texte() {
        let max = crate::plaintext::MAX_BYTES as u64;
        assert!(check_type_size("text/plain", max).is_ok());
        let err = check_type_size("text/plain", max + 1).unwrap_err();
        assert_eq!(err, "fichier texte trop volumineux (5 Mo au plus)");
        assert!(check_type_size("application/pdf", max * 10).is_ok());
    }

    #[tokio::test]
    async fn dossier_de_travail_prive_et_nettoye() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(dir.path());
        s.init().await.unwrap();
        let work = s.work_dir().await.unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&work), 0o700);
        // Export de la base (sauvegarde, restauration) : dossier 0700, fichiers 0600.
        let db = work.join("db");
        create_private_dir(&db).await.unwrap();
        assert_eq!(mode(&db), 0o700);
        let copy = db.join("users.copy");
        drop(create_private_file(&copy).unwrap());
        assert_eq!(mode(&copy), 0o600);
        // Jamais d'écrasement d'un fichier existant.
        assert!(create_private_file(&copy).is_err());
        // Restes d'un arrêt brutal : supprimés au démarrage du worker.
        let other = dir.path().join("tmp/televersement");
        std::fs::write(&other, b"x").unwrap();
        s.clean_work_dirs().await.unwrap();
        assert!(!work.exists());
        assert!(other.exists());
    }

    /// Une commande `gedeon` lancée pendant un dépôt ne supprime pas son fichier (#173).
    #[tokio::test]
    async fn televersement_en_cours_epargne() {
        use std::time::{Duration, SystemTime};
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(dir.path());
        s.init().await.unwrap();
        let mut up = s.begin_upload(1024).await.unwrap();
        up.write(b"%PDF-1.4").await.unwrap();
        let old = dir.path().join("tmp/ancien.part");
        let f = std::fs::File::create(&old).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(90_000))
            .unwrap();
        // Autre processus sur les mêmes données.
        Storage::new(dir.path()).init().await.unwrap();
        assert!(old.exists());
        let day = Duration::from_secs(86_400);
        assert_eq!(s.clean_uploads(day).await.unwrap(), 1);
        assert!(!old.exists());
        let staged = up.finish().await.unwrap();
        s.commit(staged, "2026/12/abc", "01-a.pdf").await.unwrap();
    }

    #[tokio::test]
    async fn televersement_puis_placement() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(dir.path());
        s.init().await.unwrap();
        let mut up = s.begin_upload(1024).await.unwrap();
        up.write(b"%PDF-1.4 contenu").await.unwrap();
        let staged = up.finish().await.unwrap();
        assert_eq!(staged.size, 16);
        assert_eq!(
            staged.sha256,
            <[u8; 32]>::from(Sha256::digest(b"%PDF-1.4 contenu"))
        );
        s.commit(staged, "2026/12/abc", "01-a.pdf").await.unwrap();
        assert!(dir.path().join("documents/2026/12/abc/01-a.pdf").exists());
        // Nom déjà pris : rien n'est écrasé.
        let other = s.stage_bytes(b"%PDF-1.4 autre", 1024).await.unwrap();
        let name = s.commit(other, "2026/12/abc", "01-a.pdf").await.unwrap();
        assert_eq!(name, "01-a-2.pdf");
        let kept = std::fs::read(dir.path().join("documents/2026/12/abc/01-a.pdf")).unwrap();
        assert_eq!(kept, b"%PDF-1.4 contenu");
        s.write_metadata("2026/12/abc", &serde_json::json!({"titre": "x"}))
            .await
            .unwrap();
        assert!(
            dir.path()
                .join("documents/2026/12/abc/metadata.json")
                .exists()
        );
        s.remove_document_dir("2026/12/abc").await.unwrap();
        assert!(!dir.path().join("documents/2026/12/abc").exists());
    }

    /// Écritures simultanées de `metadata.json` : toutes réussissent, le fichier est
    /// entier et rien ne reste à côté (issue #179).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn metadata_ecrit_en_parallele() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(dir.path());
        s.init().await.unwrap();
        let tasks: Vec<_> = (0..40)
            .map(|i| {
                let s = s.clone();
                tokio::spawn(async move {
                    let v = serde_json::json!({ "n": i, "texte": "x".repeat(20_000) });
                    s.write_metadata("2026/12/abc", &v).await
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap().unwrap();
        }
        let doc = dir.path().join("documents/2026/12/abc");
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(doc.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(v["texte"].as_str().unwrap().len(), 20_000);
        assert_eq!(std::fs::read_dir(&doc).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn fichier_en_attente_supprime_s_il_est_abandonne() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(dir.path());
        s.init().await.unwrap();
        let staged = s.stage_bytes(b"%PDF-1.4 x", 1024).await.unwrap();
        assert_eq!(
            std::fs::read_dir(dir.path().join("tmp")).unwrap().count(),
            1
        );
        drop(staged);
        assert_eq!(
            std::fs::read_dir(dir.path().join("tmp")).unwrap().count(),
            0
        );
        // Un fichier placé n'est pas supprimé par la destruction.
        let staged = s.stage_bytes(b"%PDF-1.4 y", 1024).await.unwrap();
        s.commit(staged, "2026/12/abc", "01-a.pdf").await.unwrap();
        assert!(dir.path().join("documents/2026/12/abc/01-a.pdf").exists());
    }

    #[tokio::test]
    async fn limite_de_taille_et_nettoyage() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(dir.path());
        s.init().await.unwrap();
        let mut up = s.begin_upload(4).await.unwrap();
        assert!(up.write(b"12345").await.is_err());
        drop(up);
        assert_eq!(
            std::fs::read_dir(dir.path().join("tmp")).unwrap().count(),
            0
        );
    }
}
