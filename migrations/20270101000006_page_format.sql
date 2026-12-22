-- Format des pages des PDF que Gedeon produit lui-même (issue #56) : A4 (ISO, valeur par
-- défaut) ou Letter (US). Ligne unique. S'applique aux rendus produits ensuite : les
-- rendus existants ne sont pas touchés.
CREATE TABLE rendering_settings (
    id          boolean PRIMARY KEY DEFAULT true CHECK (id),
    page_format text NOT NULL DEFAULT 'a4' CHECK (page_format IN ('a4', 'letter')),
    updated_at  timestamptz
);
INSERT INTO rendering_settings DEFAULT VALUES;
