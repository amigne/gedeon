-- M9 : identifiants d'origine des documents importés (migration Mayan…).
-- La référence survit à la purge du document (document_id NULL) : une nouvelle
-- exécution de la migration ne réimporte pas un document supprimé volontairement.
CREATE TABLE document_external_refs (
    system      text NOT NULL CHECK (length(system) BETWEEN 1 AND 50),
    external_id text NOT NULL CHECK (length(external_id) BETWEEN 1 AND 200),
    document_id uuid REFERENCES documents (id) ON DELETE SET NULL,
    imported_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (system, external_id)
);
CREATE INDEX document_external_refs_document_idx ON document_external_refs (document_id);
