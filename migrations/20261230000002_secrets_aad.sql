-- Secrets chiffrés liés à leur emplacement (donnée associée « table:colonne:id »).
-- Les secrets existants, chiffrés sans donnée associée, sont rechiffrés par
-- l'application au démarrage suivant (le chiffrement se fait avec la clé maîtresse,
-- inconnue de la base). Ce drapeau passe à vrai une fois le rechiffrement réussi :
-- dès lors, l'ancien format n'est plus jamais accepté. Une sauvegarde antérieure
-- restaurée réapplique cette migration, et ses secrets sont rechiffrés à leur tour.
CREATE TABLE secrets_format (
    id         boolean PRIMARY KEY DEFAULT true CHECK (id),
    resealed   boolean NOT NULL DEFAULT false,
    updated_at timestamptz
);
INSERT INTO secrets_format DEFAULT VALUES;
