-- Candidats de Gedeon (F-13, F-64) : confiance réglable par règle et marque des
-- correspondants créés automatiquement (QR-facture, IA).
--
-- Retour en arrière, si besoin (aucune autre donnée touchée) :
--   ALTER TABLE rules DROP COLUMN confidence;
--   ALTER TABLE correspondents DROP COLUMN auto_created;
--   DELETE FROM _sqlx_migrations WHERE version = 20261229000002;

-- Confiance des candidats d'une règle, en pour cent.
ALTER TABLE rules
    ADD COLUMN confidence smallint NOT NULL DEFAULT 75 CHECK (confidence BETWEEN 50 AND 100);

-- Correspondant créé par Gedeon, pas par un humain ; la marque disparaît quand un
-- rédacteur le modifie.
ALTER TABLE correspondents ADD COLUMN auto_created boolean NOT NULL DEFAULT false;
