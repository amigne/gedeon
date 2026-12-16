-- Fin de la marque « écart avec l'IA » (F-62 réduit à « reproposer par lots », F-64) :
-- les résultats de la reprise par lots sont des candidats de l'IA, comparés comme les
-- autres. La marque et son index disparaissent.
--
-- Retour en arrière, si besoin (les marques sont perdues) :
--   ALTER TABLE documents ADD COLUMN ai_gap boolean NOT NULL DEFAULT false;
--   CREATE INDEX documents_ai_gap_idx ON documents (id) WHERE ai_gap;
--   DELETE FROM _sqlx_migrations WHERE version = 20261229000006;
DROP INDEX IF EXISTS documents_ai_gap_idx;
ALTER TABLE documents DROP COLUMN ai_gap;
