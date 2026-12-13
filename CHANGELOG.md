# Journal des modifications

Format inspiré de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/). Numérotation
[SemVer](https://semver.org/lang/fr/). Avant la 1.0, une version mineure peut contenir des
changements incompatibles : ils sont signalés dans les remarques de mise à jour.

## [Non publié]

### Remarques de mise à jour

- **Image de la base** : `postgres:18-alpine` est remplacée par
  `pgvector/pgvector:pg18-trixie` (même PostgreSQL 18, extension `vector` en plus). Le
  volume de données est repris tel quel. Les migrations installent l'extension et
  reconstruisent les index, car l'ordre de tri des textes diffère entre Alpine et Debian.
  Procédure et détails : [exploitation](docs/exploitation.md#mise-à-jour-depuis-la-001--passage-à-limage-pgvector).
  Avec l'ancienne image, Gedeon refuse de démarrer sans rien modifier.

### Ajouté

- Extension PostgreSQL `vector` (pgvector), socle de la recherche par le sens.
- Test de mise à jour d'une base 0.0.1 (`scripts/test-upgrade-db.sh`), lancé en CI.
- Banc d'essai des modèles d'embeddings (`tools/embed-bench`, outil de développement) et
  [résultats](docs/embeddings.md).

### Modifié

- OCR : l'allemand s'ajoute au français et à l'anglais (paquet `tesseract-ocr-deu` dans
  l'image, `processing.ocr_languages = "fra+deu+eng"` par défaut). L'OCR est un peu plus
  lent ; une installation qui n'en a pas besoin peut revenir à `"fra+eng"`.
- Les listes triées par nom (catégories, étiquettes, correspondants…) suivent l'ordre
  alphabétique usuel, sans distinction de casse ni d'accents au premier niveau.

## [0.0.1] - 2026-12-13

Première version publiée.

### Fonctionnalités

**Dépôt**

- Glisser-déposer dans l'interface.
- Dossier surveillé, pour un scanner.
- Boîte IMAP, avec expéditeurs autorisés et contrôle DMARC/SPF.
- Formats : PDF, images (JPEG, PNG, TIFF, HEIC, WebP), textes et documents bureautiques (DOCX,
  ODT).
- Détection des doublons par empreinte.

**Traitement en tâche de fond**

- OCR (OCRmyPDF, Tesseract), miniatures et extraction du texte.
- Date du document et lecture des QR-factures suisses.
- Suggestions de classement par règles et par similarité.

**Classement**

- Catégories, correspondants et alias, étiquettes, champs personnalisés.
- Dossiers, liens entre documents, notes.
- Corbeille « À classer » et écran de revue.
- Découpage, fusion, modification en lot.

**Recherche**

- Recherche plein texte en français, insensible aux accents et tolérante aux fautes.
- Filtres combinables, extraits surlignés, recherches enregistrées.

**Consultation**

- Aperçu, téléchargement d'un fichier ou d'un dossier en ZIP.

**Comptes**

- Rôles administrateur, éditeur et lecteur.
- Double authentification TOTP.
- Sessions révocables, journal d'audit.

**Sauvegarde**

- Archives chiffrées avec age, clés post-quantiques recommandées.
- Planification et rétention.
- Restauration testée en CI.
- Reconstruction de la base depuis les `metadata.json`.

**Migration**

- `gedeon-migrate-mayan` : import depuis Mayan EDMS 4.x.
- Correspondances configurables, simulation, import idempotent.

### Sécurité

- Revue complète du code et revue de sécurité avant publication.
- Rôles vérifiés avant la lecture du corps des requêtes.
- Limitation des tentatives de mot de passe, y compris en session.
- Désactivation de la double authentification soumise à un code valide.
- Arrêt de tous les sous-processus d'OCR au dépassement du délai.
- Dépendances à jour, sans vulnérabilité connue.
- Écoute par défaut sur `127.0.0.1`.
- Actions GitHub épinglées par empreinte.
- Images publiées avec attestation de provenance et SBOM.

### Documentation

- [Installation](docs/installation.md), [exploitation](docs/exploitation.md),
  [sauvegarde](docs/sauvegarde.md), [migration depuis Mayan](docs/migration-mayan.md),
  [sécurité](SECURITY.md).
