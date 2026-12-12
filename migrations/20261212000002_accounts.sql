-- Comptes, sessions et journal d'activité (jalon M1).

CREATE TYPE user_role AS ENUM ('admin', 'editor', 'reader');

CREATE TABLE users (
    id                  uuid PRIMARY KEY,
    -- Identifiant de connexion, toujours stocké en minuscules.
    username            text NOT NULL UNIQUE CHECK (username = lower(username) AND username ~ '^[a-z0-9._-]{2,64}$'),
    display_name        text NOT NULL CHECK (length(display_name) BETWEEN 1 AND 128),
    email               text CHECK (email IS NULL OR length(email) <= 254),
    role                user_role NOT NULL,
    password_hash       text NOT NULL,
    -- Secret TOTP chiffré (ChaCha20-Poly1305 avec la clé maîtresse). NULL : 2FA inactive.
    totp_secret         bytea,
    -- Secret en cours d'activation, confirmé par un premier code valide.
    totp_pending        bytea,
    -- Dernier pas de temps TOTP accepté : empêche la réutilisation d'un code.
    totp_last_step      bigint,
    disabled            boolean NOT NULL DEFAULT false,
    failed_logins       integer NOT NULL DEFAULT 0,
    locked_until        timestamptz,
    password_changed_at timestamptz NOT NULL DEFAULT now(),
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE sessions (
    id           uuid PRIMARY KEY,
    -- Empreinte SHA-256 du jeton envoyé au navigateur ; le jeton lui-même n'est jamais stocké.
    token_hash   bytea NOT NULL UNIQUE,
    user_id      uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    csrf_token   text NOT NULL,
    ip           inet,
    user_agent   text,
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    expires_at   timestamptz NOT NULL
);

CREATE INDEX sessions_user_idx ON sessions (user_id);
CREATE INDEX sessions_expires_idx ON sessions (expires_at);

CREATE TABLE audit_log (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at         timestamptz NOT NULL DEFAULT now(),
    -- Conservé même si le compte est supprimé.
    user_id    uuid REFERENCES users (id) ON DELETE SET NULL,
    username   text,
    action     text NOT NULL,
    target     text,
    ip         inet,
    details    jsonb NOT NULL DEFAULT '{}'
);

CREATE INDEX audit_log_at_idx ON audit_log (at DESC);
