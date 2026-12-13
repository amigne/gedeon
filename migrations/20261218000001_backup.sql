-- M8 : état des sauvegardes (une seule ligne).

CREATE TABLE backup_state (
    id            boolean PRIMARY KEY DEFAULT true CHECK (id),
    run_requested boolean NOT NULL DEFAULT false,
    last_run_at   timestamptz,
    last_ok_at    timestamptz,
    last_error    text,
    last_archive  text,
    last_size     bigint
);
INSERT INTO backup_state DEFAULT VALUES;
