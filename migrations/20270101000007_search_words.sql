-- Tolérance aux fautes : les mots proches sont cherchés dans le vocabulaire des
-- documents, puis les documents par l'index du plein texte. Comparer la recherche au
-- texte de chaque document prenait plusieurs secondes sur quelques milliers de documents.

-- Coupe les suites de plus de 100 caractères sans espace : l'analyseur de PostgreSQL y
-- passe un temps quadratique (plusieurs minutes pour certains textes de 300 Ko). Longues
-- répétitions d'un même signe (pointillés, soulignés) d'abord remplacées par une espace,
-- pour ne pas couper le mot ou le montant qui les suit.
-- Pas de « \1 » dans l'expression : coût explosif sur une ponctuation variée.
CREATE FUNCTION gedeon_break_runs(txt text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    AS $$
    SELECT regexp_replace(
        regexp_replace(txt, '\.{10,}|_{10,}|-{10,}|={10,}|\*{10,}|~{10,}|…{10,}|·{10,}', ' ', 'g'),
        '(\S{100})(?=\S)', '\1 ', 'g')
$$;

-- Texte à analyser, le même pour l'index, le vocabulaire et les recherches, sans quoi
-- PostgreSQL ne le découpe pas toujours de la même façon. Sans accents ; remplacés par des
-- espaces : barres obliques (« Berne/Lausanne » serait un seul mot, un nom de fichier),
-- chevrons (lus comme des balises) et tirets longs (« 2020–2024 » deviendrait 2020 et -2024).
-- Mêmes signes dans `JOINERS` (documents.rs), pour les recherches et les extraits.
CREATE FUNCTION gedeon_search_clean(txt text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    AS $$
    SELECT gedeon_break_runs(translate(gedeon_unaccent(translate(txt, '–—', '  ')), '<>/\', '    '))
$$;

-- Mots d'un texte passé par gedeon_search_clean et mis en minuscules, découpés comme pour
-- le plein texte : un mot du vocabulaire retrouve ses documents. 12 : espaces.
CREATE FUNCTION gedeon_search_tokens(txt text) RETURNS SETOF text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
    SELECT DISTINCT token FROM ts_parse('pg_catalog.default', txt)
    WHERE tokid <> 12 AND length(token) BETWEEN 3 AND 60
$$;

CREATE TABLE search_words (word text PRIMARY KEY);

-- Dernière indexation : le nettoyage du vocabulaire ne relit sous verrou que les
-- documents indexés pendant qu'il travaillait.
ALTER TABLE documents ADD COLUMN search_at timestamptz NOT NULL DEFAULT now();

-- Index d'un document : titre (A), correspondant, catégorie, étiquettes et champs (B),
-- notes (C), contenu (D).
CREATE FUNCTION gedeon_search_index(doc uuid) RETURNS void
    LANGUAGE sql
    AS $$
    WITH meta AS (
        SELECT gedeon_search_clean(d.title) AS title,
            gedeon_search_clean(concat_ws(' ',
                (SELECT c.name || ' ' || coalesce(
                        (SELECT string_agg(a.alias, ' ') FROM correspondent_aliases a
                         WHERE a.correspondent_id = c.id), '')
                 FROM correspondents c WHERE c.id = d.correspondent_id),
                (SELECT k.name FROM categories k WHERE k.id = d.category_id),
                (SELECT string_agg(t.name, ' ') FROM document_tags dt
                 JOIN tags t ON t.id = dt.tag_id WHERE dt.document_id = d.id),
                (SELECT string_agg(v.value #>> '{}', ' ') FROM document_field_values v
                 WHERE v.document_id = d.id))) AS text,
            gedeon_search_clean(d.notes) AS notes,
            gedeon_search_clean(left(d.content, 300000)) AS content
        FROM documents d WHERE d.id = doc
    )
    UPDATE documents d SET
        search_vector =
            setweight(to_tsvector('gedeon_fr', meta.title), 'A')
            || setweight(to_tsvector('gedeon_fr', meta.text), 'B')
            || setweight(to_tsvector('gedeon_fr', meta.notes), 'C')
            || setweight(to_tsvector('gedeon_fr', meta.content), 'D'),
        search_text = lower(
            concat_ws(' ', meta.title, meta.text, meta.notes, left(meta.content, 20000))),
        search_at = clock_timestamp()
    FROM meta
    WHERE d.id = doc
$$;

-- Index d'un document et vocabulaire. Le verrou, compatible entre documents, attend la fin
-- d'un éventuel nettoyage du vocabulaire. Les mots sont ajoutés dans l'ordre pour que deux
-- documents traités en même temps ne se bloquent pas mutuellement.
CREATE OR REPLACE FUNCTION gedeon_search_refresh(doc uuid) RETURNS void
    LANGUAGE sql
    AS $$
    LOCK TABLE search_words IN ROW EXCLUSIVE MODE;
    SELECT gedeon_search_index(doc);
    INSERT INTO search_words
        SELECT w FROM documents d, gedeon_search_tokens(d.search_text) w
        WHERE d.id = doc AND NOT EXISTS (SELECT 1 FROM search_words x WHERE x.word = w)
        ORDER BY w
        ON CONFLICT DO NOTHING;
$$;

-- Documents existants. Index supprimés d'abord : les reconstruire est plus rapide.
DROP INDEX documents_search_trgm_idx;
DROP INDEX documents_search_idx;
SELECT gedeon_search_index(id) FROM documents;
CREATE INDEX documents_search_idx ON documents USING gin (search_vector);
INSERT INTO search_words
    SELECT DISTINCT w FROM documents d, gedeon_search_tokens(d.search_text) w;
CREATE INDEX search_words_trgm_idx ON search_words USING gin (word gin_trgm_ops);
