//! Calcul des embeddings : modèle ONNX sur un fil dédié, ou moteur simulé (tests).
//!
//! Le modèle tourne sur son propre fil système, à basse priorité si demandé
//! (`nice`) : les fils de calcul d'ONNX Runtime, créés par ce fil, en héritent. Le
//! modèle est libéré quand le dernier `Engine` est abandonné.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use tokio::sync::oneshot;

use super::model;
use crate::text::fold;
use crate::{Error, Result};

/// Dimensions retenues (Matryoshka : les premières composantes du vecteur).
pub const DIM: usize = 512;
/// Contexte maximal accepté pour un morceau (le modèle en accepte bien plus).
const MAX_TOKENS: usize = 8192;
const QUERY_PREFIX: &str = "Represent the query for retrieving supporting documents: ";
const DOC_PREFIX: &str = "Represent the document for retrieval: ";
/// Texte maximal pris en compte pour le découpage (octets).
const MAX_INPUT: usize = 2_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Query,
    Document,
}

#[derive(Clone)]
pub struct Engine(Arc<Inner>);

enum Inner {
    Onnx(mpsc::Sender<Request>),
    Fake,
}

enum Request {
    Chunks {
        text: String,
        tokens: usize,
        max: usize,
        reply: oneshot::Sender<Result<Vec<String>>>,
    },
    Embed {
        text: String,
        kind: Kind,
        reply: oneshot::Sender<Result<Vec<f32>>>,
    },
}

pub struct Options {
    pub threads: usize,
    /// Priorité du fil (0 : normale, 10 : basse).
    pub nice: i32,
}

fn err(context: &str, e: impl std::fmt::Display) -> Error {
    Error::Processing(format!("{context} : {e}"))
}

impl Engine {
    /// Moteur simulé, déterministe et sans modèle : un mot y vaut un token, et deux
    /// mots de même début (quatre lettres sans accents) se ressemblent.
    pub fn fake() -> Self {
        Self(Arc::new(Inner::Fake))
    }

    pub fn is_fake(&self) -> bool {
        matches!(*self.0, Inner::Fake)
    }

    /// Charge le modèle ONNX du dossier `dir` (fichiers déjà vérifiés).
    pub async fn load(dir: &Path, opts: Options) -> Result<Self> {
        let dir = dir.to_owned();
        let (tx, rx) = mpsc::channel::<Request>();
        let (ready_tx, ready_rx) = oneshot::channel::<Result<()>>();
        std::thread::Builder::new()
            .name("gedeon-embeddings".into())
            .spawn(move || run(&dir, &opts, &rx, ready_tx))
            .map_err(|e| err("fil de calcul", e))?;
        ready_rx
            .await
            .map_err(|_| Error::Processing("chargement du modèle interrompu".into()))??;
        Ok(Self(Arc::new(Inner::Onnx(tx))))
    }

    /// Découpe un texte en morceaux d'au plus `tokens` tokens (au plus `max`).
    pub async fn chunks(&self, text: &str, tokens: usize, max: usize) -> Result<Vec<String>> {
        let text = cap(text);
        match &*self.0 {
            Inner::Fake => Ok(fake_chunks(text, tokens, max)),
            Inner::Onnx(tx) => {
                let (reply, rx) = oneshot::channel();
                send(
                    tx,
                    Request::Chunks {
                        text: text.to_owned(),
                        tokens,
                        max,
                        reply,
                    },
                )?;
                rx.await
                    .map_err(|_| Error::Processing("calcul interrompu".into()))?
            }
        }
    }

    /// Vecteur normalisé de `DIM` dimensions.
    pub async fn embed(&self, text: &str, kind: Kind) -> Result<Vec<f32>> {
        match &*self.0 {
            Inner::Fake => Ok(fake_embed(text)),
            Inner::Onnx(tx) => {
                let (reply, rx) = oneshot::channel();
                send(
                    tx,
                    Request::Embed {
                        text: text.to_owned(),
                        kind,
                        reply,
                    },
                )?;
                rx.await
                    .map_err(|_| Error::Processing("calcul interrompu".into()))?
            }
        }
    }
}

fn send(tx: &mpsc::Sender<Request>, r: Request) -> Result<()> {
    tx.send(r)
        .map_err(|_| Error::Processing("moteur d'embeddings arrêté".into()))
}

fn cap(text: &str) -> &str {
    if text.len() <= MAX_INPUT {
        return text;
    }
    let mut end = MAX_INPUT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
}

// --- Modèle ONNX -----------------------------------------------------------------------

struct Onnx {
    session: ort::session::Session,
    tokenizer: tokenizers::Tokenizer,
}

fn run(
    dir: &Path,
    opts: &Options,
    rx: &mpsc::Receiver<Request>,
    ready: oneshot::Sender<Result<()>>,
) {
    if opts.nice != 0 {
        // Basse priorité de ce fil, transmise aux fils de calcul qu'il crée.
        let tid = rustix::thread::gettid();
        if let Err(e) = rustix::process::setpriority_process(Some(tid), opts.nice) {
            tracing::warn!(erreur = %e, "priorité du calcul des embeddings");
        }
    }
    let mut onnx = match open(dir, opts.threads) {
        Ok(o) => {
            let _ = ready.send(Ok(()));
            o
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    while let Ok(req) = rx.recv() {
        match req {
            Request::Chunks {
                text,
                tokens,
                max,
                reply,
            } => {
                let _ = reply.send(onnx.chunks(&text, tokens, max));
            }
            Request::Embed { text, kind, reply } => {
                let _ = reply.send(onnx.embed(&text, kind));
            }
        }
    }
}

fn open(dir: &Path, threads: usize) -> Result<Onnx> {
    use ort::session::builder::GraphOptimizationLevel;
    let tokenizer = tokenizers::Tokenizer::from_file(dir.join(model::TOKENIZER_FILE))
        .map_err(|e| err("tokenizer", e))?;
    let environment = ort::init()
        .with_name("gedeon")
        .build()
        .map_err(|e| err("ONNX Runtime", e))?;
    let path: PathBuf = dir.join(model::MODEL_FILE);
    let load = || -> ort::Result<ort::session::Session> {
        ort::session::Session::builder(&environment)?
            .with_optimization_level(GraphOptimizationLevel::Level3)?
            .with_intra_threads(threads)?
            .with_inter_threads(1)?
            .commit_from_file(&path)
    };
    let session = load().map_err(|e| err("chargement du modèle", e))?;
    Ok(Onnx { session, tokenizer })
}

impl Onnx {
    fn chunks(&self, text: &str, tokens: usize, max: usize) -> Result<Vec<String>> {
        let enc = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| err("tokenisation", e))?;
        let offsets = enc.get_offsets();
        // Place du préfixe et des tokens spéciaux.
        let window = tokens.saturating_sub(16).max(16);
        let step = window - window / 8;
        let mut out = Vec::new();
        let mut start = 0;
        while start < offsets.len() && out.len() < max {
            let end = (start + window).min(offsets.len());
            let (a, b) = (offsets[start].0, offsets[end - 1].1);
            if let Some(s) = text.get(a..b) {
                out.push(s.to_owned());
            }
            if end == offsets.len() {
                break;
            }
            start += step;
        }
        if out.is_empty() && !text.trim().is_empty() {
            out.push(text.chars().take(2000).collect());
        }
        Ok(out)
    }

    fn embed(&mut self, text: &str, kind: Kind) -> Result<Vec<f32>> {
        use ort::value::Tensor;
        let prefix = match kind {
            Kind::Query => QUERY_PREFIX,
            Kind::Document => DOC_PREFIX,
        };
        let enc = self
            .tokenizer
            .encode(format!("{prefix}{text}"), true)
            .map_err(|e| err("tokenisation", e))?;
        let mut ids: Vec<i64> = enc.get_ids().iter().map(|&i| i64::from(i)).collect();
        ids.truncate(MAX_TOKENS);
        let n = ids.len();
        let shape = [1usize, n];
        let inputs = vec![
            (
                "input_ids",
                Tensor::from_array((shape, ids))
                    .map_err(|e| err("entrée", e))?
                    .into_dyn(),
            ),
            (
                "attention_mask",
                Tensor::from_array((shape, vec![1i64; n]))
                    .map_err(|e| err("entrée", e))?
                    .into_dyn(),
            ),
        ];
        let outputs = self.session.run(inputs).map_err(|e| err("calcul", e))?;
        let (shape, data) = outputs["last_hidden_state"]
            .try_extract_tensor::<f32>()
            .map_err(|e| err("sortie", e))?;
        let dim = usize::try_from(shape[2]).map_err(|e| err("sortie", e))?;
        if dim < DIM {
            return Err(Error::Processing(format!("dimensions du modèle : {dim}")));
        }
        // Moyenne des tokens (le facteur 1/n disparaît à la normalisation).
        let mut v = vec![0f32; DIM];
        for token in data.chunks_exact(dim) {
            for (s, x) in v.iter_mut().zip(token) {
                *s += x;
            }
        }
        normalize(&mut v);
        Ok(v)
    }
}

// --- Moteur simulé -----------------------------------------------------------------------

fn fake_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn fake_chunks(text: &str, tokens: usize, max: usize) -> Vec<String> {
    let words: Vec<&str> = fake_words(text).collect();
    let mut out: Vec<String> = words
        .chunks(tokens.max(1))
        .take(max)
        .map(|c| c.join(" "))
        .collect();
    if out.is_empty() && !text.trim().is_empty() {
        out.push(text.trim().to_owned());
    }
    out
}

fn fake_embed(text: &str) -> Vec<f32> {
    let mut v = vec![0f32; DIM];
    for w in fake_words(text) {
        let w: String = fold(w).chars().take(4).collect();
        if w.chars().count() < 3 {
            continue;
        }
        // FNV-1a : stable d'une exécution à l'autre.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in w.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let i = usize::try_from(h % DIM as u64).unwrap_or(0);
        v[i] += 1.0;
    }
    if v.iter().all(|x| *x == 0.0) {
        v[0] = 1.0;
    }
    normalize(&mut v);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    #[tokio::test]
    async fn moteur_simule() {
        let e = Engine::fake();
        let a = e
            .embed("Facture d'électricité", Kind::Document)
            .await
            .unwrap();
        let b = e.embed("factures electriques", Kind::Query).await.unwrap();
        let c = e.embed("contrat de bail", Kind::Query).await.unwrap();
        assert_eq!(a.len(), DIM);
        assert!((dot(&a, &a) - 1.0).abs() < 1e-5);
        assert!(dot(&a, &b) > 0.9);
        assert!(dot(&a, &c) < 0.1);
        let chunks = e.chunks("un deux trois quatre cinq", 2, 2).await.unwrap();
        assert_eq!(chunks, ["un deux", "trois quatre"]);
        assert!(e.chunks("  ", 2, 2).await.unwrap().is_empty());
    }

    /// Vrai modèle, facultatif : `GEDEON_TEST_MODEL_DIR=<dossier du modèle> cargo test
    /// -p gedeon-core modele_reel -- --ignored`.
    #[tokio::test]
    #[ignore = "nécessite le modèle (GEDEON_TEST_MODEL_DIR)"]
    async fn modele_reel() {
        let dir = PathBuf::from(std::env::var("GEDEON_TEST_MODEL_DIR").unwrap());
        assert!(model::verify(&dir).await.unwrap().is_empty());
        let e = Engine::load(
            &dir,
            Options {
                threads: 2,
                nice: 10,
            },
        )
        .await
        .unwrap();
        let doc = e
            .embed(
                "Facture d'électricité, période de janvier à mars, montant à payer 182.40 CHF",
                Kind::Document,
            )
            .await
            .unwrap();
        let other = e
            .embed(
                "Contrat de bail à loyer pour un appartement de 4 pièces",
                Kind::Document,
            )
            .await
            .unwrap();
        let q = e.embed("note de courant", Kind::Query).await.unwrap();
        assert!(
            dot(&q, &doc) > dot(&q, &other),
            "{} {}",
            dot(&q, &doc),
            dot(&q, &other)
        );
        let long = "Lorem ipsum dolor sit amet. ".repeat(400);
        let chunks = e.chunks(&long, 512, 16).await.unwrap();
        assert!(chunks.len() > 2 && chunks.len() <= 16, "{}", chunks.len());
    }
}

#[cfg(test)]
mod calibration {
    use super::*;

    /// Distribution des similarités sur le corpus fictif du banc (choix de
    /// `min_similarity`) : `GEDEON_TEST_MODEL_DIR=… cargo test -p gedeon-core
    /// calibrage -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "nécessite le modèle (GEDEON_TEST_MODEL_DIR)"]
    async fn calibrage() {
        #[derive(serde::Deserialize)]
        struct Doc {
            id: String,
            text: String,
        }
        #[derive(serde::Deserialize)]
        struct Q {
            query: String,
            relevant: Vec<String>,
        }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/embed-bench/corpus");
        let docs: Vec<Doc> =
            serde_json::from_str(&std::fs::read_to_string(root.join("documents.json")).unwrap())
                .unwrap();
        let qs: Vec<Q> =
            serde_json::from_str(&std::fs::read_to_string(root.join("queries.json")).unwrap())
                .unwrap();
        let dir = PathBuf::from(std::env::var("GEDEON_TEST_MODEL_DIR").unwrap());
        let e = Engine::load(
            &dir,
            Options {
                threads: 2,
                nice: 10,
            },
        )
        .await
        .unwrap();
        let mut dv = Vec::new();
        for d in &docs {
            let c = e.chunks(&d.text, 512, 16).await.unwrap();
            dv.push(e.embed(&c[0], Kind::Document).await.unwrap());
        }
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        let (mut rel, mut irr) = (Vec::new(), Vec::new());
        let mut queries: Vec<(String, Vec<String>)> =
            qs.into_iter().map(|q| (q.query, q.relevant)).collect();
        for nonsense in [
            "zxqv blorp",
            "recette de la tarte aux pommes",
            "horaires du train pour Berne",
        ] {
            queries.push((nonsense.into(), vec![]));
        }
        for (q, relevant) in &queries {
            let qv = e.embed(q, Kind::Query).await.unwrap();
            let mut sims: Vec<(f32, bool)> = docs
                .iter()
                .zip(&dv)
                .map(|(d, v)| (dot(&qv, v), relevant.contains(&d.id)))
                .collect();
            sims.sort_by(|a, b| b.0.total_cmp(&a.0));
            let best_rel = sims
                .iter()
                .filter(|s| s.1)
                .map(|s| s.0)
                .fold(f32::NAN, f32::max);
            let best_irr = sims
                .iter()
                .filter(|s| !s.1)
                .map(|s| s.0)
                .fold(f32::NAN, f32::max);
            println!("{best_rel:.3} {best_irr:.3}  {q}");
            rel.extend(sims.iter().filter(|s| s.1).map(|s| s.0));
            irr.extend(sims.iter().filter(|s| !s.1).map(|s| s.0));
        }
        rel.sort_by(f32::total_cmp);
        irr.sort_by(f32::total_cmp);
        let pct = |v: &[f32], p: usize| v[(v.len() - 1) * p / 100];
        println!(
            "pertinents : min {:.3} p10 {:.3} médiane {:.3} ; autres : p50 {:.3} p90 {:.3} p99 {:.3} max {:.3}",
            rel[0],
            pct(&rel, 10),
            pct(&rel, 50),
            pct(&irr, 50),
            pct(&irr, 90),
            pct(&irr, 99),
            irr[irr.len() - 1]
        );
        // Documents semblables (début des documents entre eux).
        let mut pairs = Vec::new();
        for i in 0..dv.len() {
            for j in i + 1..dv.len() {
                pairs.push((dot(&dv[i], &dv[j]), &docs[i].id, &docs[j].id));
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        for p in pairs.iter().take(12) {
            println!("{:.3} {} ~ {}", p.0, p.1, p.2);
        }
        let all: Vec<f32> = pairs.iter().map(|p| p.0).collect();
        println!("paires : médiane {:.3}", all[all.len() / 2]);
    }
}
