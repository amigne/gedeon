-- Boîtes IMAP : exiger un expéditeur authentifié par le serveur de réception (issue #61).
-- Réglage par source, modifiable par un administrateur dans l'interface ; activé par
-- défaut, y compris pour les boîtes existantes. Sans objet pour un dossier surveillé.
--
-- Retour en arrière, si besoin :
--   ALTER TABLE sources DROP COLUMN require_authenticated_sender;
--   DELETE FROM _sqlx_migrations WHERE version = 20270101000002;
ALTER TABLE sources
    ADD COLUMN require_authenticated_sender boolean NOT NULL DEFAULT true;
