-- IA et valeurs candidates (F-60, F-64) : confiance par niveau, attente de l'IA et
-- remise à zéro manuelle du compteur du mois.
--
-- Retour en arrière, si besoin (aucune autre donnée touchée) :
--   ALTER TABLE classification_settings DROP COLUMN ai_high, DROP COLUMN ai_medium,
--       DROP COLUMN ai_low;
--   ALTER TABLE documents DROP COLUMN ai_pending;
--   ALTER TABLE ai_usage DROP COLUMN reset_micros, DROP COLUMN reset_at;
--   DELETE FROM _sqlx_migrations WHERE version = 20261229000003;

-- Confiance (en %) des niveaux « élevé », « moyen » et « faible » de l'IA.
ALTER TABLE classification_settings
    ADD COLUMN ai_high smallint NOT NULL DEFAULT 75 CHECK (ai_high BETWEEN 0 AND 100),
    ADD COLUMN ai_medium smallint NOT NULL DEFAULT 50 CHECK (ai_medium BETWEEN 0 AND 100),
    ADD COLUMN ai_low smallint NOT NULL DEFAULT 25 CHECK (ai_low BETWEEN 0 AND 100),
    ADD CONSTRAINT classification_ai_levels CHECK (ai_high >= ai_medium AND ai_medium >= ai_low);

-- Proposition de l'IA attendue : l'état du document n'est calculé qu'après sa
-- réponse (ou son échec définitif). Avec le plafond atteint, « en attente de l'IA ».
ALTER TABLE documents ADD COLUMN ai_pending boolean NOT NULL DEFAULT false;
CREATE INDEX documents_ai_pending_idx ON documents (created_at) WHERE ai_pending;

-- Remise à zéro du compteur du mois par un administrateur : la dépense réelle
-- (`cost_micros`) reste dans l'historique ; le plafond compte à partir de
-- `reset_micros`.
ALTER TABLE ai_usage
    ADD COLUMN reset_micros bigint NOT NULL DEFAULT 0,
    ADD COLUMN reset_at timestamptz;
