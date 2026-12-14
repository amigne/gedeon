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
//! La clé d'API n'apparaît dans aucun message d'erreur ni journal.

use std::time::Duration;

use reqwest::StatusCode;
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

/// Corps de la requête (exposé pour les tests).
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
        "messages": [ { "role": "user", "content": req.document } ],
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

impl Anthropic {
    fn post(&self, key: &str, body: &Value) -> reqwest::RequestBuilder {
        self.http
            .post(format!(
                "{}/v1/messages",
                self.base_url.trim_end_matches('/')
            ))
            .header("x-api-key", key)
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json")
            .body(body.to_string())
    }

    pub(super) async fn classify(&self, key: &str, req: &Request<'_>) -> Result<Reply, Failure> {
        let body = body(req);
        let mut delay = self.retry_base;
        let mut last = String::new();
        for attempt in 1..=ATTEMPTS {
            if attempt > 1 {
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2);
            }
            let resp = match self.post(key, &body).send().await {
                Ok(r) => r,
                Err(e) => {
                    // Erreur réseau ou délai dépassé : sans la clé (jamais dans l'URL).
                    last = if e.is_timeout() {
                        "délai dépassé".into()
                    } else {
                        "connexion impossible".into()
                    };
                    tracing::warn!(essai = attempt, erreur = %e.without_url(), "API Anthropic");
                    continue;
                }
            };
            let status = resp.status();
            let wait = retry_after(resp.headers());
            let text = resp.text().await.unwrap_or_default();
            if status.is_success() {
                return parse(&text);
            }
            let msg = api_message(&text);
            match status.as_u16() {
                401 => return Err(Failure::Auth("clé d'API refusée".into())),
                403 => return Err(Failure::Auth(format!("accès refusé : {msg}"))),
                402 => return Err(Failure::Rejected(format!("facturation : {msg}"))),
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
        });
        assert_eq!(b["system"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(b["output_config"]["effort"], "low");
        assert_eq!(b["output_config"]["format"]["type"], "json_schema");
        assert!(b.get("temperature").is_none() && b.get("top_p").is_none());
        // Pas de prefill : un seul message, de l'utilisateur.
        assert_eq!(b["messages"].as_array().unwrap().len(), 1);
        assert_eq!(b["messages"][0]["role"], "user");
    }
}
