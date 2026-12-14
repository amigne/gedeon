-- V2.4 : classification assistée par IA (F-60).

-- Réglages du fournisseur (ligne unique), saisis par un administrateur. La clé
-- d'API est chiffrée avec la clé maîtresse et n'est jamais renvoyée par l'API.
CREATE TABLE ai_settings (
    id                 boolean PRIMARY KEY DEFAULT true CHECK (id),
    enabled            boolean NOT NULL DEFAULT false,
    -- Date de la dernière activation : seuls les documents arrivés depuis reçoivent
    -- une proposition automatique (ni le fonds existant ni les retraitements).
    enabled_at         timestamptz,
    provider           text NOT NULL DEFAULT 'anthropic'
                       CHECK (provider IN ('anthropic', 'mistral', 'openai', 'openai_compatible')),
    model              text NOT NULL DEFAULT 'claude-haiku-5-5',
    secret             bytea,
    -- Plafond de dépense mensuel, en cents de dollar ; 0 : aucun appel.
    monthly_budget_cents integer NOT NULL DEFAULT 500
                       CHECK (monthly_budget_cents BETWEEN 0 AND 1000000),
    -- Texte envoyé au plus par document, en caractères.
    max_chars          integer NOT NULL DEFAULT 12000 CHECK (max_chars BETWEEN 1000 AND 100000),
    -- Consignes supplémentaires de l'administrateur, ajoutées au prompt.
    instructions       text NOT NULL DEFAULT '' CHECK (char_length(instructions) <= 500),
    updated_at         timestamptz
);
INSERT INTO ai_settings DEFAULT VALUES;

-- Consommation par mois civil (fuseau de l'instance), coûts en micro-dollars.
CREATE TABLE ai_usage (
    month              text PRIMARY KEY CHECK (month ~ '^\d{4}-\d{2}$'),
    calls              integer NOT NULL DEFAULT 0,
    failures           integer NOT NULL DEFAULT 0,
    input_tokens       bigint NOT NULL DEFAULT 0,
    output_tokens      bigint NOT NULL DEFAULT 0,
    cache_write_tokens bigint NOT NULL DEFAULT 0,
    cache_read_tokens  bigint NOT NULL DEFAULT 0,
    cost_micros        bigint NOT NULL DEFAULT 0,
    -- Plafond atteint ce mois-ci : plus aucun appel jusqu'au mois suivant.
    capped_at          timestamptz
);

-- Appels en cours : coût maximal réservé avant l'appel, pour que deux appels
-- simultanés (worker et action manuelle) ne dépassent pas le plafond. Une
-- réservation de plus de 10 minutes est ignorée (processus interrompu).
CREATE TABLE ai_reservations (
    id          uuid PRIMARY KEY,
    month       text NOT NULL,
    cost_micros bigint NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

-- Proposition de l'IA (identifiants validés), conservée à part pour survivre
-- à un retraitement ; fusionnée dans `suggestions` sans écraser les règles.
ALTER TABLE documents
    ADD COLUMN ai_suggestions jsonb,
    ADD COLUMN ai_suggested_at timestamptz,
    ADD COLUMN ai_error text;
