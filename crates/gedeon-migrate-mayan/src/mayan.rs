//! Client de l'API REST de Mayan EDMS 4.x (`/api/v4/`), en lecture seule.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use chrono::{DateTime, Utc};
use gedeon_core::storage::{StagedFile, Storage};
use reqwest::{StatusCode, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::config::MayanConfig;

/// Taille maximale d'une réponse JSON.
const MAX_JSON: usize = 32 * 1024 * 1024;
const PAGE_SIZE: u32 = 100;
const ATTEMPTS: u32 = 4;

#[derive(Debug, Clone, Serialize)]
pub struct MayanFile {
    pub id: i64,
    pub filename: String,
    pub mimetype: String,
    pub size: u64,
    /// Empreinte SHA-256 (hexadécimal) calculée par Mayan.
    pub checksum: String,
}

/// Document Mayan et ses éléments de classement.
#[derive(Debug, Clone, Serialize)]
pub struct MayanDoc {
    pub id: i64,
    pub label: String,
    pub description: String,
    pub created: DateTime<Utc>,
    pub doc_type: String,
    pub file: Option<MayanFile>,
    pub version_id: Option<i64>,
    pub metadata: Vec<(String, String)>,
    pub tags: Vec<String>,
    pub cabinets: Vec<String>,
    /// Nombre de fichiers (seul le plus récent est importé).
    pub file_count: u64,
}

#[derive(Deserialize)]
struct Page<T> {
    #[serde(default)]
    count: u64,
    next: Option<String>,
    results: Vec<T>,
}

#[derive(Deserialize)]
struct Labelled {
    label: String,
}

#[derive(Deserialize)]
pub struct ApiDocument {
    pub id: i64,
    #[serde(default)]
    label: String,
    #[serde(default)]
    description: Option<String>,
    datetime_created: DateTime<Utc>,
    document_type: Labelled,
    file_latest: Option<ApiFile>,
    version_active: Option<ApiId>,
}

#[derive(Deserialize)]
struct ApiFile {
    id: i64,
    #[serde(default)]
    filename: String,
    #[serde(default)]
    mimetype: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    checksum: String,
}

#[derive(Deserialize)]
struct ApiId {
    id: i64,
}

#[derive(Deserialize)]
struct ApiMetadata {
    metadata_type: ApiMetadataType,
    #[serde(default)]
    value: Option<String>,
}

#[derive(Deserialize)]
struct ApiMetadataType {
    name: String,
}

#[derive(Deserialize)]
struct ApiCabinet {
    #[serde(default)]
    full_path: Option<String>,
    label: String,
}

#[derive(Default, Deserialize)]
struct ApiOcr {
    #[serde(default)]
    content: String,
}

/// Élément de la structure Mayan (inventaire).
#[derive(Debug, Deserialize)]
pub struct Named {
    pub id: i64,
    #[serde(default)]
    pub label: String,
    /// Nom interne (types de métadonnées).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub full_path: Option<String>,
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
    auth: Arc<str>,
}

impl Client {
    pub fn new(cfg: &MayanConfig) -> anyhow::Result<Self> {
        let token = std::fs::read_to_string(&cfg.token_file)
            .with_context(|| format!("lecture du jeton {}", cfg.token_file.display()))?;
        let token = token.trim();
        if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
            bail!("jeton Mayan invalide dans {}", cfg.token_file.display());
        }
        let mut root = Url::parse(cfg.url.trim()).context("mayan.url invalide")?;
        let path = root.path().trim_end_matches('/');
        let path = path.strip_suffix("/api/v4").unwrap_or(path);
        let path = format!("{path}/");
        root.set_path(&path);
        root.set_query(None);
        root.set_fragment(None);
        let base = root.join("api/v4/")?;
        if base.scheme() == "http"
            && !matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "::1"))
        {
            eprintln!(
                "Attention : connexion à Mayan sans chiffrement (http://) — le jeton circule en clair."
            );
        }

        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        if let Some(ca) = &cfg.ca_file {
            use rustls::pki_types::{CertificateDer, pem::PemObject};
            let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(ca)
                .with_context(|| format!("lecture de {}", ca.display()))?
                .collect::<Result<_, _>>()
                .with_context(|| format!("certificats de {}", ca.display()))?;
            if certs.is_empty() {
                bail!("aucun certificat dans {}", ca.display());
            }
            for c in certs {
                roots.add(c).context("certificat d'autorité refusé")?;
            }
        }
        // ring : même fournisseur que le reste de Gedeon (pas d'aws-lc à compiler).
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();

        let mut builder = reqwest::Client::builder();
        if let (Some(ip), Some(host)) = (cfg.connect_address, base.host_str()) {
            // Port 0 : celui de l'URL est conservé.
            builder = builder.resolve(host, std::net::SocketAddr::new(ip, 0));
        }
        let http = builder
            .use_preconfigured_tls(tls)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(cfg.timeout_secs))
            .user_agent(concat!("gedeon-migrate-mayan/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            base,
            auth: format!("Token {token}").into(),
        })
    }

    fn api(&self, path: &str) -> anyhow::Result<Url> {
        Ok(self.base.join(path)?)
    }

    /// Les liens de pagination renvoyés par Mayan peuvent porter une adresse interne
    /// (proxy) : seuls le chemin et la requête sont repris, sous l'adresse configurée.
    fn rebase(&self, link: &str) -> anyhow::Result<Url> {
        let parsed = Url::parse(link).or_else(|_| self.base.join(link))?;
        if !parsed.path().starts_with(self.base.path()) {
            bail!("lien inattendu renvoyé par Mayan : {}", parsed.path());
        }
        let mut url = self.base.clone();
        url.set_path(parsed.path());
        url.set_query(parsed.query());
        Ok(url)
    }

    async fn send(&self, url: &Url) -> anyhow::Result<reqwest::Response> {
        let mut delay = Duration::from_secs(1);
        let mut last = None;
        for attempt in 1..=ATTEMPTS {
            let res = self
                .http
                .get(url.clone())
                .header(reqwest::header::AUTHORIZATION, &*self.auth)
                .header(reqwest::header::ACCEPT, "application/json, */*")
                .send()
                .await;
            match res {
                Ok(r) if r.status().is_success() => return Ok(r),
                Ok(r) if matches!(r.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
                    bail!(
                        "Mayan refuse l'accès ({}) : vérifiez le jeton et les droits du compte",
                        r.status()
                    )
                }
                Ok(r) if r.status() == StatusCode::NOT_FOUND => {
                    bail!("introuvable dans Mayan : {}", url.path())
                }
                Ok(r)
                    if r.status().is_server_error()
                        || r.status() == StatusCode::TOO_MANY_REQUESTS =>
                {
                    last = Some(anyhow!("{} : réponse {}", url.path(), r.status()));
                }
                Ok(r) => bail!("{} : réponse {}", url.path(), r.status()),
                Err(e) if e.is_timeout() || e.is_connect() || e.is_request() => {
                    last = Some(anyhow!("{} : {e}", url.path()));
                }
                Err(e) => return Err(anyhow!("{} : {e}", url.path())),
            }
            if attempt < ATTEMPTS {
                tokio::time::sleep(delay).await;
                delay *= 2;
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("{} : échec", url.path())))
    }

    async fn json<T: DeserializeOwned>(&self, url: &Url) -> anyhow::Result<T> {
        let mut res = self.send(url).await?;
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await? {
            if body.len() + chunk.len() > MAX_JSON {
                bail!("{} : réponse trop volumineuse", url.path());
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).with_context(|| format!("{} : réponse illisible", url.path()))
    }

    /// Tous les éléments d'une liste paginée.
    async fn all<T: DeserializeOwned>(&self, path: &str) -> anyhow::Result<Vec<T>> {
        let mut url = self.api(path)?;
        url.query_pairs_mut()
            .append_pair("page_size", &PAGE_SIZE.to_string());
        let mut out = Vec::new();
        loop {
            let page: Page<T> = self.json(&url).await?;
            out.extend(page.results);
            match page.next {
                Some(next) if !next.is_empty() => url = self.rebase(&next)?,
                _ => break,
            }
        }
        Ok(out)
    }

    /// Nombre d'éléments d'une liste paginée.
    pub async fn count(&self, path: &str) -> anyhow::Result<u64> {
        let mut url = self.api(path)?;
        url.query_pairs_mut().append_pair("page_size", "1");
        let page: Page<serde_json::Value> = self.json(&url).await?;
        Ok(page.count)
    }

    pub async fn list<T: DeserializeOwned>(&self, path: &str) -> anyhow::Result<Vec<T>> {
        self.all(path).await
    }

    pub async fn documents(&self) -> anyhow::Result<Vec<ApiDocument>> {
        self.all("documents/").await
    }

    /// Complète un document avec ses métadonnées, tags et cabinets.
    pub async fn details(&self, d: ApiDocument) -> anyhow::Result<MayanDoc> {
        let id = d.id;
        let metadata: Vec<ApiMetadata> = self.all(&format!("documents/{id}/metadata/")).await?;
        let tags: Vec<Labelled> = self.all(&format!("documents/{id}/tags/")).await?;
        let cabinets: Vec<ApiCabinet> = self.all(&format!("documents/{id}/cabinets/")).await?;
        let file_count = self.count(&format!("documents/{id}/files/")).await?;
        Ok(MayanDoc {
            id,
            label: d.label,
            description: d.description.unwrap_or_default(),
            created: d.datetime_created,
            doc_type: d.document_type.label,
            file: d.file_latest.map(|f| MayanFile {
                id: f.id,
                filename: f.filename,
                mimetype: f.mimetype,
                size: f.size,
                checksum: f.checksum.to_ascii_lowercase(),
            }),
            version_id: d.version_active.map(|v| v.id),
            metadata: metadata
                .into_iter()
                .map(|m| (m.metadata_type.name, m.value.unwrap_or_default()))
                .collect(),
            tags: tags.into_iter().map(|t| t.label).collect(),
            cabinets: cabinets
                .into_iter()
                .map(|c| c.full_path.filter(|p| !p.is_empty()).unwrap_or(c.label))
                .collect(),
            file_count,
        })
    }

    /// Télécharge le fichier le plus récent dans la zone de dépôt de Gedeon.
    pub async fn download(
        &self,
        doc: &MayanDoc,
        storage: &Storage,
        max_size: u64,
    ) -> anyhow::Result<StagedFile> {
        let file = doc.file.as_ref().ok_or_else(|| anyhow!("aucun fichier"))?;
        let url = self.api(&format!("documents/{}/files/{}/download/", doc.id, file.id))?;
        let mut res = self.send(&url).await?;
        let mut up = storage.begin_upload(max_size).await?;
        while let Some(chunk) = res.chunk().await? {
            up.write(&chunk).await?;
        }
        Ok(up.finish().await?)
    }

    /// Texte OCR de la version active, page par page (séparées par un saut de page).
    pub async fn text(&self, doc: &MayanDoc) -> anyhow::Result<String> {
        let Some(version) = doc.version_id else {
            return Ok(String::new());
        };
        #[derive(Deserialize)]
        struct ApiPage {
            id: i64,
            #[serde(default)]
            page_number: i64,
        }
        let mut pages: Vec<ApiPage> = self
            .all(&format!("documents/{}/versions/{version}/pages/", doc.id))
            .await?;
        pages.sort_by_key(|p| p.page_number);
        let mut parts = Vec::with_capacity(pages.len());
        for p in pages {
            let url = self.api(&format!(
                "documents/{}/versions/{version}/pages/{}/ocr/",
                doc.id, p.id
            ))?;
            let ocr: ApiOcr = match self.json(&url).await {
                Ok(o) => o,
                // Page jamais océrisée.
                Err(e) if e.to_string().starts_with("introuvable") => ApiOcr::default(),
                Err(e) => return Err(e),
            };
            parts.push(ocr.content.trim().to_owned());
        }
        Ok(parts.join("\n\u{c}\n").trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(url: &str) -> Client {
        let dir = tempfile::tempdir().unwrap();
        let token = dir.path().join("t");
        std::fs::write(&token, "abc\n").unwrap();
        Client::new(&MayanConfig {
            url: url.into(),
            token_file: token,
            ca_file: None,
            connect_address: None,
            concurrency: 1,
            timeout_secs: 5,
        })
        .unwrap()
    }

    #[test]
    fn adresses() {
        let c = client("https://mayan.example.org/");
        assert_eq!(c.base.as_str(), "https://mayan.example.org/api/v4/");
        let c = client("https://example.org/mayan/api/v4/");
        assert_eq!(c.base.as_str(), "https://example.org/mayan/api/v4/");
        let c = client("https://example.org/mayan");
        assert_eq!(c.base.as_str(), "https://example.org/mayan/api/v4/");
        // Lien de pagination interne : réécrit sous l'adresse configurée.
        let u = c
            .rebase("http://10.0.0.5:8000/mayan/api/v4/documents/?page=2&page_size=100")
            .unwrap();
        assert_eq!(
            u.as_str(),
            "https://example.org/mayan/api/v4/documents/?page=2&page_size=100"
        );
        assert!(c.rebase("http://evil.example/other/").is_err());
    }

    #[test]
    fn jeton_invalide() {
        let dir = tempfile::tempdir().unwrap();
        let token = dir.path().join("t");
        std::fs::write(&token, "a b").unwrap();
        let r = Client::new(&MayanConfig {
            url: "https://x.example".into(),
            token_file: token,
            ca_file: None,
            connect_address: None,
            concurrency: 1,
            timeout_secs: 5,
        });
        assert!(r.is_err());
    }
}
