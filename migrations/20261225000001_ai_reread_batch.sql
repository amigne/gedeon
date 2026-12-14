-- V2.5 : relecture des pages par l'IA (F-63) et reprise du fonds migré par lots (F-62).

-- Réglages distincts, désactivés par défaut.
ALTER TABLE ai_settings
    ADD COLUMN reread_enabled  boolean NOT NULL DEFAULT false,
    ADD COLUMN backfill_enabled boolean NOT NULL DEFAULT false;

-- Texte relu validé, par page du fichier ({"3": "texte"}) : il remplace le texte de
-- Tesseract de ces pages dans le texte du document (recherche, classification) ; le
-- texte de Tesseract reste dans text_content (retour possible), la couche texte du PDF
-- n'est pas modifiée.
ALTER TABLE document_files
    ADD COLUMN reread jsonb NOT NULL DEFAULT '{}'::jsonb;

-- Qualité de lecture estimée sans IA (part de mots plausibles, de 0 à 1) ; NULL :
-- pas encore mesurée ou pas de texte.
ALTER TABLE documents
    ADD COLUMN read_quality real CHECK (read_quality BETWEEN 0 AND 1);
CREATE INDEX documents_read_quality_idx ON documents (read_quality)
    WHERE read_quality IS NOT NULL AND deleted_at IS NULL;

-- Relectures demandées : pages choisies, puis texte relu en attente de validation.
CREATE TABLE ai_rereads (
    id           uuid PRIMARY KEY,
    document_id  uuid NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    user_id      uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    -- queued → ready | failed ; ready → applied | discarded
    status       text NOT NULL DEFAULT 'queued'
                 CHECK (status IN ('queued', 'ready', 'failed', 'applied', 'discarded')),
    -- [{"file_id": …, "page": n, "number": n global}]
    pages        jsonb NOT NULL,
    -- [{"file_id": …, "page": n, "number": n, "text": "…"}] une fois relu
    result       jsonb,
    error        text,
    cost_micros  bigint NOT NULL DEFAULT 0,
    finished_at  timestamptz
);
CREATE INDEX ai_rereads_document_idx ON ai_rereads (document_id, created_at DESC);

-- Écart entre une proposition de la reprise et le classement existant (F-62).
ALTER TABLE documents
    ADD COLUMN ai_gap boolean NOT NULL DEFAULT false;
CREATE INDEX documents_ai_gap_idx ON documents (id) WHERE ai_gap;

-- Reprise du fonds migré : une campagne à la fois.
CREATE TABLE ai_backfills (
    id           uuid PRIMARY KEY,
    created_at   timestamptz NOT NULL DEFAULT now(),
    created_by   uuid REFERENCES users(id) ON DELETE SET NULL,
    filters      jsonb NOT NULL,
    -- running | paused (plafond, erreur du fournisseur) | canceling | canceled | done
    status       text NOT NULL DEFAULT 'running'
                 CHECK (status IN ('running', 'paused', 'canceling', 'canceled', 'done')),
    message      text,
    total        integer NOT NULL,
    finished_at  timestamptz
);
CREATE UNIQUE INDEX ai_backfills_active_idx ON ai_backfills ((true))
    WHERE status IN ('running', 'paused', 'canceling');

-- Lots soumis à l'API Message Batches (identifiants persistés : reprise après
-- redémarrage du worker).
CREATE TABLE ai_batches (
    id                uuid PRIMARY KEY,
    backfill_id       uuid NOT NULL REFERENCES ai_backfills(id) ON DELETE CASCADE,
    provider_batch_id text,
    created_at        timestamptz NOT NULL DEFAULT now(),
    -- preparing (réservé, pas encore accepté) → submitted → ended → collected
    status            text NOT NULL DEFAULT 'preparing'
                      CHECK (status IN ('preparing', 'submitted', 'ended', 'collected')),
    month             text NOT NULL,
    model             text NOT NULL,
    -- Empreinte du catalogue envoyé : les références (C3, K12…) des réponses ne sont
    -- lues qu'avec le même catalogue, sinon les requêtes sont renvoyées.
    catalog_sha       text NOT NULL,
    reserved_micros   bigint NOT NULL,
    cost_micros       bigint NOT NULL DEFAULT 0,
    requests          integer NOT NULL,
    counts            jsonb,
    checked_at        timestamptz,
    cancel_sent_at    timestamptz,
    ended_at          timestamptz
);
CREATE INDEX ai_batches_open_idx ON ai_batches (backfill_id) WHERE status <> 'collected';

CREATE TABLE ai_backfill_items (
    backfill_id  uuid NOT NULL REFERENCES ai_backfills(id) ON DELETE CASCADE,
    document_id  uuid NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    batch_id     uuid REFERENCES ai_batches(id) ON DELETE SET NULL,
    -- pending → submitted → done | failed (après un second échec) ; skipped : document
    -- devenu inutilisable (corbeille, texte vide)
    state        text NOT NULL DEFAULT 'pending'
                 CHECK (state IN ('pending', 'submitted', 'done', 'failed', 'skipped')),
    attempts     smallint NOT NULL DEFAULT 0,
    error        text,
    PRIMARY KEY (backfill_id, document_id)
);
CREATE INDEX ai_backfill_items_pending_idx ON ai_backfill_items (backfill_id)
    WHERE state = 'pending';
CREATE INDEX ai_backfill_items_batch_idx ON ai_backfill_items (batch_id);
