-- Connexion (revue de sécurité, issues #60 et #69).
--
-- 1. Hors appareil connu, les échecs de connexion sont comptés par couple (compte,
--    adresse ; préfixe /64 en IPv6) et non plus pour tout le compte : des essais faux
--    venus d'une adresse ne verrouillent le compte que pour cette adresse. Les
--    colonnes `failed_logins` et `locked_until` de `users` ne servent plus qu'à
--    l'affichage (dernier verrou posé).
-- 2. Une session est fermée après 5 mots de passe actuels faux (changement de mot de
--    passe, double authentification) : `password_failures`.
--
-- Retour en arrière, si besoin :
--   DROP TABLE login_failures;
--   ALTER TABLE sessions DROP COLUMN password_failures;
--   DELETE FROM _sqlx_migrations WHERE version = 20270101000002;
CREATE TABLE login_failures (
    user_id        uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Adresse IPv4, préfixe /64 IPv6, ou « - » (adresse inconnue).
    source         text NOT NULL CHECK (length(source) BETWEEN 1 AND 64),
    failed_logins  integer NOT NULL DEFAULT 0,
    last_failed_at timestamptz NOT NULL DEFAULT now(),
    locked_until   timestamptz,
    PRIMARY KEY (user_id, source)
);

ALTER TABLE sessions
    ADD COLUMN password_failures integer NOT NULL DEFAULT 0;

-- Les verrous de compte posés avant la mise à jour ne portaient sur aucune adresse :
-- ils sont levés.
UPDATE users SET failed_logins = 0, locked_until = NULL, last_failed_login_at = NULL
 WHERE failed_logins <> 0 OR locked_until IS NOT NULL;
