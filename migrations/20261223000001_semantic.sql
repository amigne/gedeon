-- V2.3 : recherche par le sens (F-34, F-61).
--
-- Le worker découpe le titre et le texte de chaque document en morceaux, et calcule
-- un vecteur par morceau avec le modèle local (voyage-4-nano, 512 dimensions). Les
-- vecteurs sont stockés en demi-précision (halfvec : 1 Ko par morceau).

-- Empreinte du texte vectorisé (titre et contenu) : un document dont l'empreinte ne
-- correspond plus à celle de ses vecteurs est recalculé (OCR, titre ou relecture).
ALTER TABLE documents ADD COLUMN embed_sha bytea;

CREATE FUNCTION gedeon_embed_sha() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    NEW.embed_sha := sha256(convert_to(NEW.title || E'\n\n' || coalesce(NEW.content, ''), 'UTF8'));
    RETURN NEW;
END
$$;

CREATE TRIGGER documents_embed_sha
    BEFORE INSERT OR UPDATE OF title, content ON documents
    FOR EACH ROW EXECUTE FUNCTION gedeon_embed_sha();

UPDATE documents SET embed_sha = sha256(convert_to(title || E'\n\n' || coalesce(content, ''), 'UTF8'));

-- État de la vectorisation de chaque document.
CREATE TABLE embedding_state (
    document_id uuid PRIMARY KEY REFERENCES documents (id) ON DELETE CASCADE,
    -- Modèle et variante (un changement relance la vectorisation de tout le fonds).
    model       text NOT NULL,
    input_sha   bytea NOT NULL,
    -- Morceaux calculés sur le total : un document long est traité en plusieurs fois.
    done        integer NOT NULL CHECK (done >= 0),
    total       integer NOT NULL CHECK (total >= 0),
    -- Échec : le document est réessayé le lendemain, ou dès que son texte change.
    error       text,
    failed_at   timestamptz,
    -- Dernier calcul des suggestions par documents semblables (document non classé).
    neighbors_at timestamptz,
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE document_chunks (
    document_id uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    chunk       integer NOT NULL CHECK (chunk >= 0),
    embedding   halfvec(512) NOT NULL,
    PRIMARY KEY (document_id, chunk)
);

-- Recherche : morceaux les plus proches de la question (distance cosinus).
CREATE INDEX document_chunks_hnsw_idx ON document_chunks
    USING hnsw (embedding halfvec_cosine_ops);
-- Documents semblables : début de chaque document (en-tête, expéditeur, objet).
CREATE INDEX document_chunks_head_hnsw_idx ON document_chunks
    USING hnsw (embedding halfvec_cosine_ops) WHERE chunk = 0;

-- État du modèle, tenu par le worker et lu par le serveur web (une seule ligne).
CREATE TABLE semantic_status (
    id         boolean PRIMARY KEY DEFAULT true CHECK (id),
    model      text NOT NULL,
    -- missing : pas encore téléchargé ; downloading ; ready ; error.
    state      text NOT NULL CHECK (state IN ('missing', 'downloading', 'ready', 'error')),
    message    text,
    updated_at timestamptz NOT NULL DEFAULT now()
);
