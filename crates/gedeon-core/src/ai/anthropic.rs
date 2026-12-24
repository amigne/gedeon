//! Appel à l'API Messages d'Anthropic, en HTTP direct (pas de SDK officiel en Rust).
//!
//! - réponse structurée par `output_config.format` (schéma JSON), validée ensuite
//!   strictement par l'appelant ; ni prefill, ni `temperature`/`top_p` ;
//! - `output_config.effort` fixé explicitement ;
//! - préfixe stable (consignes et listes du catalogue) marqué `cache_control` ;
//! - nouveaux essais sur 429, 5xx et 529 (surcharge), avec délai (`retry-after`
//!   s'il est fourni) ; jamais sur 400, 401, 403 ;
//! - `stop_reason` `refusal` et `max_tokens` traités à part.
//!
//! API Message Batches (F-62) : création, suivi, résultats (lus par `custom_id`) et
//! annulation ; les résultats sont toujours demandés à l'adresse de base configurée,
//! jamais à une adresse reçue dans une réponse.
//!
//! La clé d'API n'apparaît dans aucun message d'erreur ni journal.

use std::time::Duration;

use base64::Engine;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Failure, Outcome, Reply, Request, Usage};

/// Version de l'API (en-tête `anthropic-version`).
const API_VERSION: &str = "2026-10-21";
/// Essais au plus pour une erreur passagère (premier appel compris).
const ATTEMPTS: u32 = 4;
/// Attente maximale demandée par `retry-after` qui sera respectée.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Anthropic {
    pub(super) http: reqwest::Client,
    pub(super) base_url: String,
    /// Premier délai entre deux essais (doublé ensuite).
    pub(super) retry_base: Duration,
}

#[derive(Deserialize)]
struct ApiUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_input_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct StopDetails {
    #[serde(default)]
    category: Option<String>,
}

#[derive(Deserialize)]
struct ApiResponse {
    #[serde(default)]
    content: Vec<Block>,
    #[serde(default)]
    stop_reason: Option<String>,
    #[serde(default)]
    stop_details: Option<StopDetails>,
    usage: ApiUsage,
}

/// Contenu du message de l'utilisateur : le texte seul, ou chaque image de page
/// précédée de son libellé, puis le texte.
fn user_content(req: &Request<'_>) -> Value {
    if req.images.is_empty() {
        return Value::String(req.document.to_owned());
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut blocks = Vec::with_capacity(req.images.len() * 2 + 1);
    for img in req.images {
        blocks.push(json!({ "type": "text", "text": img.label }));
        blocks.push(json!({
            "type": "image",
            "source": { "type": "base64", "media_type": "image/jpeg", "data": b64.encode(&img.jpeg) }
        }));
    }
    blocks.push(json!({ "type": "text", "text": req.document }));
    Value::Array(blocks)
}

/// Corps de la requête (exposé pour les tests ; aussi `params` d'une requête de lot).
pub(super) fn body(req: &Request<'_>) -> Value {
    json!({
        "model": req.model,
        "max_tokens": req.max_tokens,
        "system": [
            { "type": "text", "text": req.instructions },
            {
                "type": "text",
                "text": req.catalog,
                "cache_control": { "type": "ephemeral" }
            }
        ],
        "messages": [ { "role": "user", "content": user_content(req) } ],
        "output_config": {
            "effort": req.effort,
            "format": { "type": "json_schema", "schema": req.schema }
        }
    })
}

/// Message d'erreur de l'API, sans reprendre le corps complet.
fn api_message(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let msg = v["error"]["message"].as_str().unwrap_or("");
    msg.chars().filter(|c| !c.is_control()).take(300).collect()
}

fn error_code(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    v["error"]["details"]["error_code"]
        .as_str()
        .map(str::to_owned)
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let secs: u64 = headers
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(secs).min(MAX_RETRY_AFTER))
}

/// Identifiant de lot sûr à placer dans un chemin d'URL.
fn valid_batch_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// État d'un lot (API Message Batches).
#[derive(Debug, Clone, Deserialize)]
pub struct BatchInfo {
    pub id: String,
    /// `in_progress`, `canceling` ou `ended`.
    pub processing_status: String,
    #[serde(default)]
    pub request_counts: BatchCounts,
    #[serde(default)]
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl BatchCounts {
    /// Nombre total de requêtes du lot.
    pub fn total(&self) -> u64 {
        self.processing + self.succeeded + self.errored + self.canceled + self.expired
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BatchCounts {
    #[serde(default)]
    pub processing: u64,
    #[serde(default)]
    pub succeeded: u64,
    #[serde(default)]
    pub errored: u64,
    #[serde(default)]
    pub canceled: u64,
    #[serde(default)]
    pub expired: u64,
}

/// Résultat d'une requête d'un lot.
pub enum BatchResult {
    /// Réponse reçue (analysée comme un appel direct).
    Succeeded(Result<Reply, Failure>),
    /// Erreur de la requête (`invalid_request_error` : inutile de la renvoyer).
    Errored {
        kind: String,
        message: String,
    },
    Canceled,
    Expired,
}

impl Anthropic {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url.trim_end_matches('/'))
    }

    /// Appel avec nouveaux essais sur les erreurs passagères ; renvoie le corps.
    async fn send(
        &self,
        key: &str,
        method: Method,
        path: &str,
        body: Option<&Value>,
        timeout: Option<Duration>,
    ) -> Result<String, Failure> {
        let body = body.map(Value::to_string);
        // Un POST (message, création de lot) parti sans réponse a pu être traité et
        // facturé : il n'est pas renvoyé (sinon, facture en double et lot en double).
        // Les lectures et l'annulation d'un lot peuvent l'être sans risque.
        let replayable = method != Method::POST || path.ends_with("/cancel");
        let mut delay = self.retry_base;
        let mut last = String::new();
        for attempt in 1..=ATTEMPTS {
            if attempt > 1 {
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2);
            }
            let mut rb = self
                .http
                .request(method.clone(), self.url(path))
                .header("x-api-key", key)
                .header("anthropic-version", API_VERSION);
            if let Some(t) = timeout {
                rb = rb.timeout(t);
            }
            if let Some(b) = &body {
                rb = rb
                    .header("content-type", "application/json")
                    .body(b.clone());
            }
            let resp = match rb.send().await {
                Ok(r) => r,
                Err(e) => {
                    let connect = e.is_connect();
                    // Erreur réseau ou délai dépassé : sans la clé (jamais dans l'URL).
                    last = if e.is_timeout() {
                        "délai dépassé".into()
                    } else {
                        "connexion impossible".into()
                    };
                    tracing::warn!(essai = attempt, erreur = %e.without_url(), "API Anthropic");
                    if !replayable && !connect {
                        return Err(Failure::Uncertain(format!(
                            "{last} sans réponse : l'appel a pu être traité et facturé"
                        )));
                    }
                    continue;
                }
            };
            let status = resp.status();
            let wait = retry_after(resp.headers());
            let text = match resp.text().await {
                Ok(t) => t,
                // Réponse coupée : traitée comme une absence de réponse, jamais comme une
                // réponse vide (issue #145).
                Err(e) if status.is_success() => {
                    last = "réponse interrompue".into();
                    tracing::warn!(essai = attempt, erreur = %e.without_url(), "API Anthropic");
                    if !replayable {
                        return Err(Failure::Uncertain(format!(
                            "{last} : l'appel a pu être traité et facturé"
                        )));
                    }
                    continue;
                }
                Err(_) => String::new(),
            };
            if status.is_success() {
                return Ok(text);
            }
            let msg = api_message(&text);
            match status.as_u16() {
                401 => return Err(Failure::Auth("clé d'API refusée".into())),
                403 => return Err(Failure::Auth(format!("accès refusé : {msg}"))),
                402 => return Err(Failure::Rejected(format!("facturation : {msg}"))),
                404 => return Err(Failure::Rejected(format!("introuvable : {msg}"))),
                429 if error_code(&text).as_deref() == Some("enforced_spend_limit_reached") => {
                    return Err(Failure::Rejected(
                        "plafond de dépense du compte Anthropic atteint".into(),
                    ));
                }
                429 | 500 | 502 | 503 | 504 | 529 => {
                    last = match status.as_u16() {
                        429 => "trop de requêtes (429)".into(),
                        529 => "service surchargé (529)".into(),
                        s => format!("erreur du service ({s})"),
                    };
                    tracing::warn!(essai = attempt, statut = status.as_u16(), "API Anthropic");
                    if let Some(w) = wait {
                        delay = delay.max(w);
                    }
                }
                _ => {
                    return Err(Failure::Rejected(format!(
                        "requête refusée ({}) : {msg}",
                        status.as_u16()
                    )));
                }
            }
        }
        Err(Failure::Unavailable(format!(
            "{last} après {ATTEMPTS} essais"
        )))
    }

    pub(super) async fn classify(&self, key: &str, req: &Request<'_>) -> Result<Reply, Failure> {
        self.message(key, req, None).await
    }

    /// Appel à l'API Messages ; `timeout` remplace le délai par défaut (relecture de
    /// plusieurs pages, réponse longue).
    pub(super) async fn message(
        &self,
        key: &str,
        req: &Request<'_>,
        timeout: Option<Duration>,
    ) -> Result<Reply, Failure> {
        let text = self
            .send(key, Method::POST, "/v1/messages", Some(&body(req)), timeout)
            .await?;
        parse(&text)
    }

    /// Crée un lot : `(custom_id, requête)` ; les `custom_id` suivent
    /// `^[a-zA-Z0-9_-]{1,64}$`.
    pub(super) async fn batch_create(
        &self,
        key: &str,
        requests: &[(String, Value)],
    ) -> Result<BatchInfo, Failure> {
        let requests: Vec<Value> = requests
            .iter()
            .map(|(id, params)| json!({ "custom_id": id, "params": params }))
            .collect();
        let text = self
            .send(
                key,
                Method::POST,
                "/v1/messages/batches",
                Some(&json!({ "requests": requests })),
                None,
            )
            .await?;
        // Accepté, mais description illisible : le lot existe peut-être.
        batch_info(&text).map_err(|f| Failure::Uncertain(f.message().to_owned()))
    }

    /// Lots les plus récents du compte (pour retrouver un lot créé dont la réponse
    /// s'est perdue).
    pub(super) async fn batch_list(&self, key: &str) -> Result<Vec<BatchInfo>, Failure> {
        #[derive(Deserialize)]
        struct List {
            data: Vec<BatchInfo>,
        }
        let text = self
            .send(
                key,
                Method::GET,
                "/v1/messages/batches?limit=100",
                None,
                None,
            )
            .await?;
        let list: List = serde_json::from_str(&text)
            .map_err(|_| Failure::Malformed(None, "liste de lots illisible".into()))?;
        Ok(list
            .data
            .into_iter()
            .filter(|b| valid_batch_id(&b.id))
            .collect())
    }

    pub(super) async fn batch_get(&self, key: &str, id: &str) -> Result<BatchInfo, Failure> {
        if !valid_batch_id(id) {
            return Err(Failure::Rejected("identifiant de lot invalide".into()));
        }
        let text = self
            .send(
                key,
                Method::GET,
                &format!("/v1/messages/batches/{id}"),
                None,
                None,
            )
            .await?;
        batch_info(&text)
    }

    pub(super) async fn batch_cancel(&self, key: &str, id: &str) -> Result<BatchInfo, Failure> {
        if !valid_batch_id(id) {
            return Err(Failure::Rejected("identifiant de lot invalide".into()));
        }
        let text = self
            .send(
                key,
                Method::POST,
                &format!("/v1/messages/batches/{id}/cancel"),
                None,
                None,
            )
            .await?;
        batch_info(&text)
    }

    /// Résultats d'un lot terminé, dans un ordre quelconque : `(custom_id, résultat)`.
    /// Erreur s'il y en a moins que `expected` : un lot n'est clos que lu en entier.
    pub(super) async fn batch_results(
        &self,
        key: &str,
        id: &str,
        expected: u64,
    ) -> Result<Vec<(String, BatchResult)>, Failure> {
        if !valid_batch_id(id) {
            return Err(Failure::Rejected("identifiant de lot invalide".into()));
        }
        let text = self
            .send(
                key,
                Method::GET,
                &format!("/v1/messages/batches/{id}/results"),
                None,
                None,
            )
            .await?;
        let lines = text.lines().filter(|l| !l.trim().is_empty()).count() as u64;
        if lines < expected {
            return Err(Failure::Unavailable(format!(
                "résultats incomplets ({lines} sur {expected})"
            )));
        }
        Ok(parse_results(&text))
    }

    /// Test de connexion : description du modèle (`GET /v1/models/{id}`), gratuit.
    pub(super) async fn check(&self, key: &str, model: &str) -> Result<(), Failure> {
        let resp = self
            .http
            .get(format!(
                "{}/v1/models/{model}",
                self.base_url.trim_end_matches('/')
            ))
            .header("x-api-key", key)
            .header("anthropic-version", API_VERSION)
            .send()
            .await
            .map_err(|e| {
                tracing::warn!(erreur = %e.without_url(), "test de l'API Anthropic");
                Failure::Unavailable("connexion impossible".into())
            })?;
        match resp.status() {
            s if s.is_success() => Ok(()),
            StatusCode::UNAUTHORIZED => Err(Failure::Auth("clé d'API refusée".into())),
            StatusCode::FORBIDDEN => Err(Failure::Auth("accès refusé".into())),
            StatusCode::NOT_FOUND => Err(Failure::Rejected(format!("modèle « {model} » inconnu"))),
            s => Err(Failure::Unavailable(format!(
                "réponse inattendue ({})",
                s.as_u16()
            ))),
        }
    }
}

fn batch_info(text: &str) -> Result<BatchInfo, Failure> {
    let info: BatchInfo = serde_json::from_str(text)
        .map_err(|_| Failure::Malformed(None, "description de lot illisible".into()))?;
    if !valid_batch_id(&info.id) {
        return Err(Failure::Malformed(
            None,
            "identifiant de lot invalide".into(),
        ));
    }
    Ok(info)
}

/// Lignes JSONL des résultats ; une ligne illisible est ignorée (sa requête sera
/// considérée comme sans résultat).
fn parse_results(text: &str) -> Vec<(String, BatchResult)> {
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(id) = v["custom_id"].as_str() else {
            continue;
        };
        let r = &v["result"];
        let result = match r["type"].as_str() {
            Some("succeeded") => BatchResult::Succeeded(parse(&r["message"].to_string())),
            Some("errored") => BatchResult::Errored {
                kind: r["error"]["error"]["type"]
                    .as_str()
                    .or_else(|| r["error"]["type"].as_str())
                    .unwrap_or("erreur")
                    .to_owned(),
                message: api_message(&r["error"].to_string()),
            },
            Some("canceled") => BatchResult::Canceled,
            Some("expired") => BatchResult::Expired,
            _ => continue,
        };
        out.push((id.to_owned(), result));
    }
    out
}

fn parse(text: &str) -> Result<Reply, Failure> {
    let r: ApiResponse = serde_json::from_str(text)
        .map_err(|_| Failure::Malformed(None, "réponse illisible".into()))?;
    let usage = Usage {
        input_tokens: r.usage.input_tokens,
        output_tokens: r.usage.output_tokens,
        cache_write_tokens: r.usage.cache_creation_input_tokens.unwrap_or(0),
        cache_read_tokens: r.usage.cache_read_input_tokens.unwrap_or(0),
    };
    let outcome = match r.stop_reason.as_deref() {
        Some("refusal") => Outcome::Refusal(r.stop_details.and_then(|d| d.category)),
        Some("max_tokens") => Outcome::MaxTokens,
        Some("end_turn") => match r.content.iter().find(|b| b.kind == "text") {
            Some(Block { text: Some(t), .. }) => Outcome::Answer(t.clone()),
            _ => return Err(Failure::Malformed(Some(usage), "réponse sans texte".into())),
        },
        other => {
            return Err(Failure::Malformed(
                Some(usage),
                format!("fin de réponse inattendue ({})", other.unwrap_or("absente")),
            ));
        }
    };
    Ok(Reply { usage, outcome })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lecture_de_la_reponse() {
        let ok = r#"{"content":[{"type":"thinking","thinking":""},{"type":"text","text":"{}"}],
            "stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":5,
            "cache_creation_input_tokens":700,"cache_read_input_tokens":0}}"#;
        let r = parse(ok).unwrap();
        assert!(matches!(r.outcome, Outcome::Answer(ref t) if t == "{}"));
        assert_eq!(r.usage.cache_write_tokens, 700);

        let refusal = r#"{"content":[],"stop_reason":"refusal",
            "stop_details":{"type":"refusal","category":"cyber"},"usage":{"input_tokens":3,"output_tokens":0}}"#;
        assert!(
            matches!(parse(refusal).unwrap().outcome, Outcome::Refusal(Some(ref c)) if c == "cyber")
        );

        let cut = r#"{"content":[{"type":"text","text":"{\"a"}],"stop_reason":"max_tokens","usage":{"input_tokens":3,"output_tokens":9}}"#;
        assert!(matches!(parse(cut).unwrap().outcome, Outcome::MaxTokens));

        assert!(matches!(parse("<html>"), Err(Failure::Malformed(None, _))));
    }

    /// Réponse 200 coupée en cours de corps : jamais prise pour une réponse vide (#145).
    #[tokio::test]
    async fn reponse_coupee() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 500\r\n\r\n{\"id\":")
                    .await;
            }
        });
        let cfg = crate::config::AiConfig {
            anthropic_url: url,
            timeout_secs: 10,
        };
        let ai = crate::ai::Ai::new(crate::crypto::SecretBox::from_bytes([7; 32]), &cfg)
            .unwrap()
            .with_retry_base(Duration::from_millis(1));
        let send = |m: Method, path: &'static str| {
            let c = &ai.anthropic;
            async move { c.send("clé", m, path, None, None).await }
        };
        assert!(matches!(
            send(Method::POST, "/v1/messages").await,
            Err(Failure::Uncertain(_))
        ));
        assert!(matches!(
            send(Method::GET, "/v1/messages/batches/x/results").await,
            Err(Failure::Unavailable(_))
        ));
    }

    #[test]
    fn corps_de_la_requete() {
        let schema = json!({"type": "object"});
        let b = body(&Request {
            model: "claude-haiku-5-5",
            instructions: "consignes",
            catalog: "catalogue",
            document: "texte",
            schema: &schema,
            max_tokens: 4096,
            effort: "low",
            images: &[],
        });
        assert_eq!(b["system"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(b["output_config"]["effort"], "low");
        assert_eq!(b["output_config"]["format"]["type"], "json_schema");
        assert!(b.get("temperature").is_none() && b.get("top_p").is_none());
        // Pas de prefill : un seul message, de l'utilisateur.
        assert_eq!(b["messages"].as_array().unwrap().len(), 1);
        assert_eq!(b["messages"][0]["role"], "user");
    }

    #[test]
    fn images_et_lots() {
        let schema = json!({"type": "object"});
        let images = [super::super::PageImage {
            label: "Page 2".into(),
            jpeg: vec![0xff, 0xd8],
        }];
        let b = body(&Request {
            model: "claude-haiku-5-5",
            instructions: "consignes",
            catalog: "catalogue",
            document: "texte",
            schema: &schema,
            max_tokens: 4096,
            effort: "low",
            images: &images,
        });
        let c = &b["messages"][0]["content"];
        assert_eq!(c[0]["text"], "Page 2");
        assert_eq!(c[1]["source"]["media_type"], "image/jpeg");
        assert_eq!(c[1]["source"]["data"], "/9g=");
        assert_eq!(c[2]["text"], "texte");

        assert!(valid_batch_id("msgbatch_01AbC-x"));
        assert!(!valid_batch_id("../x") && !valid_batch_id("a/b") && !valid_batch_id(""));
        let lines = format!(
            "{}\n{}\n{}\n{}\nnot json\n",
            r#"{"custom_id":"a","result":{"type":"succeeded","message":{"content":[{"type":"text","text":"{}"}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":2}}}}"#,
            r#"{"custom_id":"b","result":{"type":"errored","error":{"type":"error","error":{"type":"invalid_request_error","message":"mauvais"}}}}"#,
            r#"{"custom_id":"c","result":{"type":"expired"}}"#,
            r#"{"custom_id":"d","result":{"type":"canceled"}}"#,
        );
        let r = parse_results(&lines);
        assert_eq!(r.len(), 4);
        assert!(matches!(
            &r[0].1,
            BatchResult::Succeeded(Ok(Reply {
                outcome: Outcome::Answer(_),
                ..
            }))
        ));
        assert!(
            matches!(&r[1].1, BatchResult::Errored { kind, .. } if kind == "invalid_request_error")
        );
        assert!(matches!(r[2].1, BatchResult::Expired));
        assert!(matches!(r[3].1, BatchResult::Canceled));
    }
}
