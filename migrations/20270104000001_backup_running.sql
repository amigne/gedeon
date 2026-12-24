-- Sauvegarde interrompue par un arrêt brutal, ou jamais réussie : signalées (issue #171).
-- running_since : tentative en cours, vidée à sa fin (réussite ou échec).
-- first_run_at : première tentative ; sans réussite depuis, l'alerte de retard part de là.
ALTER TABLE backup_state
    ADD COLUMN running_since timestamptz,
    ADD COLUMN first_run_at  timestamptz;
UPDATE backup_state SET first_run_at = last_run_at;
