-- M4 : écarts à vérifier (écran de revue F-26), alimentés par la migration ou
-- la re-classification : [{ "field": "category", "current": "…", "proposed": "…", "message": "…" }].
ALTER TABLE documents ADD COLUMN review_notes jsonb NOT NULL DEFAULT '[]';
