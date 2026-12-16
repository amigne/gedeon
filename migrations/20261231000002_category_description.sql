-- Catalogue : description facultative d'une catégorie (#17), transmise à l'IA à la
-- suite du nom pour préciser la frontière entre catégories voisines (par exemple
-- Information et Courrier). Une ligne, 300 caractères au plus ; NULL : aucune.
--
-- Retour en arrière, si besoin :
--   ALTER TABLE categories DROP COLUMN description;
--   DELETE FROM _sqlx_migrations WHERE version = 20261231000002;
ALTER TABLE categories
    ADD COLUMN description text
        CHECK (description IS NULL OR length(description) BETWEEN 1 AND 300);
