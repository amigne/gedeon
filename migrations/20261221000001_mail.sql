-- V2.1 : envoi d'e-mails (SMTP), alertes aux administrateurs.

-- Réglages du serveur d'envoi (une seule ligne). Le mot de passe est chiffré
-- avec la clé maîtresse et n'est jamais renvoyé par l'API.
CREATE TABLE smtp_settings (
    id           boolean PRIMARY KEY DEFAULT true CHECK (id),
    host         text NOT NULL DEFAULT '',
    port         integer NOT NULL DEFAULT 465 CHECK (port BETWEEN 1 AND 65535),
    -- TLS implicite (port 465) ou STARTTLS obligatoire (port 587) ; jamais en clair.
    tls          text NOT NULL DEFAULT 'implicit' CHECK (tls IN ('implicit', 'starttls')),
    from_address text NOT NULL DEFAULT '',
    from_name    text NOT NULL DEFAULT '',
    username     text NOT NULL DEFAULT '',
    secret       bytea,
    -- Taille totale maximale des pièces jointes d'un envoi, avant encodage (+37 % en transit).
    max_total_mb integer NOT NULL DEFAULT 15 CHECK (max_total_mb BETWEEN 1 AND 50),
    updated_at   timestamptz
);
INSERT INTO smtp_settings DEFAULT VALUES;

-- Incidents signalés aux administrateurs : une alerte à l'ouverture, une à la résolution.
CREATE TABLE alerts (
    key         text PRIMARY KEY,
    subject     text NOT NULL,
    opened_at   timestamptz NOT NULL DEFAULT now(),
    -- Alerte envoyée ; NULL tant que l'envoi n'a pas réussi.
    notified_at timestamptz
);

-- Limitation des envois par compte (comptage dans le journal).
CREATE INDEX audit_log_user_action_idx ON audit_log (user_id, action, at DESC);
