-- M3 : traitement des documents (OCR, vignettes, extraction, suggestions).

-- File de tâches traitée par `gedeon worker` (SELECT … FOR UPDATE SKIP LOCKED).
CREATE TYPE job_status AS ENUM ('queued', 'running', 'done', 'failed');

CREATE TABLE jobs (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind         text NOT NULL,
    document_id  uuid REFERENCES documents (id) ON DELETE CASCADE,
    -- Plus petit = plus prioritaire (dépôt manuel 10, migration 100).
    priority     smallint NOT NULL DEFAULT 50,
    status       job_status NOT NULL DEFAULT 'queued',
    attempts     integer NOT NULL DEFAULT 0,
    max_attempts integer NOT NULL DEFAULT 3,
    run_after    timestamptz NOT NULL DEFAULT now(),
    locked_at    timestamptz,
    last_error   text,
    created_at   timestamptz NOT NULL DEFAULT now(),
    finished_at  timestamptz
);

-- Une seule tâche en attente par (type, document) : les dépôts successifs ne s'empilent pas.
CREATE UNIQUE INDEX jobs_one_queued ON jobs (kind, document_id) WHERE status = 'queued';
CREATE INDEX jobs_ready ON jobs (priority, run_after, id) WHERE status = 'queued';
CREATE INDEX jobs_document ON jobs (document_id);

-- Résultat du traitement de chaque fichier.
ALTER TABLE document_files
    -- Texte extrait (couche texte, OCR, contenu texte ou bureautique).
    ADD COLUMN text_content  text NOT NULL DEFAULT '',
    -- Version PDF avec couche texte produite par l'OCR (même dossier que l'original).
    ADD COLUMN ocr_name      text,
    ADD COLUMN page_count    integer,
    ADD COLUMN has_thumbnail boolean NOT NULL DEFAULT false,
    ADD COLUMN processed_at  timestamptz,
    ADD COLUMN process_error text;

ALTER TABLE documents
    -- Données lues dans le document (QR-facture, dates trouvées…).
    ADD COLUMN extracted   jsonb NOT NULL DEFAULT '{}',
    -- Propositions de classement (catégorie, correspondant, date, étiquettes, montant) et leurs motifs.
    ADD COLUMN suggestions jsonb NOT NULL DEFAULT '{}';

-- Règles de suggestion (F-13).
CREATE TYPE rule_kind AS ENUM ('keyword', 'regex', 'iban');

CREATE TABLE rules (
    id               uuid PRIMARY KEY,
    name             text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    kind             rule_kind NOT NULL,
    pattern          text NOT NULL CHECK (length(pattern) BETWEEN 1 AND 500),
    category_id      uuid REFERENCES categories (id) ON DELETE SET NULL,
    correspondent_id uuid REFERENCES correspondents (id) ON DELETE SET NULL,
    tag_ids          uuid[] NOT NULL DEFAULT '{}',
    enabled          boolean NOT NULL DEFAULT true,
    position         integer NOT NULL DEFAULT 0,
    created_at       timestamptz NOT NULL DEFAULT now()
);
