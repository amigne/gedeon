-- Tolérance aux fautes : les mots proches sont cherchés dans le vocabulaire des
-- documents, puis les documents par l'index du plein texte. Comparer la recherche au
-- texte de chaque document prenait plusieurs secondes sur quelques milliers de documents.
CREATE TABLE search_words (word text PRIMARY KEY);

-- Mots d'un texte (déjà en minuscules et sans accents), découpés comme pour le plein
-- texte : un mot du vocabulaire retrouve donc toujours ses documents. 12 : espaces.
CREATE FUNCTION gedeon_search_tokens(txt text) RETURNS SETOF text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
    SELECT DISTINCT token FROM ts_parse('pg_catalog.default', txt)
    WHERE tokid <> 12 AND length(token) BETWEEN 3 AND 60
$$;

INSERT INTO search_words
    SELECT DISTINCT w FROM documents d, gedeon_search_tokens(d.search_text) w;

CREATE INDEX search_words_trgm_idx ON search_words USING gin (word gin_trgm_ops);
DROP INDEX documents_search_trgm_idx;

-- Comme avant, et complète le vocabulaire. Le verrou, compatible entre documents, attend
-- la fin d'un éventuel nettoyage du vocabulaire. Les mots sont ajoutés dans l'ordre pour
-- que deux documents traités en même temps ne se bloquent pas mutuellement.
CREATE OR REPLACE FUNCTION gedeon_search_refresh(doc uuid) RETURNS void
    LANGUAGE sql
    AS $$
    LOCK TABLE search_words IN ROW EXCLUSIVE MODE;
    WITH meta AS (
        SELECT concat_ws(' ',
            (SELECT c.name || ' ' || coalesce(
                    (SELECT string_agg(a.alias, ' ') FROM correspondent_aliases a
                     WHERE a.correspondent_id = c.id), '')
             FROM correspondents c WHERE c.id = d.correspondent_id),
            (SELECT k.name FROM categories k WHERE k.id = d.category_id),
            (SELECT string_agg(t.name, ' ') FROM document_tags dt
             JOIN tags t ON t.id = dt.tag_id WHERE dt.document_id = d.id),
            (SELECT string_agg(v.value #>> '{}', ' ') FROM document_field_values v
             WHERE v.document_id = d.id)
        ) AS text
        FROM documents d WHERE d.id = doc
    )
    UPDATE documents d SET
        search_vector =
            setweight(to_tsvector('gedeon_fr', d.title), 'A')
            || setweight(to_tsvector('gedeon_fr', meta.text), 'B')
            || setweight(to_tsvector('gedeon_fr', d.notes), 'C')
            || setweight(to_tsvector('gedeon_fr', left(d.content, 300000)), 'D'),
        search_text = gedeon_unaccent(lower(
            concat_ws(' ', d.title, meta.text, d.notes, left(d.content, 20000))))
    FROM meta
    WHERE d.id = doc;
    INSERT INTO search_words
        SELECT w FROM documents d, gedeon_search_tokens(d.search_text) w
        WHERE d.id = doc AND NOT EXISTS (SELECT 1 FROM search_words x WHERE x.word = w)
        ORDER BY w
        ON CONFLICT DO NOTHING;
$$;
