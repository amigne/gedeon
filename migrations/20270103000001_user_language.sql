-- Langue de l'interface choisie par l'utilisateur (issue #138). NULL : aucune préférence,
-- l'interface suit la langue du navigateur.
ALTER TABLE users ADD COLUMN language text CHECK (language IN ('fr', 'en'));
