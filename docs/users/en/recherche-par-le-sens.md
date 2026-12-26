**English** · [Français](../fr/recherche-par-le-sens.md) · [Contents](index.md)

# Semantic search

Semantic search complements the full-text search: “power bill” finds an electricity invoice, a question
in German finds documents in French. It is **off by default**. The model runs on the machine: no text
leaves it.

## Activation

In `compose.override.yaml`, for `app` and `worker` (see [Installation](installation.md#4-configuration)):

```yaml
services:
  app:
    environment: &settings
      GEDEON_SEMANTIC__ENABLED: "true"
  worker:
    environment: *settings
```

Then run `docker compose up -d`. At startup, the worker downloads the model, only once:

- `voyage-4-nano` (Apache 2.0 license), ONNX variant quantized to 4 bits, about 250 MB;
- files from the Hugging Face repository `onnx-community/voyage-4-nano-ONNX`, at a pinned revision;
- stored in `GEDEON_DATA_DIR/models/voyage-4-nano-q4-512/`.

Each file is checked by its size and its SHA-256 fingerprint, which are part of Gedeon. A file that
differs is deleted, then downloaded again. If this fails, the worker tries again every hour; the error is
shown in **Settings › Semantic search**.

**Without Internet access**: copy the three files (`tokenizer.json`, `model_q4.onnx`,
`model_q4.onnx_data`, the last two from the `onnx/` folder of the repository) to this folder, or give a
mirror with `GEDEON_SEMANTIC__DOWNLOAD_URL`. They are checked in the same way.

## Backfill and resources

- The worker computes the vectors of the documents (title and text, in chunks of 512 tokens, 16 at most
  per document) **when its task queue is empty**. It stops between two chunks as soon as a document
  arrives, then resumes where it was. The computation runs at low priority (`nice 10`) on 2 threads.
- Order: the most recent documents first. A document being processed (OCR) waits until this is done.
- **Duration**: about 2 seconds per chunk of 512 tokens on 2 vCPUs, that is about 1 s for a one-page
  letter. Allow a night for 10,000 documents. Progress is shown in **Settings › Semantic search**, and on
  the home page of administrators until the backfill is finished. Documents not processed yet can still be
  found by the full-text search.
- A document is computed again when its title or its text changes (OCR started again, new file). If this
  fails, it is tried again the next day.
- **Memory**: about 360 MB more for the worker, which keeps the model loaded. The web server also loads
  the model, at startup or as soon as it is downloaded, and keeps it: about 250 MB more (`memoire_mo`
  value of the log “modèle d'embeddings chargé”). A search therefore never waits for it to load (one to
  three seconds). On a small machine, `GEDEON_SEMANTIC__IDLE_MINUTES=10` releases it after 10 minutes
  without a search; the next search loads it again.
- **Measurements**: at the `debug` level (`GEDEON_LOG__FILTER: "info,gedeon=debug"`), the server logs the
  duration of each step of a search (encoding of the question, full text, by meaning, full text and
  meaning).
- **Database**: about 1 KB per chunk (vectors of 512 dimensions in half precision), plus the HNSW index,
  that is a few tens of MB for 10,000 documents.

## Use and settings

- In the **Documents** list, a search takes place in two steps. The full-text results are shown at once.
  Those found **only** by meaning come next and are added after them, without reordering what is already
  shown (“+ N by meaning”, “semantic search…” while waiting). The **By meaning** checkbox goes back to
  full text only, including in a saved search. The API keeps the hybrid search, where the full-text and
  semantic rankings are merged (Reciprocal Rank Fusion); `meaning=true` only returns the documents found
  by meaning and not by full text. The highlighted excerpts remain those of the full text.
- The list loads in batches of 50 as you scroll, without pages. First the full-text documents, then those
  found by meaning. A filter that narrows the list (category, correspondent, tag, status, shorter period)
  applies at once to the documents already loaded, then the server completes the list with this filter.
  Removing or widening a filter, or changing the search, runs the query again. When you come back from a
  document page, the list and the scroll position are restored.
- A document found **only** by meaning must exceed a similarity of 0.45
  (`GEDEON_SEMANTIC__MIN_SIMILARITY`). This value was chosen on a test corpus: 90% of the expected
  documents exceed it, unrelated questions stay below 0.4. Higher, there are fewer results; lower, more
  noise.
- Filing suggestions take the most similar filed documents into account: a category, a correspondent or a
  tag shared by at least 3 of the 10 closest, and by 60% of them, is suggested (the reason gives the number
  of similar documents). Rules and correspondents recognized in the text take precedence.
- **Turning off**: `GEDEON_SEMANTIC__ENABLED: "false"`, then `docker compose up -d`. The search goes back to
  full text only. The vectors stay in the database; delete the `models/` folder to free the space of the
  model.
