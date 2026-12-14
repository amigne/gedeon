-- Envois (issue #4) : documents reçus ou expédiés ensemble (morceaux d'un scan
-- découpé, pièces jointes d'un même courriel…). Distinct du dossier : un document
-- d'un envoi peut être classé dans n'importe quel dossier, ou dans aucun. Un envoi
-- n'a pas de métadonnées propres ; il réunit au moins deux documents.
CREATE TABLE shipments (
    id         uuid PRIMARY KEY,
    created_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE documents
    ADD COLUMN shipment_id uuid REFERENCES shipments (id) ON DELETE SET NULL;
CREATE INDEX documents_shipment_idx ON documents (shipment_id) WHERE shipment_id IS NOT NULL;

-- Dossiers créés par le découpage d'un scan : convertis en envois. Critères : au
-- moins deux documents, tous issus d'un découpage, sans notes, et dossier absent des
-- recherches enregistrées. Les autres dossiers restent tels quels.
CREATE TEMPORARY TABLE split_folders ON COMMIT DROP AS
SELECT f.id AS folder_id, gen_random_uuid() AS shipment_id, f.created_at
FROM folders f
WHERE f.notes = ''
  AND (SELECT count(*) FROM folder_documents fd WHERE fd.folder_id = f.id) >= 2
  AND NOT EXISTS (
      SELECT 1 FROM folder_documents fd JOIN documents d ON d.id = fd.document_id
      WHERE fd.folder_id = f.id AND d.source <> 'split')
  AND NOT EXISTS (
      SELECT 1 FROM saved_searches s WHERE s.query LIKE '%' || f.id::text || '%');

INSERT INTO shipments (id, created_at) SELECT shipment_id, created_at FROM split_folders;

-- Un document dans deux dossiers convertis rejoint le premier envoi.
UPDATE documents d SET shipment_id = x.shipment_id
FROM (
    SELECT DISTINCT ON (fd.document_id) fd.document_id, sf.shipment_id
    FROM folder_documents fd JOIN split_folders sf ON sf.folder_id = fd.folder_id
    ORDER BY fd.document_id, sf.created_at
) x
WHERE d.id = x.document_id;

DELETE FROM shipments s WHERE NOT EXISTS (SELECT 1 FROM documents d WHERE d.shipment_id = s.id);

-- Le metadata.json des documents convertis est réécrit par le worker.
INSERT INTO jobs (kind, document_id, priority)
SELECT 'sync_metadata', fd.document_id, 100
FROM folder_documents fd JOIN split_folders sf ON sf.folder_id = fd.folder_id
GROUP BY fd.document_id;

DELETE FROM folders WHERE id IN (SELECT folder_id FROM split_folders);
