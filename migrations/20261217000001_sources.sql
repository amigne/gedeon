-- M6 : sources automatiques (F-02 dossier surveillé, F-03 boîte IMAP).
CREATE TYPE source_kind AS ENUM ('folder', 'imap');

CREATE TABLE sources (
    id             uuid PRIMARY KEY,
    kind           source_kind NOT NULL,
    name           text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    enabled        boolean NOT NULL DEFAULT true,
    -- Paramètres non secrets (dossier, serveur, expéditeurs autorisés…).
    settings       jsonb NOT NULL DEFAULT '{}',
    -- Mot de passe IMAP chiffré (clé maîtresse), jamais renvoyé par l'API.
    secret         bytea,
    -- Étiquettes posées sur les documents reçus.
    tag_ids        uuid[] NOT NULL DEFAULT '{}',
    interval_secs  integer NOT NULL DEFAULT 300 CHECK (interval_secs BETWEEN 30 AND 86400),
    run_requested  boolean NOT NULL DEFAULT false,
    last_run_at    timestamptz,
    last_ok_at     timestamptz,
    last_error     text,
    -- Compte rendu de la dernière relève : { imported, duplicates, rejected, ignored, messages: [...] }.
    last_report    jsonb NOT NULL DEFAULT '{}',
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX sources_name_idx ON sources (lower(name));
