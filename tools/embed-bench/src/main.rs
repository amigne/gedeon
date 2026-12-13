//! Banc d'essai des modèles d'embeddings pour la recherche par le sens (jalon V2.0).
//!
//! Calcule les embeddings d'un corpus fictif et de questions préparées avec un modèle ONNX
//! exécuté sur CPU (ONNX Runtime, crate `ort`), puis mesure :
//! - la qualité : rappel@k, MRR et nDCG@10, pour plusieurs dimensions (Matryoshka) ;
//! - la vitesse : chargement, indexation (documents/s, tokens/s) et requêtes ;
//! - la mémoire : pic de RSS du processus (VmHWM).
//!
//! Exemple : `embed-bench --model e5-small --models-dir ~/.cache/gedeon-embed-bench`.
//! Pour limiter à 2 cœurs : `taskset -c 0,1 embed-bench --threads 2 …` (voir run.sh).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use tokenizers::{Tokenizer, TruncationParams};

#[derive(Copy, Clone, Debug, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
enum ModelName {
    E5Small,
    #[value(name = "arctic-m-v2")]
    #[serde(rename = "arctic-m-v2")]
    ArcticMV2,
    #[value(name = "voyage-4-nano")]
    #[serde(rename = "voyage-4-nano")]
    Voyage4Nano,
}

#[derive(Copy, Clone, Debug, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Variant {
    /// Poids en float32 d'origine.
    Fp32,
    /// Quantification int8 dynamique publiée avec le modèle.
    Int8,
    /// Quantification 4 bits des poids (MatMulNBits), si publiée.
    Q4,
}

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum)]
    model: ModelName,
    #[arg(long, value_enum, default_value = "fp32")]
    variant: Variant,
    /// Dossier des modèles téléchargés (hors du dépôt).
    #[arg(long)]
    models_dir: PathBuf,
    /// Dossier du corpus (documents.json, queries.json).
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus"))]
    corpus: PathBuf,
    /// Fils d'exécution d'ONNX Runtime.
    #[arg(long, default_value_t = 2)]
    threads: usize,
    /// Longueur maximale d'un texte, en tokens.
    #[arg(long, default_value_t = 512)]
    max_tokens: usize,
    /// Nombre de passes de mesure de la vitesse (la première sert aussi au calcul).
    #[arg(long, default_value_t = 3)]
    repeat: usize,
    /// Affiche le rang du premier document pertinent pour chaque question.
    #[arg(long)]
    verbose: bool,
}

/// Caractéristiques d'un modèle : fichiers, préfixes, entrée et sortie du graphe.
struct Spec {
    dir: &'static str,
    fp32: &'static str,
    int8: &'static str,
    q4: Option<&'static str>,
    query_prefix: &'static str,
    doc_prefix: &'static str,
    /// Le graphe attend `token_type_ids` (BERT/XLM-R).
    token_type_ids: bool,
    pooling: Pooling,
    /// Dimensions évaluées (la première est la dimension native).
    dims: &'static [usize],
}

enum Pooling {
    /// Moyenne de `last_hidden_state` sur les tokens présents.
    Mean,
    /// Sortie `sentence_embedding` du graphe (token CLS).
    SentenceEmbedding,
}

fn spec(model: ModelName) -> Spec {
    match model {
        ModelName::E5Small => Spec {
            dir: "e5-small",
            fp32: "model.onnx",
            int8: "model_qint8.onnx",
            q4: None,
            query_prefix: "query: ",
            doc_prefix: "passage: ",
            token_type_ids: true,
            pooling: Pooling::Mean,
            dims: &[384],
        },
        ModelName::ArcticMV2 => Spec {
            dir: "arctic-m-v2",
            fp32: "model.onnx",
            int8: "model_int8.onnx",
            q4: None,
            query_prefix: "query: ",
            doc_prefix: "",
            token_type_ids: false,
            pooling: Pooling::SentenceEmbedding,
            dims: &[768, 256],
        },
        ModelName::Voyage4Nano => Spec {
            dir: "voyage-4-nano",
            fp32: "model.onnx",
            int8: "model_quantized.onnx",
            q4: Some("model_q4.onnx"),
            query_prefix: "Represent the query for retrieving supporting documents: ",
            doc_prefix: "Represent the document for retrieval: ",
            token_type_ids: false,
            pooling: Pooling::Mean,
            dims: &[2048, 1024, 512, 256],
        },
    }
}

#[derive(Deserialize)]
struct Document {
    id: String,
    text: String,
}

#[derive(Deserialize)]
struct Query {
    query: String,
    relevant: Vec<String>,
}

struct Encoder {
    session: Session,
    tokenizer: Tokenizer,
    token_type_ids: bool,
    pooling: Pooling,
}

impl Encoder {
    /// Embedding normalisé d'un texte, et son nombre de tokens.
    fn embed(&mut self, text: &str) -> Result<(Vec<f32>, usize)> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| anyhow::anyhow!("tokenisation : {e}"))?;
        let ids: Vec<i64> = encoding.get_ids().iter().map(|&i| i64::from(i)).collect();
        let n = ids.len();
        let shape = [1usize, n];
        let mut inputs = vec![
            ("input_ids", Tensor::from_array((shape, ids))?.into_dyn()),
            (
                "attention_mask",
                Tensor::from_array((shape, vec![1i64; n]))?.into_dyn(),
            ),
        ];
        if self.token_type_ids {
            inputs.push((
                "token_type_ids",
                Tensor::from_array((shape, vec![0i64; n]))?.into_dyn(),
            ));
        }
        let outputs = self.session.run(inputs)?;
        let mut vector = match self.pooling {
            Pooling::Mean => {
                let (shape, data) = outputs["last_hidden_state"].try_extract_tensor::<f32>()?;
                let dim = usize::try_from(shape[2])?;
                let mut sum = vec![0f32; dim];
                for token in data.chunks_exact(dim) {
                    for (s, v) in sum.iter_mut().zip(token) {
                        *s += v;
                    }
                }
                sum
            }
            Pooling::SentenceEmbedding => {
                let (_, data) = outputs["sentence_embedding"].try_extract_tensor::<f32>()?;
                data.to_vec()
            }
        };
        normalize(&mut vector);
        Ok((vector, n))
    }
}

fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
}

/// Tronque à `dim` dimensions (Matryoshka) puis renormalise.
fn truncate(v: &[f32], dim: usize) -> Vec<f32> {
    let mut t = v[..dim].to_vec();
    normalize(&mut t);
    t
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Pic de mémoire résidente du processus, en Mo.
fn peak_rss_mb() -> f64 {
    proc_status_mb("VmHWM:")
}

/// Temps CPU consommé par le processus (utilisateur + système), en secondes. Moins
/// sensible que le temps écoulé à la charge des autres processus de la machine.
fn cpu_s() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // Les champs suivent le nom du programme, entre parenthèses.
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .map_or(vec![], |(_, rest)| rest.split_whitespace().collect());
    let ticks = |i: usize| {
        fields
            .get(i)
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    // utime et stime (champs 14 et 15 de proc(5)), en centièmes de seconde.
    (ticks(11) + ticks(12)) / 100.0
}

/// Mémoire résidente actuelle du processus, en Mo.
fn rss_mb() -> f64 {
    proc_status_mb("VmRSS:")
}

fn proc_status_mb(field: &str) -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|l| l.strip_prefix(field))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<f64>().ok())
        .map_or(0.0, |kb| kb / 1024.0)
}

#[derive(Serialize)]
struct Quality {
    dim: usize,
    recall_at_1: f64,
    recall_at_3: f64,
    recall_at_10: f64,
    mrr: f64,
    ndcg_at_10: f64,
}

#[derive(Serialize)]
struct Report {
    model: ModelName,
    variant: Variant,
    threads: usize,
    max_tokens: usize,
    documents: usize,
    queries: usize,
    load_s: f64,
    rss_after_load_mb: f64,
    doc_tokens_mean: f64,
    index_ms_per_doc: f64,
    /// Temps CPU (tous fils confondus) par document.
    index_cpu_ms_per_doc: f64,
    index_tokens_per_s: f64,
    query_ms: f64,
    query_cpu_ms: f64,
    /// Durée d'un morceau de `max_tokens` tokens (texte long découpé par le worker).
    chunk_ms: f64,
    chunk_cpu_ms: f64,
    chunk_tokens: usize,
    rss_end_mb: f64,
    peak_rss_mb: f64,
    quality: Vec<Quality>,
}

fn evaluate(
    docs: &[Document],
    doc_vecs: &[Vec<f32>],
    queries: &[Query],
    query_vecs: &[Vec<f32>],
    dim: usize,
    verbose: bool,
) -> Quality {
    let docs_t: Vec<Vec<f32>> = doc_vecs.iter().map(|v| truncate(v, dim)).collect();
    let (mut r1, mut r3, mut r10, mut mrr, mut ndcg) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (q, qv) in queries.iter().zip(query_vecs) {
        let qv = truncate(qv, dim);
        let mut ranked: Vec<(usize, f32)> = docs_t
            .iter()
            .enumerate()
            .map(|(i, d)| (i, dot(&qv, d)))
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let relevant: HashSet<&str> = q.relevant.iter().map(String::as_str).collect();
        let hit = |i: usize| relevant.contains(docs[ranked[i].0].id.as_str());
        let recall = |k: usize| (0..k).filter(|&i| hit(i)).count() as f64 / relevant.len() as f64;
        r1 += recall(1);
        r3 += recall(3);
        r10 += recall(10);
        let first = (0..ranked.len()).find(|&i| hit(i));
        if let Some(rank) = first {
            mrr += 1.0 / (rank as f64 + 1.0);
        }
        let dcg: f64 = (0..10)
            .filter(|&i| hit(i))
            .map(|i| 1.0 / (i as f64 + 2.0).log2())
            .sum();
        let ideal: f64 = (0..relevant.len().min(10))
            .map(|i| 1.0 / (i as f64 + 2.0).log2())
            .sum();
        ndcg += dcg / ideal;
        if verbose {
            let top = &docs[ranked[0].0].id;
            eprintln!(
                "  [{dim}] rang {:>2}  {:<60} (1er : {top})",
                first.map_or(0, |r| r + 1),
                q.query
            );
        }
    }
    let n = queries.len() as f64;
    Quality {
        dim,
        recall_at_1: r1 / n,
        recall_at_3: r3 / n,
        recall_at_10: r10 / n,
        mrr: mrr / n,
        ndcg_at_10: ndcg / n,
    }
}

fn load_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    serde_json::from_str(&text).with_context(|| path.display().to_string())
}

fn open_session(
    environment: &ort::environment::Environment,
    path: &Path,
    threads: usize,
) -> ort::Result<Session> {
    Session::builder(environment)?
        .with_optimization_level(GraphOptimizationLevel::Level3)?
        .with_intra_threads(threads)?
        .with_inter_threads(1)?
        .commit_from_file(path)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let spec = spec(args.model);
    let docs: Vec<Document> = load_json(&args.corpus.join("documents.json"))?;
    let queries: Vec<Query> = load_json(&args.corpus.join("queries.json"))?;
    let ids: HashSet<&str> = docs.iter().map(|d| d.id.as_str()).collect();
    for q in &queries {
        for r in &q.relevant {
            if !ids.contains(r.as_str()) {
                bail!("document attendu inconnu : {r}");
            }
        }
    }

    let dir = args.models_dir.join(spec.dir);
    let file = match args.variant {
        Variant::Fp32 => spec.fp32,
        Variant::Int8 => spec.int8,
        Variant::Q4 => match spec.q4 {
            Some(file) => file,
            None => bail!("pas de variante q4 pour ce modèle"),
        },
    };
    let start = Instant::now();
    let mut tokenizer = Tokenizer::from_file(dir.join("tokenizer.json"))
        .map_err(|e| anyhow::anyhow!("tokenizer : {e}"))?;
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: args.max_tokens,
            ..Default::default()
        }))
        .map_err(|e| anyhow::anyhow!("troncature : {e}"))?;
    tokenizer.with_padding(None);
    let environment = ort::init().build()?;
    let session = open_session(&environment, &dir.join(file), args.threads)
        .with_context(|| format!("chargement de {}", dir.join(file).display()))?;
    let mut encoder = Encoder {
        session,
        tokenizer,
        token_type_ids: spec.token_type_ids,
        pooling: spec.pooling,
    };
    let load_s = start.elapsed().as_secs_f64();
    let rss_after_load_mb = peak_rss_mb();

    // Indexation : chaque passe recalcule tout le corpus, un document à la fois comme le
    // ferait le worker. On garde la passe la plus rapide (la première chauffe les caches).
    let mut doc_vecs = Vec::new();
    let mut tokens = 0usize;
    let mut best_index = f64::MAX;
    let cpu_start = cpu_s();
    for pass in 0..args.repeat.max(1) {
        let start = Instant::now();
        let mut vecs = Vec::with_capacity(docs.len());
        let mut count = 0;
        for d in &docs {
            let (v, n) = encoder.embed(&format!("{}{}", spec.doc_prefix, d.text))?;
            vecs.push(v);
            count += n;
        }
        best_index = best_index.min(start.elapsed().as_secs_f64());
        if pass == 0 {
            doc_vecs = vecs;
            tokens = count;
        }
    }
    let repeat = args.repeat.max(1) as f64;
    let index_cpu = (cpu_s() - cpu_start) / repeat;
    let mut query_vecs = Vec::new();
    let mut best_query = f64::MAX;
    let cpu_start = cpu_s();
    for pass in 0..args.repeat.max(1) {
        let start = Instant::now();
        let mut vecs = Vec::with_capacity(queries.len());
        for q in &queries {
            vecs.push(
                encoder
                    .embed(&format!("{}{}", spec.query_prefix, q.query))?
                    .0,
            );
        }
        best_query = best_query.min(start.elapsed().as_secs_f64());
        if pass == 0 {
            query_vecs = vecs;
        }
    }

    let query_cpu = (cpu_s() - cpu_start) / repeat;

    // Morceau de texte long : tout le corpus concaténé, tronqué à `max_tokens`.
    let long: String = docs
        .iter()
        .map(|d| d.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let long = format!("{}{long}", spec.doc_prefix);
    let cpu_start = cpu_s();
    let mut best_chunk = f64::MAX;
    let mut chunk_tokens = 0;
    for _ in 0..args.repeat.max(1) {
        let start = Instant::now();
        chunk_tokens = encoder.embed(&long)?.1;
        best_chunk = best_chunk.min(start.elapsed().as_secs_f64());
    }

    let chunk_cpu = (cpu_s() - cpu_start) / repeat;
    let quality = spec
        .dims
        .iter()
        .map(|&dim| evaluate(&docs, &doc_vecs, &queries, &query_vecs, dim, args.verbose))
        .collect();
    let report = Report {
        model: args.model,
        variant: args.variant,
        threads: args.threads,
        max_tokens: args.max_tokens,
        documents: docs.len(),
        queries: queries.len(),
        load_s,
        rss_after_load_mb,
        doc_tokens_mean: tokens as f64 / docs.len() as f64,
        index_ms_per_doc: best_index * 1000.0 / docs.len() as f64,
        index_cpu_ms_per_doc: index_cpu * 1000.0 / docs.len() as f64,
        index_tokens_per_s: tokens as f64 / best_index,
        query_ms: best_query * 1000.0 / queries.len() as f64,
        query_cpu_ms: query_cpu * 1000.0 / queries.len() as f64,
        chunk_ms: best_chunk * 1000.0,
        chunk_cpu_ms: chunk_cpu * 1000.0,
        chunk_tokens,
        rss_end_mb: rss_mb(),
        peak_rss_mb: peak_rss_mb(),
        quality,
    };
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
