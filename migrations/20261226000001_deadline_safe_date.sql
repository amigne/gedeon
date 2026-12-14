-- Échéances : une valeur de champ date de la bonne forme mais impossible
-- (2026-02-30, année 0000, importée par une reconstruction par exemple) faisait
-- échouer toute la vue, donc l'accueil et les rappels de tous les comptes. Elle
-- est désormais ignorée.
CREATE FUNCTION gedeon_safe_date(t text) RETURNS date
LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE AS $$
BEGIN
    IF t !~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' THEN
        RETURN NULL;
    END IF;
    RETURN t::date;
EXCEPTION WHEN others THEN
    RETURN NULL;
END;
$$;

CREATE OR REPLACE VIEW deadline_items AS
SELECT d.id AS document_id, d.title, d.category_id, f.id AS field_id, f.name AS field_name,
       x.due_date,
       a.done_at,
       a.postponed_to,
       coalesce(a.postponed_to, x.due_date) AS effective_date,
       coalesce(cf.remind_days, CASE WHEN f.options->>'remind_days' ~ '^[0-9]{1,3}$'
                                     THEN (f.options->>'remind_days')::integer END, 7) AS remind_days
FROM document_field_values v
JOIN custom_fields f ON f.id = v.field_id AND f.kind = 'date' AND f.options->>'deadline' = 'true'
JOIN documents d ON d.id = v.document_id AND d.deleted_at IS NULL
CROSS JOIN LATERAL (SELECT gedeon_safe_date(v.value #>> '{}') AS due_date) x
LEFT JOIN deadline_actions a ON a.document_id = v.document_id AND a.field_id = v.field_id
                             AND a.due_date = x.due_date
LEFT JOIN category_fields cf ON cf.category_id = d.category_id AND cf.field_id = f.id
WHERE x.due_date IS NOT NULL;
