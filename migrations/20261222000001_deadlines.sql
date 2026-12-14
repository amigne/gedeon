-- V2.2 : échéances (F-50) et rappels (F-51).

-- Champs de type date marqués « échéance » : options {"deadline": true, "remind_days": N}.
-- Le champ « Échéance » fourni d'origine l'est par défaut (rappel 7 jours avant).
UPDATE custom_fields SET options = options || '{"deadline": true, "remind_days": 7}'
WHERE id = '00000000-0000-7000-8000-000000000205' AND kind = 'date';

-- Délai de rappel propre à une catégorie (ex. 60 jours avant une résiliation de contrat).
ALTER TABLE category_fields ADD COLUMN remind_days integer
    CHECK (remind_days IS NULL OR remind_days BETWEEN 0 AND 365);

-- Suite donnée à une échéance : traitée, ou reportée à une nouvelle date. L'action
-- vaut pour la date `due_date` : si la valeur du champ change, c'est une nouvelle
-- échéance et l'action ne s'applique plus.
CREATE TABLE deadline_actions (
    document_id  uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    field_id     uuid NOT NULL REFERENCES custom_fields (id) ON DELETE CASCADE,
    due_date     date NOT NULL,
    done_at      timestamptz,
    postponed_to date,
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (document_id, field_id),
    CHECK ((done_at IS NULL) <> (postponed_to IS NULL))
);

-- Échéances en cours : documents actifs, champs « échéance » renseignés d'une date.
CREATE VIEW deadline_items AS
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
CROSS JOIN LATERAL (
    SELECT CASE WHEN v.value #>> '{}' ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'
                THEN (v.value #>> '{}')::date END AS due_date
) x
LEFT JOIN deadline_actions a ON a.document_id = v.document_id AND a.field_id = v.field_id
                             AND a.due_date = x.due_date
LEFT JOIN category_fields cf ON cf.category_id = d.category_id AND cf.field_id = f.id
WHERE x.due_date IS NOT NULL;

-- Récapitulatif des échéances par e-mail, au choix de chaque compte.
ALTER TABLE users ADD COLUMN deadline_digest text NOT NULL DEFAULT 'weekly'
    CHECK (deadline_digest IN ('off', 'daily', 'weekly'));
ALTER TABLE users ADD COLUMN deadline_digest_at date;

-- Rappels envoyés : au plus un par échéance (date effective) et par compte.
CREATE TABLE deadline_reminders (
    user_id        uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    document_id    uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    field_id       uuid NOT NULL REFERENCES custom_fields (id) ON DELETE CASCADE,
    effective_date date NOT NULL,
    sent_at        timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, document_id, field_id, effective_date)
);
