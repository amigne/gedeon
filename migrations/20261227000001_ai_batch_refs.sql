-- Références du catalogue (C3 → catégorie…) figées à l'envoi d'un lot : ses réponses
-- sont lues telles qu'elles ont été écrites, même si le catalogue change avant le
-- relevé, sans renvoyer (ni repayer) les requêtes. NULL : lot envoyé par une version
-- antérieure (lu seulement avec le même catalogue, comme avant).
ALTER TABLE ai_batches ADD COLUMN catalog_refs jsonb;
