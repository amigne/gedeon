-- Boîte IMAP : serveur de confiance pour l'authentification de l'expéditeur (#25).
-- Identifiant (authserv-id, RFC 8601) écrit par le serveur de réception au début de
-- l'en-tête Authentication-Results, par ex. mx.example.ch. Vide : seul l'en-tête le
-- plus haut du message est pris en compte.
--
-- Retour en arrière, si besoin :
--   ALTER TABLE sources DROP COLUMN trusted_authserv_id;
--   DELETE FROM _sqlx_migrations WHERE version = 20261231000001;
ALTER TABLE sources
    ADD COLUMN trusted_authserv_id text
        CHECK (trusted_authserv_id IS NULL
               OR (kind = 'imap' AND length(trusted_authserv_id) BETWEEN 1 AND 253));
