-- Documents, fichiers, catalogue de classement, dossiers et liens (jalon M2).

-- --- Catalogue -----------------------------------------------------------------

CREATE TABLE categories (
    id         uuid PRIMARY KEY,
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX categories_name_idx ON categories (lower(name));

CREATE TYPE field_kind AS ENUM ('text', 'number', 'monetary', 'date', 'select', 'boolean');

CREATE TABLE custom_fields (
    id         uuid PRIMARY KEY,
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    kind       field_kind NOT NULL,
    -- Liste de choix (`select`) : {"choices": ["…"]} ; montant : {"currency": "CHF"}.
    options    jsonb NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX custom_fields_name_idx ON custom_fields (lower(name));

-- Champs proposés pour une catégorie.
CREATE TABLE category_fields (
    category_id uuid NOT NULL REFERENCES categories (id) ON DELETE CASCADE,
    field_id    uuid NOT NULL REFERENCES custom_fields (id) ON DELETE CASCADE,
    required    boolean NOT NULL DEFAULT false,
    position    integer NOT NULL DEFAULT 0,
    PRIMARY KEY (category_id, field_id)
);

CREATE TABLE correspondents (
    id         uuid PRIMARY KEY,
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    notes      text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX correspondents_name_idx ON correspondents (lower(name));

-- Variantes d'un même correspondant (« Commune de X » / « Municipalité de X »…).
CREATE TABLE correspondent_aliases (
    id                uuid PRIMARY KEY,
    correspondent_id  uuid NOT NULL REFERENCES correspondents (id) ON DELETE CASCADE,
    alias             text NOT NULL CHECK (length(alias) BETWEEN 1 AND 200)
);
CREATE UNIQUE INDEX correspondent_aliases_alias_idx ON correspondent_aliases (lower(alias));

-- La famille d'une étiquette est la partie précédant « : » (ex. « Impôts:2025 »).
CREATE TABLE tags (
    id         uuid PRIMARY KEY,
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    color      text CHECK (color IS NULL OR color ~ '^#[0-9a-fA-F]{6}$'),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX tags_name_idx ON tags (lower(name));

-- --- Documents -----------------------------------------------------------------

CREATE TYPE document_status AS ENUM ('inbox', 'filed', 'review');

CREATE TABLE documents (
    id               uuid PRIMARY KEY,
    title            text NOT NULL CHECK (length(title) BETWEEN 1 AND 300),
    category_id      uuid REFERENCES categories (id) ON DELETE SET NULL,
    correspondent_id uuid REFERENCES correspondents (id) ON DELETE SET NULL,
    document_date    date,
    notes            text NOT NULL DEFAULT '',
    status           document_status NOT NULL DEFAULT 'inbox',
    -- Texte extrait (OCR, jalon M3).
    content          text NOT NULL DEFAULT '',
    -- Dossier relatif à storage.data_dir/documents (ex. « 2026/12/<id> »).
    storage_path     text NOT NULL,
    -- Provenance : upload, watch_folder, email, migration…
    source           text NOT NULL DEFAULT 'upload',
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    -- Corbeille : document supprimé, purgé après le délai configuré.
    deleted_at       timestamptz
);
CREATE INDEX documents_status_idx ON documents (status) WHERE deleted_at IS NULL;
CREATE INDEX documents_date_idx ON documents (document_date DESC);
CREATE INDEX documents_created_idx ON documents (created_at DESC);
CREATE INDEX documents_category_idx ON documents (category_id);
CREATE INDEX documents_correspondent_idx ON documents (correspondent_id);
CREATE INDEX documents_deleted_idx ON documents (deleted_at) WHERE deleted_at IS NOT NULL;

CREATE TABLE document_files (
    id            uuid PRIMARY KEY,
    document_id   uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    position      integer NOT NULL,
    original_name text NOT NULL,
    -- Nom du fichier dans le dossier du document.
    stored_name   text NOT NULL,
    mime_type     text NOT NULL,
    size          bigint NOT NULL,
    sha256        bytea NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (document_id, stored_name)
);
CREATE INDEX document_files_document_idx ON document_files (document_id, position);
CREATE INDEX document_files_sha256_idx ON document_files (sha256);

CREATE TABLE document_field_values (
    document_id uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    field_id    uuid NOT NULL REFERENCES custom_fields (id) ON DELETE CASCADE,
    value       jsonb NOT NULL,
    PRIMARY KEY (document_id, field_id)
);

CREATE TABLE document_tags (
    document_id uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    tag_id      uuid NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (document_id, tag_id)
);
CREATE INDEX document_tags_tag_idx ON document_tags (tag_id);

-- Lien libre entre deux documents, stocké une seule fois (a < b).
CREATE TABLE document_links (
    a_id       uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    b_id       uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    note       text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (a_id, b_id),
    CHECK (a_id < b_id)
);
CREATE INDEX document_links_b_idx ON document_links (b_id);

-- --- Dossiers ------------------------------------------------------------------

CREATE TABLE folders (
    id          uuid PRIMARY KEY,
    title       text NOT NULL CHECK (length(title) BETWEEN 1 AND 300),
    folder_date date,
    notes       text NOT NULL DEFAULT '',
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE folder_documents (
    folder_id   uuid NOT NULL REFERENCES folders (id) ON DELETE CASCADE,
    document_id uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    position    integer NOT NULL DEFAULT 0,
    PRIMARY KEY (folder_id, document_id)
);
CREATE INDEX folder_documents_document_idx ON folder_documents (document_id);

-- --- Catalogue initial (modifiable dans l'interface) -----------------------------

INSERT INTO categories (id, name) VALUES
    ('00000000-0000-7000-8000-000000000101', 'Facture'),
    ('00000000-0000-7000-8000-000000000102', 'Contrat'),
    ('00000000-0000-7000-8000-000000000103', 'Courrier'),
    ('00000000-0000-7000-8000-000000000104', 'Fiche de salaire'),
    ('00000000-0000-7000-8000-000000000105', 'Attestation'),
    ('00000000-0000-7000-8000-000000000106', 'Relevé'),
    ('00000000-0000-7000-8000-000000000107', 'Ticket de caisse'),
    ('00000000-0000-7000-8000-000000000108', 'Garantie'),
    ('00000000-0000-7000-8000-000000000109', 'Formulaire'),
    ('00000000-0000-7000-8000-000000000110', 'Divers');

INSERT INTO custom_fields (id, name, kind, options) VALUES
    ('00000000-0000-7000-8000-000000000201', 'Montant', 'monetary', '{"currency": "CHF"}'),
    ('00000000-0000-7000-8000-000000000202', 'Numéro de facture', 'text', '{}'),
    ('00000000-0000-7000-8000-000000000203', 'Numéro de contrat', 'text', '{}'),
    ('00000000-0000-7000-8000-000000000204', 'Référence', 'text', '{}'),
    ('00000000-0000-7000-8000-000000000205', 'Échéance', 'date', '{}');

INSERT INTO category_fields (category_id, field_id, position) VALUES
    ('00000000-0000-7000-8000-000000000101', '00000000-0000-7000-8000-000000000201', 0),
    ('00000000-0000-7000-8000-000000000101', '00000000-0000-7000-8000-000000000202', 1),
    ('00000000-0000-7000-8000-000000000101', '00000000-0000-7000-8000-000000000204', 2),
    ('00000000-0000-7000-8000-000000000101', '00000000-0000-7000-8000-000000000205', 3),
    ('00000000-0000-7000-8000-000000000102', '00000000-0000-7000-8000-000000000203', 0),
    ('00000000-0000-7000-8000-000000000102', '00000000-0000-7000-8000-000000000205', 1),
    ('00000000-0000-7000-8000-000000000107', '00000000-0000-7000-8000-000000000201', 0),
    ('00000000-0000-7000-8000-000000000108', '00000000-0000-7000-8000-000000000205', 0);
