-- Échantillon « à contrôler » et garde-fou de l'auto-confirmation (F-64).
--
-- Retour en arrière, si besoin (les mesures sont perdues) :
--   DROP TABLE sample_fields, sample_controls;
--   ALTER TABLE classification_settings DROP COLUMN sample_full, DROP COLUMN sample_mid_until,
--       DROP COLUMN sample_mid_rate, DROP COLUMN sample_rate, DROP COLUMN guard_errors,
--       DROP COLUMN sampling_since, DROP COLUMN suspended_at;
--   UPDATE documents SET status = 'unconfirmed' WHERE status = 'sample';
--   DELETE FROM _sqlx_migrations WHERE version = 20261229000004;

-- Paliers du tirage (repris à chaque activation) : tous les documents jusqu'à
-- `sample_full` contrôles, puis `sample_mid_rate` % jusqu'à `sample_mid_until`
-- contrôles, puis `sample_rate` % en permanence. Garde-fou : plus de
-- `guard_errors` % d'erreurs sur les 100 derniers contrôles.
ALTER TABLE classification_settings
    ADD COLUMN sample_full integer NOT NULL DEFAULT 100 CHECK (sample_full >= 0),
    ADD COLUMN sample_mid_until integer NOT NULL DEFAULT 300 CHECK (sample_mid_until >= 0),
    ADD COLUMN sample_mid_rate smallint NOT NULL DEFAULT 10
        CHECK (sample_mid_rate BETWEEN 0 AND 100),
    ADD COLUMN sample_rate smallint NOT NULL DEFAULT 2 CHECK (sample_rate BETWEEN 0 AND 100),
    ADD COLUMN guard_errors smallint NOT NULL DEFAULT 5 CHECK (guard_errors BETWEEN 0 AND 100),
    -- Début des paliers en cours (dernière activation ou reprise).
    ADD COLUMN sampling_since timestamptz NOT NULL DEFAULT now(),
    -- Auto-confirmation suspendue par le garde-fou ; reprise manuelle.
    ADD COLUMN suspended_at timestamptz;

-- Un document tiré au sort : les valeurs qu'aurait retenues l'auto-confirmation,
-- comparées à la validation humaine.
CREATE TABLE sample_controls (
    id          uuid PRIMARY KEY,
    document_id uuid REFERENCES documents (id) ON DELETE SET NULL,
    drawn_at    timestamptz NOT NULL DEFAULT now(),
    checked_at  timestamptz,
    user_id     uuid REFERENCES users (id) ON DELETE SET NULL,
    -- Au moins un champ corrigé.
    error       boolean
);
CREATE INDEX sample_controls_document_idx ON sample_controls (document_id) WHERE checked_at IS NULL;
CREATE INDEX sample_controls_checked_idx ON sample_controls (checked_at DESC) WHERE checked_at IS NOT NULL;

CREATE TABLE sample_fields (
    control_id  uuid NOT NULL REFERENCES sample_controls (id) ON DELETE CASCADE,
    -- category, correspondent, date, tags, custom
    field       text NOT NULL,
    field_id    uuid,
    -- Valeur retenue automatiquement, puis valeur confirmée.
    auto_value  jsonb NOT NULL,
    final_value jsonb,
    ok          boolean,
    -- Niveau de l'IA si elle proposait la valeur retenue ; sources de cette valeur.
    ai_level    text,
    sources     text[] NOT NULL DEFAULT '{}'
);
CREATE INDEX sample_fields_control_idx ON sample_fields (control_id);
