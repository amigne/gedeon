-- M5 : recherche plein texte (F-30) et recherches enregistrées (F-33).

-- unaccent() n'est pas IMMUTABLE ; cette enveloppe l'est (dictionnaire fixé),
-- ce qui permet de l'utiliser dans un index.
CREATE FUNCTION gedeon_unaccent(text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    AS $$ SELECT public.unaccent('public.unaccent'::regdictionary, $1) $$;

-- Configuration française insensible aux accents : « impôts » = « impots ».
CREATE TEXT SEARCH CONFIGURATION gedeon_fr (COPY = pg_catalog.french);
ALTER TEXT SEARCH CONFIGURATION gedeon_fr
    ALTER MAPPING FOR hword, hword_part, word WITH public.unaccent, french_stem;

ALTER TABLE documents
    ADD COLUMN search_vector tsvector NOT NULL DEFAULT ''::tsvector,
    -- Texte sans accents ni majuscules, pour la tolérance aux fautes (trigrammes).
    ADD COLUMN search_text text NOT NULL DEFAULT '';

-- Recalcule l'index d'un document : titre (A), correspondant, catégorie,
-- étiquettes et champs (B), notes (C), contenu (D).
CREATE FUNCTION gedeon_search_refresh(doc uuid) RETURNS void
    LANGUAGE sql
    AS $$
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
    WHERE d.id = doc
$$;

SELECT gedeon_search_refresh(id) FROM documents;

CREATE INDEX documents_search_idx ON documents USING gin (search_vector);
CREATE INDEX documents_search_trgm_idx ON documents USING gin (search_text gin_trgm_ops);

CREATE TABLE saved_searches (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    -- Paramètres de la liste des documents, au format d'une chaîne de requête.
    query      text NOT NULL CHECK (length(query) <= 2000),
    pinned     boolean NOT NULL DEFAULT false,
    position   integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX saved_searches_name_idx ON saved_searches (user_id, lower(name));
