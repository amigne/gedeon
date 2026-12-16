-- Durcissement de la connexion (revue de sécurité, issues #24 et #31).
--
-- 1. Les échecs de connexion sont oubliés 24 h après le dernier : `last_failed_login_at`.
-- 2. Appareils connus : un navigateur qui s'est déjà connecté avec succès à un compte
--    reçoit un cookie « appareil connu » ; il n'est pas bloqué par le verrouillage du
--    compte (déclenché par des essais venus d'ailleurs), mais a son propre compteur.
--    Seule l'empreinte SHA-256 du jeton est conservée.
-- 3. L'activation de la double authentification en attente expire (10 min) et est
--    abandonnée après 5 codes faux.
--
-- Retour en arrière, si besoin :
--   DROP TABLE known_devices;
--   ALTER TABLE users DROP COLUMN last_failed_login_at, DROP COLUMN totp_pending_at,
--     DROP COLUMN totp_pending_failures;
--   DELETE FROM _sqlx_migrations WHERE version = 20261230000001;
ALTER TABLE users
    ADD COLUMN last_failed_login_at timestamptz,
    ADD COLUMN totp_pending_at timestamptz,
    ADD COLUMN totp_pending_failures integer NOT NULL DEFAULT 0;

CREATE TABLE known_devices (
    token_hash     bytea NOT NULL,
    user_id        uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    failed_logins  integer NOT NULL DEFAULT 0,
    last_failed_at timestamptz,
    locked_until   timestamptz,
    created_at     timestamptz NOT NULL DEFAULT now(),
    last_used_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (token_hash, user_id)
);

CREATE INDEX known_devices_user_idx ON known_devices (user_id);
