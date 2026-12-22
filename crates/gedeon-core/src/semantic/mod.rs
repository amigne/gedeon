//! Recherche par le sens (F-34, F-61).
//!
//! Le worker vectorise les documents quand il n'a rien de plus urgent : titre et
//! texte, découpés en morceaux, un vecteur par morceau (`document_chunks`). Il cède
//! la main entre deux morceaux dès qu'une autre tâche attend (OCR, import), et reprend
//! où il en était. Un document est revectorisé quand son titre ou son texte change
//! (empreinte `embed_sha`), ou quand le modèle change.

pub mod engine;
pub mod model;

use serde::Serialize;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

pub use engine::{DIM, Engine, Kind, Options};

use crate::candidates;
use crate::config::SemanticConfig;
use crate::{Result, jobs};

/// Vecteur au format texte de pgvector (`[0.1,0.2,…]`), à convertir en `halfvec`.
pub fn literal(v: &[f32]) -> String {
    let mut s = String::with_capacity(v.len() * 10 + 2);
    s.push('[');
    for (i, x) in v.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let x = if x.is_finite() { *x } else { 0.0 };
        s.push_str(&format!("{x:.6}"));
    }
    s.push(']');
    s
}

/// Mémoire résidente du processus (Mo), pour les journaux.
pub fn rss_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb: u64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kb / 1024)
}

/// Prépare le modèle pour le worker : vérification, téléchargement si besoin,
/// chargement à basse priorité. L'état est publié pour les administrateurs.
pub async fn prepare(
    pool: &PgPool,
    cfg: &SemanticConfig,
    base: &std::path::Path,
) -> Result<Engine> {
    let dir = model::dir(base);
    tokio::fs::create_dir_all(&dir).await?;
    if !model::verify(&dir).await?.is_empty() {
        set_state(pool, ModelState::Downloading, None).await?;
        model::ensure(base, &cfg.download_url).await?;
    }
    let engine = Engine::load(
        &dir,
        Options {
            threads: cfg.threads,
            nice: 10,
        },
    )
    .await?;
    set_state(pool, ModelState::Ready, None).await?;
    Ok(engine)
}

// --- Questions (serveur web) -------------------------------------------------------------

/// Encode les questions de recherche. Le modèle est chargé à la première recherche et
/// libéré après un temps d'inactivité, pour ne pas occuper la mémoire du serveur web.
pub struct QueryEncoder {
    dir: std::path::PathBuf,
    threads: usize,
    /// Libération après ce délai sans recherche ; `None` : modèle gardé (défaut).
    idle: Option<std::time::Duration>,
    pub min_similarity: f32,
    fixed: Option<Engine>,
    loaded: tokio::sync::Mutex<Option<(Engine, std::time::Instant)>>,
}

impl QueryEncoder {
    pub fn new(cfg: &SemanticConfig, storage: &crate::config::StorageConfig) -> Self {
        Self {
            dir: model::dir(&cfg.model_dir(storage)),
            threads: cfg.server_threads,
            idle: (cfg.idle_minutes > 0)
                .then(|| std::time::Duration::from_secs(cfg.idle_minutes * 60)),
            min_similarity: cfg.min_similarity,
            fixed: None,
            loaded: tokio::sync::Mutex::new(None),
        }
    }

    /// Moteur donné (tests).
    pub fn with_engine(engine: Engine, min_similarity: f32) -> Self {
        Self {
            dir: std::path::PathBuf::new(),
            threads: 1,
            idle: None,
            min_similarity,
            fixed: Some(engine),
            loaded: tokio::sync::Mutex::new(None),
        }
    }

    /// Modèle utilisable (fichiers présents) ?
    pub fn available(&self) -> bool {
        self.fixed.is_some() || model::present(&self.dir)
    }

    /// Vecteur de la question ; `None` si le modèle n'est pas (encore) téléchargé.
    pub async fn encode(&self, query: &str) -> Result<Option<Vec<f32>>> {
        if let Some(e) = &self.fixed {
            return e.embed(query, Kind::Query).await.map(Some);
        }
        match self.engine().await? {
            Some(engine) => engine.embed(query, Kind::Query).await.map(Some),
            None => Ok(None),
        }
    }

    /// Moteur chargé (et chargé au besoin) ; `None` si le modèle n'est pas téléchargé.
    async fn engine(&self) -> Result<Option<Engine>> {
        if !model::present(&self.dir) {
            return Ok(None);
        }
        let engine = {
            let mut guard = self.loaded.lock().await;
            match guard.as_mut() {
                Some((e, used)) => {
                    *used = std::time::Instant::now();
                    e.clone()
                }
                None => {
                    let started = std::time::Instant::now();
                    let e = Engine::load(
                        &self.dir,
                        Options {
                            threads: self.threads,
                            nice: 0,
                        },
                    )
                    .await?;
                    tracing::info!(
                        duree_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                        memoire_mo = rss_mb(),
                        "modèle d'embeddings chargé"
                    );
                    *guard = Some((e.clone(), std::time::Instant::now()));
                    e
                }
            }
        };
        Ok(Some(engine))
    }

    /// Entretien périodique (issue #102) : sans délai de libération, charge le modèle
    /// dès qu'il est présent (au démarrage, ou une fois téléchargé par le worker), pour
    /// que la première recherche ne l'attende pas ; avec un délai, libère le modèle
    /// inutilisé depuis ce délai.
    pub async fn maintain(&self) {
        if self.fixed.is_some() {
            return;
        }
        match self.idle {
            None => {
                if let Err(e) = self.engine().await {
                    tracing::warn!(erreur = %e, "chargement du modèle d'embeddings");
                }
            }
            Some(idle) => {
                let mut guard = self.loaded.lock().await;
                if guard
                    .as_ref()
                    .is_some_and(|(_, used)| used.elapsed() >= idle)
                {
                    *guard = None;
                    tracing::info!("modèle d'embeddings libéré (inactif)");
                }
            }
        }
    }
}

// --- État du modèle ----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelState {
    Missing,
    Downloading,
    Ready,
    Error,
}

impl ModelState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Downloading => "downloading",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }
}

pub async fn set_state(pool: &PgPool, state: ModelState, message: Option<&str>) -> Result<()> {
    sqlx::query(
        "INSERT INTO semantic_status (model, state, message) VALUES ($1, $2, $3)
         ON CONFLICT (id) DO UPDATE SET model = $1, state = $2, message = $3, updated_at = now()",
    )
    .bind(model::MODEL_ID)
    .bind(state.as_str())
    .bind(message)
    .execute(pool)
    .await?;
    Ok(())
}

/// Avancement, pour les administrateurs.
#[derive(Debug, Serialize)]
pub struct Progress {
    pub enabled: bool,
    pub model: &'static str,
    /// État du modèle vu par le worker (absent : worker pas encore passé).
    pub state: Option<String>,
    pub message: Option<String>,
    pub state_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Documents actifs, à jour, en échec.
    pub documents: i64,
    pub done: i64,
    pub failed: i64,
    pub chunks: i64,
}

pub async fn progress(pool: &PgPool, enabled: bool) -> Result<Progress> {
    let status: Option<(
        String,
        String,
        Option<String>,
        chrono::DateTime<chrono::Utc>,
    )> = sqlx::query_as("SELECT model, state, message, updated_at FROM semantic_status")
        .fetch_optional(pool)
        .await?;
    let (documents, done, failed): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),
                count(*) FILTER (WHERE e.model = $1 AND e.input_sha = d.embed_sha
                                 AND e.done = e.total AND e.failed_at IS NULL),
                count(*) FILTER (WHERE e.failed_at IS NOT NULL AND e.input_sha = d.embed_sha)
         FROM documents d LEFT JOIN embedding_state e ON e.document_id = d.id
         WHERE d.deleted_at IS NULL",
    )
    .bind(model::MODEL_ID)
    .fetch_one(pool)
    .await?;
    let chunks: i64 = sqlx::query_scalar("SELECT count(*) FROM document_chunks")
        .fetch_one(pool)
        .await?;
    let (state, message, state_at) = match status {
        Some((m, s, msg, at)) if m == model::MODEL_ID => (Some(s), msg, Some(at)),
        _ => (None, None, None),
    };
    Ok(Progress {
        enabled,
        model: model::MODEL_ID,
        state,
        message,
        state_at,
        documents,
        done,
        failed,
        chunks,
    })
}

// --- Vectorisation -----------------------------------------------------------------------

#[derive(FromRow)]
struct Todo {
    id: Uuid,
    title: String,
    content: String,
    embed_sha: Vec<u8>,
    model: Option<String>,
    input_sha: Option<Vec<u8>>,
    done: Option<i32>,
    total: Option<i32>,
    failed: bool,
}

/// Résultat d'un passage.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Rien à vectoriser.
    Idle,
    /// Document terminé.
    Done(Uuid),
    /// Interrompu pour laisser passer une tâche plus urgente ; reprise au prochain passage.
    Yielded(Uuid),
    /// Échec (réessayé le lendemain, ou dès que le texte change).
    Failed(Uuid),
}

/// Prochain document à (re)vectoriser : les plus récents d'abord, et pas pendant
/// leur traitement (OCR) qui changera leur texte.
async fn next(pool: &PgPool) -> Result<Option<Todo>> {
    Ok(sqlx::query_as::<_, Todo>(
        "SELECT d.id, d.title, coalesce(d.content, '') AS content, d.embed_sha,
                e.model, e.input_sha, e.done, e.total, (e.failed_at IS NOT NULL) AS failed
         FROM documents d LEFT JOIN embedding_state e ON e.document_id = d.id
         WHERE d.deleted_at IS NULL AND d.embed_sha IS NOT NULL
           AND (e.document_id IS NULL OR e.model <> $1 OR e.input_sha <> d.embed_sha
                OR (e.done < e.total AND e.failed_at IS NULL)
                OR e.failed_at < now() - interval '1 day')
           AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.document_id = d.id AND j.kind = $2
                           AND j.status IN ('queued', 'running'))
         ORDER BY d.created_at DESC, d.id LIMIT 1",
    )
    .bind(model::MODEL_ID)
    .bind(jobs::PROCESS_DOCUMENT)
    .fetch_optional(pool)
    .await?)
}

/// Vectorise (une partie d') un document. `urgent` est consulté entre deux
/// morceaux : s'il répond oui, la progression est enregistrée et le passage s'arrête.
pub async fn step<F, Fut>(
    pool: &PgPool,
    engine: &Engine,
    cfg: &SemanticConfig,
    mut urgent: F,
) -> Result<Step>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let Some(t) = next(pool).await? else {
        refresh_neighbors(pool).await?;
        return Ok(Step::Idle);
    };
    let input = format!("{}\n\n{}", t.title, t.content);
    let chunks = match engine
        .chunks(&input, cfg.chunk_tokens, cfg.max_chunks)
        .await
    {
        Ok(c) => c,
        Err(e) => return fail(pool, &t, &e.to_string()).await,
    };
    let total = i32::try_from(chunks.len()).unwrap_or(i32::MAX);
    let resume = t.model.as_deref() == Some(model::MODEL_ID)
        && t.input_sha.as_deref() == Some(t.embed_sha.as_slice())
        && !t.failed
        && t.total == Some(total);
    let start = if resume {
        usize::try_from(t.done.unwrap_or(0)).unwrap_or(0)
    } else {
        let mut tx = pool.begin().await?;
        sqlx::query("DELETE FROM document_chunks WHERE document_id = $1")
            .bind(t.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO embedding_state (document_id, model, input_sha, done, total)
             VALUES ($1, $2, $3, 0, $4)
             ON CONFLICT (document_id) DO UPDATE SET model = $2, input_sha = $3, done = 0,
                 total = $4, error = NULL, failed_at = NULL, updated_at = now()",
        )
        .bind(t.id)
        .bind(model::MODEL_ID)
        .bind(&t.embed_sha)
        .bind(total)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        0
    };
    for (i, chunk) in chunks.iter().enumerate().skip(start) {
        if i > start && urgent().await {
            return Ok(Step::Yielded(t.id));
        }
        let v = match engine.embed(chunk, Kind::Document).await {
            Ok(v) => v,
            Err(e) => return fail(pool, &t, &e.to_string()).await,
        };
        let mut tx = pool.begin().await?;
        // Le document a pu changer pendant le calcul : l'état ne correspond plus.
        let current = sqlx::query(
            "UPDATE embedding_state SET done = $3, updated_at = now()
             WHERE document_id = $1 AND input_sha = $2 AND model = $4",
        )
        .bind(t.id)
        .bind(&t.embed_sha)
        .bind(i32::try_from(i + 1).unwrap_or(i32::MAX))
        .bind(model::MODEL_ID)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if current == 0 {
            return Ok(Step::Yielded(t.id));
        }
        sqlx::query(
            "INSERT INTO document_chunks (document_id, chunk, embedding)
             VALUES ($1, $2, $3::halfvec)
             ON CONFLICT (document_id, chunk) DO UPDATE SET embedding = EXCLUDED.embedding",
        )
        .bind(t.id)
        .bind(i32::try_from(i).unwrap_or(i32::MAX))
        .bind(literal(&v))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    neighbors_changed(pool, t.id).await?;
    Ok(Step::Done(t.id))
}

async fn fail(pool: &PgPool, t: &Todo, error: &str) -> Result<Step> {
    tracing::warn!(document = %t.id, erreur = %error, "vectorisation");
    sqlx::query(
        "INSERT INTO embedding_state (document_id, model, input_sha, done, total, error, failed_at)
         VALUES ($1, $2, $3, 0, 0, $4, now())
         ON CONFLICT (document_id) DO UPDATE SET model = $2, input_sha = $3, error = $4,
             failed_at = now(), updated_at = now()",
    )
    .bind(t.id)
    .bind(model::MODEL_ID)
    .bind(&t.embed_sha)
    .bind(error.chars().take(1000).collect::<String>())
    .execute(pool)
    .await?;
    Ok(Step::Failed(t.id))
}

// --- Documents semblables (F-13) ------------------------------------------------------------

/// Voisins retenus pour les suggestions.
const NEIGHBORS: i64 = 10;
/// Similarité minimale d'un voisin (début des documents).
const NEIGHBOR_MIN: f32 = 0.7;
/// Une valeur est proposée si au moins 3 voisins et 60 % d'entre eux la partagent.
const VOTES_MIN: usize = 3;

#[derive(FromRow)]
struct Neighbor {
    category_id: Option<Uuid>,
    correspondent_id: Option<Uuid>,
    tag_ids: Vec<Uuid>,
}

fn vote(values: impl Iterator<Item = Uuid>, voters: usize) -> Option<(Uuid, usize)> {
    let mut counts: Vec<(Uuid, usize)> = Vec::new();
    for v in values {
        match counts.iter_mut().find(|(u, _)| *u == v) {
            Some((_, n)) => *n += 1,
            None => counts.push((v, 1)),
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .filter(|(_, n)| *n >= VOTES_MIN && n * 10 >= voters * 6)
}

/// Candidats « documents semblables » (méthode `similar`) : valeurs de la majorité des
/// documents confirmés les plus proches (début du document), jamais des auto-confirmés.
pub async fn neighbor_candidates(pool: &PgPool, id: Uuid) -> Result<Vec<candidates::New>> {
    use candidates::{Key, New, Source, Val};
    let neighbors: Vec<Neighbor> = sqlx::query_as(
        "SELECT d.category_id, d.correspondent_id,
                ARRAY(SELECT dt.tag_id FROM document_tags dt WHERE dt.document_id = d.id) AS tag_ids
         FROM document_chunks h
         CROSS JOIN LATERAL (
             SELECT c.document_id, 1 - (c.embedding <=> h.embedding) AS sim
             FROM document_chunks c WHERE c.chunk = 0 AND c.document_id <> h.document_id
             ORDER BY c.embedding <=> h.embedding LIMIT 40) n
         JOIN documents d ON d.id = n.document_id
         WHERE h.document_id = $1 AND h.chunk = 0 AND n.sim >= $2
           AND d.status = 'confirmed' AND d.deleted_at IS NULL
         ORDER BY n.sim DESC LIMIT $3",
    )
    .bind(id)
    .bind(NEIGHBOR_MIN)
    .bind(NEIGHBORS)
    .fetch_all(pool)
    .await?;
    let n = neighbors.len();
    let mut out = Vec::new();
    if n < VOTES_MIN {
        return Ok(out);
    }
    let p = crate::candidates::pct(crate::candidates::settings(pool).await?.conf_text);
    let new = |key, value, k: usize| {
        New::new(key, value, Source::Gedeon, "similar", p)
            .because(format!("{k} documents semblables sur {n}"))
    };
    if let Some((c, k)) = vote(neighbors.iter().filter_map(|x| x.category_id), n) {
        out.push(new(Key::Category, Val::Id(c), k));
    }
    if let Some((c, k)) = vote(neighbors.iter().filter_map(|x| x.correspondent_id), n) {
        out.push(new(Key::Correspondent, Val::Id(c), k));
    }
    let mut all: Vec<Uuid> = neighbors.iter().flat_map(|x| x.tag_ids.clone()).collect();
    all.sort();
    all.dedup();
    for t in all {
        let k = neighbors.iter().filter(|x| x.tag_ids.contains(&t)).count();
        if k >= VOTES_MIN && k * 10 >= n * 6 {
            out.push(new(Key::Tag(t), Val::Tag(true), k));
        }
    }
    Ok(out)
}

/// Rattrapage : documents non classés vectorisés avant leurs voisins (reprise du
/// fonds), dont les suggestions sont recalculées une fois les voisins vectorisés.
async fn refresh_neighbors(pool: &PgPool) -> Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT e.document_id FROM embedding_state e JOIN documents d ON d.id = e.document_id
         WHERE d.status NOT IN ('confirmed') AND d.deleted_at IS NULL AND e.model = $1
           AND e.done = e.total AND e.total > 0
           AND (e.neighbors_at IS NULL OR e.neighbors_at < (
                SELECT max(f.updated_at) FROM embedding_state f
                JOIN documents fd ON fd.id = f.document_id WHERE fd.status = 'confirmed'))
         LIMIT 50",
    )
    .bind(model::MODEL_ID)
    .fetch_all(pool)
    .await?;
    for id in ids {
        neighbors_changed(pool, id).await?;
    }
    Ok(())
}

/// Candidats « documents semblables » d'un document non confirmé (sans effet s'il
/// n'a pas encore de vecteurs). Retourne `true` s'ils ont changé : l'état est alors
/// à recalculer.
pub async fn apply_neighbor_suggestions(pool: &PgPool, id: Uuid) -> Result<bool> {
    sqlx::query("UPDATE embedding_state SET neighbors_at = now() WHERE document_id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    let open: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM documents WHERE id = $1 AND status <> 'confirmed'
                        AND deleted_at IS NULL)",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    if !open {
        return Ok(false);
    }
    let new = neighbor_candidates(pool, id).await?;
    let mut conn = pool.acquire().await?;
    crate::candidates::replace(
        &mut conn,
        id,
        crate::candidates::Source::Gedeon,
        crate::candidates::Scope::Only(&["similar"]),
        &new,
    )
    .await
}

/// Recalcul différé (par le worker) d'un document dont les voisins ont changé.
async fn neighbors_changed(pool: &PgPool, id: Uuid) -> Result<()> {
    if apply_neighbor_suggestions(pool, id).await? {
        crate::jobs::enqueue(
            pool,
            crate::jobs::RECOMPUTE,
            id,
            crate::jobs::PRIORITY_BACKGROUND,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_pgvector() {
        assert_eq!(
            literal(&[0.5, -1.0, f32::NAN]),
            "[0.500000,-1.000000,0.000000]"
        );
    }

    #[test]
    fn votes() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(vote([a, a, a, b].into_iter(), 4), Some((a, 3)));
        assert_eq!(vote([a, a, b, b].into_iter(), 4), None);
        assert_eq!(vote([a, a, a].into_iter(), 10), None);
        assert_eq!(vote([a, a].into_iter(), 2), None);
    }
}
