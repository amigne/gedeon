-- Confiances des sources réglables (F-64) : étiquette fixée par la source d'arrivée,
-- QR-facture, import (métadonnées fournies, migration), méthodes de Gedeon qui lisent le
-- texte (nom reconnu, date extraite, documents semblables, catégorie habituelle).
--
-- Retour en arrière, si besoin :
--   ALTER TABLE classification_settings DROP COLUMN conf_arrival, DROP COLUMN conf_qr,
--       DROP COLUMN conf_import, DROP COLUMN conf_text;
--   DELETE FROM _sqlx_migrations WHERE version = 20261229000005;
ALTER TABLE classification_settings
    ADD COLUMN conf_arrival smallint NOT NULL DEFAULT 100 CHECK (conf_arrival BETWEEN 0 AND 100),
    ADD COLUMN conf_qr smallint NOT NULL DEFAULT 100 CHECK (conf_qr BETWEEN 0 AND 100),
    ADD COLUMN conf_import smallint NOT NULL DEFAULT 75 CHECK (conf_import BETWEEN 0 AND 100),
    ADD COLUMN conf_text smallint NOT NULL DEFAULT 50 CHECK (conf_text BETWEEN 0 AND 100);
