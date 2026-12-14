-- Relecture : nombre d'essais du worker (une relecture en échec passager répété
-- passe à « failed » au lieu de rester « queued » pour toujours), et une seule
-- relecture en file par document (deux demandes simultanées ne passent plus).
ALTER TABLE ai_rereads ADD COLUMN tries smallint NOT NULL DEFAULT 0;

UPDATE ai_rereads r SET status = 'failed', error = 'relecture en double', finished_at = now()
WHERE status = 'queued'
  AND EXISTS (SELECT 1 FROM ai_rereads o WHERE o.document_id = r.document_id
              AND o.status = 'queued' AND o.created_at < r.created_at);

CREATE UNIQUE INDEX ai_rereads_one_queued_idx ON ai_rereads (document_id) WHERE status = 'queued';
