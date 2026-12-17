-- Fichiers texte : encodage de l'original (#74), trouvé au dépôt sur le fichier entier
-- et servi tel quel à l'affichage, sans relire le fichier. NULL : autre type de
-- fichier, ou fichier texte déposé avant cette migration (l'encodage est alors
-- recalculé à l'affichage).
--
-- Retour en arrière, si besoin :
--   ALTER TABLE document_files DROP COLUMN charset;
--   DELETE FROM _sqlx_migrations WHERE version = 20270101000001;
ALTER TABLE document_files
    ADD COLUMN charset text
        CHECK (charset IS NULL OR charset IN ('utf-8', 'windows-1252'));
