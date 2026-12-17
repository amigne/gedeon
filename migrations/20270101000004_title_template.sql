-- Titre automatique d'après un modèle (issue #91).
--
-- Modèle (vide : fonction désactivée, valeur par défaut) et format de la date.
ALTER TABLE classification_settings
    ADD COLUMN title_template text NOT NULL DEFAULT ''
        CHECK (length(title_template) <= 200),
    ADD COLUMN title_date_format text NOT NULL DEFAULT 'JJ.MM.AAAA'
        CHECK (length(title_date_format) BETWEEN 1 AND 50);

-- Origine du titre : nom du premier fichier (`file`), modèle (`generated`), saisi par
-- un humain (`user`) ou repris d'un autre logiciel (`import`). Seuls `file` et
-- `generated` sont remplacés par le modèle. Par défaut `user` : un titre dont
-- l'origine est incertaine n'est jamais écrasé.
ALTER TABLE documents
    ADD COLUMN title_source text NOT NULL DEFAULT 'user'
        CHECK (title_source IN ('file', 'generated', 'user', 'import'));

-- Documents existants. Seule la nouvelle colonne est écrite : ni le titre, ni la
-- date de modification, ni aucun traitement ne sont touchés.
UPDATE documents d SET title_source = 'import'
WHERE d.source = 'mayan'
   OR EXISTS (SELECT 1 FROM document_external_refs r WHERE r.document_id = d.id);

-- Titre égal à celui tiré du nom du premier fichier (même calcul que
-- `documents::default_title` ; un écart laisse `user`, par prudence).
UPDATE documents d SET title_source = 'file'
FROM (
    SELECT DISTINCT ON (f.document_id) f.document_id, regexp_replace(f.original_name, '^.*/', '') AS base
    FROM document_files f
    ORDER BY f.document_id, f.position
) first
WHERE first.document_id = d.id
  AND d.title_source = 'user'
  AND d.title = coalesce(nullif(left(btrim(regexp_replace(translate(
          CASE WHEN first.base ~ '^\.[^.]*$' THEN first.base
               WHEN first.base ~ '\.' THEN regexp_replace(first.base, '\.[^.]*$', '')
               ELSE first.base END,
          '_-', '  '), '\s+', ' ', 'g')), 300), ''), 'Document sans titre');
