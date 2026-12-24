-- Mots avec chiffre et accent (« 3ème ») : la recherche et l'index sont déjà sans accents
-- (gedeon_search_clean), mais les extraits partent du texte d'origine, où ces mots
-- gardaient leur accent et n'étaient pas surlignés (issue #132). L'index ne change pas.
ALTER TEXT SEARCH CONFIGURATION gedeon_fr
    ALTER MAPPING FOR numword, numhword, hword_numpart WITH public.unaccent, simple;

-- Index d'un document (voir 20270101000007). Celui de PostgreSQL est limité à 1 Mo : un
-- texte fait de dizaines de milliers de mots longs, tous différents, le dépassait et le
-- document n'était pas indexé (issue #132). Son début seul est alors indexé, la moitié du
-- texte étant retirée autant de fois que nécessaire.
CREATE OR REPLACE FUNCTION gedeon_search_index(doc uuid) RETURNS void
    LANGUAGE plpgsql
    AS $$
DECLARE
    size integer := 300000;
BEGIN
    LOOP
        BEGIN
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
                    gedeon_search_clean(left(d.notes, size)) AS notes,
                    gedeon_search_clean(left(d.content, size)) AS content
                FROM documents d WHERE d.id = doc
            )
            UPDATE documents d SET
                search_vector =
                    setweight(to_tsvector('gedeon_fr', meta.title), 'A')
                    || setweight(to_tsvector('gedeon_fr', meta.text), 'B')
                    || setweight(to_tsvector('gedeon_fr', meta.notes), 'C')
                    || setweight(to_tsvector('gedeon_fr', meta.content), 'D'),
                search_text = lower(concat_ws(
                    ' ', meta.title, meta.text, meta.notes, left(meta.content, 20000))),
                search_at = clock_timestamp()
            FROM meta
            WHERE d.id = doc;
            RETURN;
        EXCEPTION WHEN program_limit_exceeded THEN
            IF size < 1000 THEN
                RAISE;
            END IF;
            size := size / 2;
        END;
    END LOOP;
END
$$;
