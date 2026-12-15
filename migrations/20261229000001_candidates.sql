-- F-64 : valeurs candidates, valeur retenue et états (socle, issue #8).
--
-- Chaque champ d'un document reçoit des valeurs candidates (source, méthode,
-- confiance) ; la valeur retenue est écrite dans les colonnes du document
-- (category_id, correspondent_id, document_date, document_field_values,
-- document_tags), si bien que la recherche, les filtres et les échéances ne
-- changent pas. Un état calculé remplace « à classer », « à vérifier » et « classé ».
--
-- Migration sans retour automatique (sqlx n'applique pas de migration inverse) :
-- revenir en arrière suppose de restaurer la sauvegarde faite avant la mise à jour
-- (voir docs/exploitation.md, « Valeurs candidates et auto-confirmation »).
-- Ni appel à l'IA ni auto-confirmation ici : les états sont seulement convertis.

-- --- Réglages du classement (ligne unique) --------------------------------------

CREATE TABLE classification_settings (
    id                   boolean PRIMARY KEY DEFAULT true CHECK (id),
    -- Auto-confirmation activée par défaut ; désactivée, aucun document ne dépasse
    -- l'état « non confirmé ».
    auto_confirm         boolean NOT NULL DEFAULT true,
    auto_confirm_changed_at timestamptz,
    -- Seuil du meilleur candidat et avance minimale sur le deuxième, en points.
    threshold            smallint NOT NULL DEFAULT 85 CHECK (threshold BETWEEN 50 AND 100),
    gap                  smallint NOT NULL DEFAULT 30 CHECK (gap BETWEEN 0 AND 100),
    updated_at           timestamptz
);
INSERT INTO classification_settings DEFAULT VALUES;

-- --- Valeurs candidates -----------------------------------------------------------

CREATE TYPE candidate_source AS ENUM ('human', 'import', 'gedeon', 'ai');

-- Un candidat propose une valeur pour un champ :
--   category       category_id (NULL : « aucune catégorie », affirmé par la source)
--   correspondent  correspondent_id, ou new_correspondent {"name", "aliases"} pour un
--                  correspondant absent du catalogue ; les deux NULL : « aucun »
--   date           date_value (NULL : « aucune date »)
--   tag            tag_id, value = true (présente) ou false (retirée par un humain)
--   custom         field_id, value (JSON NULL ou absent : « aucune valeur »)
-- Les candidats ne sont jamais supprimés par Gedeon : ils deviennent caducs
-- (stale_at) à la confirmation ou quand leur source les remplace. Ils disparaissent
-- avec le document, ou avec la valeur du catalogue qu'ils désignent.
CREATE TABLE document_candidates (
    id                uuid PRIMARY KEY,
    document_id       uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    field             text NOT NULL
                      CHECK (field IN ('category', 'correspondent', 'date', 'tag', 'custom')),
    category_id       uuid REFERENCES categories (id) ON DELETE CASCADE,
    correspondent_id  uuid REFERENCES correspondents (id) ON DELETE CASCADE,
    new_correspondent jsonb,
    date_value        date,
    tag_id            uuid REFERENCES tags (id) ON DELETE CASCADE,
    field_id          uuid REFERENCES custom_fields (id) ON DELETE CASCADE,
    value             jsonb,
    source            candidate_source NOT NULL,
    -- Méthode ou niveau (rule, qr, name, date, similar, habit, arrival, migration,
    -- confirm, high, medium, low…) et motif lisible (« règle « Électricité » »).
    method            text NOT NULL DEFAULT '',
    reason            text NOT NULL DEFAULT '',
    confidence        real NOT NULL CHECK (confidence BETWEEN 0 AND 1),
    user_id           uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    stale_at          timestamptz,
    CHECK (field <> 'tag' OR tag_id IS NOT NULL),
    CHECK (field <> 'custom' OR field_id IS NOT NULL)
);
CREATE INDEX document_candidates_active_idx ON document_candidates (document_id)
    WHERE stale_at IS NULL;
CREATE INDEX document_candidates_document_idx ON document_candidates (document_id, created_at);
CREATE INDEX document_candidates_correspondent_idx ON document_candidates (correspondent_id)
    WHERE correspondent_id IS NOT NULL;
CREATE INDEX document_candidates_tag_idx ON document_candidates (tag_id)
    WHERE tag_id IS NOT NULL;

-- --- États -----------------------------------------------------------------------

ALTER TYPE document_status RENAME TO document_status_v1;
CREATE TYPE document_status AS ENUM ('unconfirmed', 'auto', 'sample', 'confirmed');
ALTER TABLE documents ALTER COLUMN status DROP DEFAULT;
ALTER TABLE documents ALTER COLUMN status TYPE document_status USING (
    CASE status::text WHEN 'filed' THEN 'confirmed' ELSE 'unconfirmed' END
)::document_status;
ALTER TABLE documents ALTER COLUMN status SET DEFAULT 'unconfirmed';
DROP TYPE document_status_v1;

ALTER TABLE documents
    -- Confirmation humaine : date et auteur (nom gardé si le compte disparaît).
    ADD COLUMN confirmed_at      timestamptz,
    ADD COLUMN confirmed_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN confirmed_by_name text,
    -- « Renvoyer à classer » : le document reste non confirmé jusqu'à la prochaine
    -- validation humaine, même si ses candidats suffiraient à l'auto-confirmer.
    ADD COLUMN returned          boolean NOT NULL DEFAULT false,
    -- Découpage proposé par l'IA (pages après lesquelles couper).
    ADD COLUMN ai_split_after    integer[] NOT NULL DEFAULT '{}';

UPDATE documents SET confirmed_at = updated_at WHERE status = 'confirmed';

-- --- Candidats reconstitués --------------------------------------------------------

-- Valeurs actuelles. Document confirmé : valeurs humaines (finales). Document non
-- confirmé : valeurs importées (migration Mayan, identifiant d'origine connu) ou,
-- sinon, saisies dans Gedeon (humaines) ; sans elles, le premier recalcul viderait
-- le document.
CREATE TEMPORARY TABLE adopt ON COMMIT DROP AS
SELECT d.id,
       CASE WHEN d.status = 'unconfirmed'
                 AND EXISTS (SELECT 1 FROM document_external_refs r WHERE r.document_id = d.id)
            THEN 'import' ELSE 'human' END::candidate_source AS source,
       CASE WHEN d.status = 'unconfirmed'
                 AND EXISTS (SELECT 1 FROM document_external_refs r WHERE r.document_id = d.id)
            THEN 0.75 ELSE 1 END::real AS confidence
FROM documents d;

INSERT INTO document_candidates (id, document_id, field, category_id, source, method, confidence, created_at)
SELECT uuidv7(), d.id, 'category', d.category_id, a.source, 'migration', a.confidence, d.updated_at
FROM documents d JOIN adopt a ON a.id = d.id WHERE d.category_id IS NOT NULL;

INSERT INTO document_candidates (id, document_id, field, correspondent_id, source, method, confidence, created_at)
SELECT uuidv7(), d.id, 'correspondent', d.correspondent_id, a.source, 'migration', a.confidence, d.updated_at
FROM documents d JOIN adopt a ON a.id = d.id WHERE d.correspondent_id IS NOT NULL;

INSERT INTO document_candidates (id, document_id, field, date_value, source, method, confidence, created_at)
SELECT uuidv7(), d.id, 'date', d.document_date, a.source, 'migration', a.confidence, d.updated_at
FROM documents d JOIN adopt a ON a.id = d.id WHERE d.document_date IS NOT NULL;

INSERT INTO document_candidates (id, document_id, field, tag_id, value, source, method, confidence, created_at)
SELECT uuidv7(), d.id, 'tag', dt.tag_id, 'true', a.source, 'migration', a.confidence, d.updated_at
FROM documents d JOIN adopt a ON a.id = d.id JOIN document_tags dt ON dt.document_id = d.id;

INSERT INTO document_candidates (id, document_id, field, field_id, value, source, method, confidence, created_at)
SELECT uuidv7(), d.id, 'custom', v.field_id, v.value, a.source, 'migration', a.confidence, d.updated_at
FROM documents d JOIN adopt a ON a.id = d.id JOIN document_field_values v ON v.document_id = d.id;

-- Suggestions de Gedeon (documents non confirmés), hors apports de l'IA (repris
-- ci-dessous depuis la proposition elle-même) : 50 %.
CREATE FUNCTION pg_temp.gedeon_method(reason text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE
        WHEN reason LIKE 'règle%' THEN 'rule'
        WHEN reason LIKE 'créancier%' THEN 'qr'
        WHEN reason LIKE 'nom trouvé%' THEN 'name'
        WHEN reason LIKE 'date trouvée%' THEN 'date'
        WHEN reason LIKE '%documents semblables%' THEN 'similar'
        WHEN reason LIKE '%documents classés%' THEN 'habit'
        WHEN reason = 'QR-facture' THEN 'qr'
        ELSE 'gedeon' END
$$;

CREATE TEMPORARY TABLE sugg ON COMMIT DROP AS
SELECT d.id, d.suggestions AS s, d.created_at
FROM documents d
WHERE d.status = 'unconfirmed' AND d.suggestions IS NOT NULL AND d.suggestions <> '{}'::jsonb;

INSERT INTO document_candidates (id, document_id, field, category_id, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'category', c.id, 'gedeon',
       pg_temp.gedeon_method(coalesce(x.s->'reasons'->>'category_id', '')),
       coalesce(x.s->'reasons'->>'category_id', ''), 0.5, x.created_at
FROM sugg x JOIN categories c ON c.id::text = x.s->>'category_id'
WHERE coalesce(x.s->'reasons'->>'category_id', '') <> 'proposition de l''IA';

INSERT INTO document_candidates (id, document_id, field, correspondent_id, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'correspondent', c.id, 'gedeon',
       pg_temp.gedeon_method(coalesce(x.s->'reasons'->>'correspondent_id', '')),
       coalesce(x.s->'reasons'->>'correspondent_id', ''), 0.5, x.created_at
FROM sugg x JOIN correspondents c ON c.id::text = x.s->>'correspondent_id'
WHERE coalesce(x.s->'reasons'->>'correspondent_id', '') <> 'proposition de l''IA';

INSERT INTO document_candidates (id, document_id, field, date_value, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'date', (x.s->>'document_date')::date, 'gedeon',
       pg_temp.gedeon_method(coalesce(x.s->'reasons'->>'document_date', '')),
       coalesce(x.s->'reasons'->>'document_date', ''), 0.5, x.created_at
FROM sugg x
WHERE x.s->>'document_date' ~ '^\d{4}-\d{2}-\d{2}$'
  AND coalesce(x.s->'reasons'->>'document_date', '') <> 'proposition de l''IA';

INSERT INTO document_candidates (id, document_id, field, tag_id, value, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'tag', t.id, 'true', 'gedeon',
       pg_temp.gedeon_method(coalesce(x.s->'reasons'->>'tag_ids', '')),
       coalesce(x.s->'reasons'->>'tag_ids', ''), 0.5, x.created_at
FROM sugg x
CROSS JOIN LATERAL jsonb_array_elements_text(
    CASE WHEN jsonb_typeof(x.s->'tag_ids') = 'array' THEN x.s->'tag_ids' ELSE '[]' END) e(tag)
JOIN tags t ON t.id::text = e.tag
WHERE coalesce(x.s->'reasons'->>'tag_ids', '') <> 'proposition de l''IA';

-- Montant de la QR-facture : candidat pour chaque champ « montant » du catalogue
-- (seuls ceux de la catégorie retenue sont écrits sur le document).
INSERT INTO document_candidates (id, document_id, field, field_id, value, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'custom', f.id, to_jsonb(x.s->>'amount'), 'gedeon', 'qr', 'QR-facture', 0.5, x.created_at
FROM sugg x JOIN custom_fields f ON f.kind = 'monetary'
WHERE x.s->>'amount' ~ '^-?\d+(\.\d{1,2})?$';

-- Écarts à vérifier (migration) : valeurs proposées, comme candidats importés.
INSERT INTO document_candidates (id, document_id, field, category_id, source, method, reason, confidence, created_at)
SELECT uuidv7(), d.id, 'category', c.id, 'import', 'migration', coalesce(n->>'message', ''), 0.75, d.created_at
FROM documents d CROSS JOIN LATERAL jsonb_array_elements(
    CASE WHEN jsonb_typeof(d.review_notes) = 'array' THEN d.review_notes ELSE '[]' END) n
JOIN categories c ON c.id::text = n->>'proposed'
WHERE d.status = 'unconfirmed'
  AND n->>'field' = 'category_id';

INSERT INTO document_candidates (id, document_id, field, correspondent_id, source, method, reason, confidence, created_at)
SELECT uuidv7(), d.id, 'correspondent', c.id, 'import', 'migration', coalesce(n->>'message', ''), 0.75, d.created_at
FROM documents d CROSS JOIN LATERAL jsonb_array_elements(
    CASE WHEN jsonb_typeof(d.review_notes) = 'array' THEN d.review_notes ELSE '[]' END) n
JOIN correspondents c ON c.id::text = n->>'proposed'
WHERE d.status = 'unconfirmed'
  AND n->>'field' = 'correspondent_id';

INSERT INTO document_candidates (id, document_id, field, date_value, source, method, reason, confidence, created_at)
SELECT uuidv7(), d.id, 'date', (n->>'proposed')::date, 'import', 'migration', coalesce(n->>'message', ''), 0.75, d.created_at
FROM documents d CROSS JOIN LATERAL jsonb_array_elements(
    CASE WHEN jsonb_typeof(d.review_notes) = 'array' THEN d.review_notes ELSE '[]' END) n
WHERE d.status = 'unconfirmed'
  AND n->>'field' = 'document_date' AND n->>'proposed' ~ '^\d{4}-\d{2}-\d{2}$';

-- Proposition de l'IA existante : candidats « ai » au niveau « moyen » (50 %).
CREATE TEMPORARY TABLE prop ON COMMIT DROP AS
SELECT d.id, d.ai_suggestions AS p, coalesce(d.ai_suggested_at, d.created_at) AS at
FROM documents d
WHERE d.status = 'unconfirmed' AND jsonb_typeof(d.ai_suggestions) = 'object';

INSERT INTO document_candidates (id, document_id, field, category_id, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'category', c.id, 'ai', 'medium', 'proposition de l''IA', 0.5, x.at
FROM prop x JOIN categories c ON c.id::text = x.p->>'category_id';

INSERT INTO document_candidates (id, document_id, field, correspondent_id, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'correspondent', c.id, 'ai', 'medium', 'proposition de l''IA', 0.5, x.at
FROM prop x JOIN correspondents c ON c.id::text = x.p->>'correspondent_id';

INSERT INTO document_candidates (id, document_id, field, new_correspondent, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'correspondent', x.p->'new_correspondent', 'ai', 'medium', 'proposition de l''IA', 0.5, x.at
FROM prop x
WHERE x.p->>'correspondent_id' IS NULL AND jsonb_typeof(x.p->'new_correspondent') = 'object'
  AND coalesce(x.p->'new_correspondent'->>'name', '') <> '';

INSERT INTO document_candidates (id, document_id, field, date_value, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'date', (x.p->>'document_date')::date, 'ai', 'medium', 'proposition de l''IA', 0.5, x.at
FROM prop x WHERE x.p->>'document_date' ~ '^\d{4}-\d{2}-\d{2}$';

INSERT INTO document_candidates (id, document_id, field, tag_id, value, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'tag', t.id, 'true', 'ai', 'medium', 'proposition de l''IA', 0.5, x.at
FROM prop x
CROSS JOIN LATERAL jsonb_array_elements_text(
    CASE WHEN jsonb_typeof(x.p->'tag_ids') = 'array' THEN x.p->'tag_ids' ELSE '[]' END) e(tag)
JOIN tags t ON t.id::text = e.tag;

INSERT INTO document_candidates (id, document_id, field, field_id, value, source, method, reason, confidence, created_at)
SELECT uuidv7(), x.id, 'custom', f.id, e.value, 'ai', 'medium', 'proposition de l''IA', 0.5, x.at
FROM prop x
CROSS JOIN LATERAL jsonb_each(
    CASE WHEN jsonb_typeof(x.p->'fields') = 'object' THEN x.p->'fields' ELSE '{}' END) e
JOIN custom_fields f ON f.id::text = e.key
WHERE e.value <> 'null'::jsonb;

UPDATE documents d SET ai_split_after = ARRAY(
    SELECT CASE WHEN (v #>> '{}') ~ '^\d{1,5}$' THEN (v #>> '{}')::integer END
    FROM jsonb_array_elements(d.ai_suggestions->'split_after') v
    WHERE (v #>> '{}') ~ '^\d{1,5}$')
WHERE d.status = 'unconfirmed' AND jsonb_typeof(d.ai_suggestions->'split_after') = 'array';

-- Remarques des écarts sans valeur proposée (date aberrante, valeur refusée…) :
-- gardées dans les notes du document, l'écran des écarts disparaissant.
UPDATE documents d SET notes = concat_ws(E'\n\n', nullif(btrim(d.notes), ''),
    'Migration : ' || (
        SELECT string_agg(n->>'message', ' ; ') FROM jsonb_array_elements(
        CASE WHEN jsonb_typeof(d.review_notes) = 'array' THEN d.review_notes ELSE '[]' END) n
        WHERE coalesce(n->>'field', '') NOT IN ('category_id', 'correspondent_id', 'document_date')
          AND coalesce(n->>'message', '') <> ''))
WHERE jsonb_typeof(d.review_notes) = 'array' AND EXISTS (
    SELECT 1 FROM jsonb_array_elements(
        CASE WHEN jsonb_typeof(d.review_notes) = 'array' THEN d.review_notes ELSE '[]' END) n
    WHERE coalesce(n->>'field', '') NOT IN ('category_id', 'correspondent_id', 'document_date')
      AND coalesce(n->>'message', '') <> '');

-- Anciennes colonnes, remplacées par les candidats.
ALTER TABLE documents
    DROP COLUMN suggestions,
    DROP COLUMN review_notes,
    DROP COLUMN ai_suggestions;

-- Recherches enregistrées : anciens états dans la chaîne de requête.
UPDATE saved_searches SET query = regexp_replace(
    regexp_replace(query, '(^|&)status=filed(&|$)', '\1status=confirmed\2', 'g'),
    '(^|&)status=(inbox|review)(&|$)', '\1status=unconfirmed\3', 'g')
WHERE query ~ '(^|&)status=(filed|inbox|review)(&|$)';
