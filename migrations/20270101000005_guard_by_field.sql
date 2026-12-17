-- Garde-fou de l'auto-confirmation par champ (issues #87, #88, #95).
--
-- Retour en arrière, si besoin :
--   ALTER TABLE tags DROP COLUMN technical;
--   ALTER TABLE sample_fields DROP COLUMN missing;
--   ALTER TABLE classification_settings DROP COLUMN suspended_reason;
--   DELETE FROM _sqlx_migrations WHERE version = 20270101000005;

-- Étiquette technique (provenance d'un import, par exemple `from:mayan`) : elle décrit
-- d'où vient le document, pas son contenu ; le garde-fou ne la mesure pas.
ALTER TABLE tags ADD COLUMN technical boolean NOT NULL DEFAULT false;
-- Étiquette de provenance par défaut de `gedeon-migrate-mayan`, déjà posée.
UPDATE tags SET technical = true WHERE lower(name) = 'from:mayan';

-- Valeur laissée vide par l'auto-confirmation puis remplie à la validation : comptée à
-- part, ni succès ni erreur.
ALTER TABLE sample_fields ADD COLUMN missing boolean NOT NULL DEFAULT false;

-- Champ et taux qui ont déclenché la dernière suspension.
ALTER TABLE classification_settings ADD COLUMN suspended_reason jsonb;
