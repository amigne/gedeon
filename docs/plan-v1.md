# Gedeon — Plan de développement V1

Référence fonctionnelle : [perimetre.md](perimetre.md). Les identifiants `F-xx` renvoient au cahier des charges.

## Principes de travail

- Branche `dev` pour tout le développement ; `master` ne reçoit que les releases.
- Chaque jalon se termine par un état **qui compile, passe les tests et démarre**.
- Aucune donnée personnelle dans le dépôt : données de test et exemples fictifs uniquement.
- Sécurité traitée dès le premier jalon, pas en fin de projet.

## Architecture retenue

```
gedeon/
├── Cargo.toml                 # workspace
├── crates/
│   ├── gedeon-core/           # modèle, accès base, stockage, règles métier
│   ├── gedeon-server/         # binaire `gedeon` : serve | worker | backup | restore | rebuild | admin
│   └── gedeon-migrate-mayan/  # binaire de migration, générique
├── migrations/                # migrations SQL (sqlx)
├── frontend/                  # SvelteKit (adapter-static), servi par le backend
├── config/
│   └── gedeon.example.toml    # seul fichier de configuration versionné
├── docker/
│   ├── Dockerfile             # multi-étapes : build Rust + build front → image Debian slim avec OCRmyPDF/Tesseract
│   └── compose.yaml
└── docs/
```

- **Un seul binaire, plusieurs rôles** : `gedeon serve` (API + interface), `gedeon worker` (OCR, vignettes, extraction, relève des sources). Le même conteneur est lancé deux fois avec des commandes différentes.
- **File de tâches dans PostgreSQL** (`SELECT … FOR UPDATE SKIP LOCKED`) : pas de Redis ni de broker supplémentaire.
- **OCR** : OCRmyPDF + Tesseract, appelés comme processus externes par le worker, avec limites de temps et de mémoire.
- **Frontend** : SPA statique compilée, embarquée dans le binaire ou servie depuis un dossier.
- **Base** : PostgreSQL 18 avec `pg_trgm` et `unaccent` (et `pgvector` réservé pour la V2).

## Jalons

### M0 — Socle
- Workspace Cargo, configuration (fichier TOML + variables d'environnement), journaux structurés.
- Connexion PostgreSQL, migrations automatiques au démarrage, point `/health`.
- Squelette SvelteKit servi par le backend.
- Dockerfile multi-étapes, `compose.yaml` (gedeon, worker, postgres), conteneurs non root.
- CI GitHub Actions : `fmt`, `clippy`, tests, `cargo audit`, build du front, build de l'image.

### M1 — Comptes et sécurité
- Utilisateurs, rôles (administrateur, éditeur, lecteur), création du premier administrateur en ligne de commande.
- Mots de passe Argon2id, sessions par cookie sécurisé, protection CSRF, en-têtes de sécurité (CSP).
- Verrouillage progressif après échecs, 2FA TOTP optionnelle.
- Journal d'activité.

### M2 — Documents et stockage
- Schéma : documents, fichiers, catégories, champs personnalisés, correspondants et alias, étiquettes et familles, dossiers, liens, notes, statut.
- Dépôt par l'interface (F-01), formats (F-04), empreinte et détection des doublons (F-05).
- Stockage `data/documents/AAAA/MM/<id>/` et `metadata.json` tenu à jour.
- Corbeille avec purge (§6).
- API CRUD et écrans de paramétrage (F-24).

### M3 — Traitement
- File de tâches et worker.
- OCR (F-10), vignettes et aperçus, extraction du texte.
- Extraction de la date (F-11), lecture des QR-factures (F-12).
- Suggestions par règles et similarité (F-13), traitement asynchrone (F-14).

### M4 — Classement
- Corbeille « À classer » (F-06) et écran de classement (F-20).
- Découpage (F-21) et fusion (F-22).
- Dossiers et liens libres (F-23), modification en lot (F-25), écran de revue (F-26).

### M5 — Recherche
- Index plein texte français, `unaccent`, trigrammes (F-30).
- Filtres combinables (F-31), pertinence et extraits surlignés (F-32).
- Recherches enregistrées (F-33).

### M6 — Sources automatiques
- Dossier surveillé (F-02).
- Relève IMAP (F-03), identifiants chiffrés.

### M7 — Consultation
- Aperçu et miniatures (F-40), téléchargements et ZIP (F-41).

### M8 — Sauvegarde et pérennité
- `gedeon backup` : archive `tar.zst` chiffrée avec age, rétention, planification.
- `gedeon restore`, testé en CI.
- `gedeon rebuild` : reconstruction de la base depuis les `metadata.json`.

### M9 — Migration Mayan
- `gedeon-migrate-mayan` : lecture API Mayan 4.x, configuration des correspondances, simulation, import idempotent.
- Dédoublonnage, analyse des titres et noms de fichiers, contrôle de cohérence, étiquette `from:mayan`.
- Import du texte OCR de Mayan, ré-OCR en tâche de fond.

### M10 — Release V1
- Revue complète du code (justesse, cohérence, lisibilité) et corrections.
- Tests étendus : couverture des cas limites et des erreurs, tests de bout en bout dans le navigateur.
- Revue de sécurité complète, audit des dépendances.
- Documentation d'installation et d'exploitation (VM Debian, docker compose).
- Fusion de `dev` dans `master`, étiquette `v0.0.1` (première version publiée), images publiées.
