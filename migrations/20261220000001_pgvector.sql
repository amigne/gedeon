-- Extension pgvector (jalon V2.0), pour la recherche par le sens (V2.3).
--
-- Elle n'existe que dans l'image pgvector/pgvector:pg18-* : avec l'ancienne image
-- postgres:18-alpine, cette migration échoue (« extension "vector" is not available ») et
-- Gedeon ne démarre pas, sans rien avoir modifié. Voir docs/exploitation.md, « Mise à jour
-- depuis la 0.0.1 ».
--
-- L'extension n'est pas « trusted » : il faut être superutilisateur. C'est le cas du
-- compte créé par POSTGRES_USER dans l'image officielle.
CREATE EXTENSION IF NOT EXISTS vector;
