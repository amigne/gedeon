-- no-transaction
-- Passage de musl (Alpine, jusqu'à la 0.0.1) à glibc (Debian) : avec la même locale
-- en_US.utf8, les textes ne sont plus triés dans le même ordre. Les index sur du texte
-- (noms de catégories, d'étiquettes, de correspondants…) construits sous musl seraient
-- incohérents : on les reconstruit tous. Quelques secondes pour une base personnelle ;
-- sans effet notable sur une installation neuve.
REINDEX DATABASE;
