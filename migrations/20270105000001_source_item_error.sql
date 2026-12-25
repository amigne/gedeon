-- Erreur propre à un fichier ou un message, distincte d'une panne de la source (issue #204).
-- `last_error` et `last_ok_at` ne parlent plus que de la relève elle-même.
ALTER TABLE sources
    ADD COLUMN item_error       text,
    ADD COLUMN item_error_since timestamptz;
