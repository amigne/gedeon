# Gedeon

GED (gestion électronique des documents) **personnelle**, pensée pour un foyer : déposer, classer et retrouver factures, contrats, courriers et autres papiers, sans la complexité des outils d'entreprise.

> Version 0.0.9 : interface adaptée aux téléphones, période des échéances mémorisée pour chaque compte, corrections de sécurité, de l'IA et des imports. Voir le [journal des modifications](CHANGELOG.md), le [cahier des charges](docs/perimetre.md) et les plans de développement ([V1](docs/plan-v1.md), [V2](docs/plan-v2.md)).

## Points clés

- Arrivée des documents par glisser-déposer, dossier surveillé (scanner) et boîte e-mail.
- OCR automatique et recherche plein texte performante.
- Formats : PDF, images (JPEG, PNG, TIFF, WebP, HEIC), texte brut, DOCX et ODT (détails
  dans [exploitation](docs/users/fr/exploitation.md#formats-acceptés)).
- Classement simple : catégories, correspondants, étiquettes, dossiers, champs personnalisés.
- Fichiers lisibles sur disque, sauvegardes chiffrées.
- Auto-hébergé, léger (2 vCPU / 3 Go de RAM), sécurité au premier plan.

## Installation

Le guide [d'installation](docs/users/fr/installation.md) couvre une VM Debian avec Docker Compose et
HTTPS par Caddy. En bref :

```sh
./scripts/init-secrets.sh                 # mot de passe de la base, clé maîtresse
cp .env.example .env                      # facultatif : dossiers, fuseau, sauvegardes…
docker compose up -d                      # image publiée (ghcr.io), écoute sur 127.0.0.1:8080
docker compose run --rm app user create --role admin <identifiant>
```

Gedeon doit être servi en **HTTPS** derrière un reverse proxy : le cookie de session est
réservé à HTTPS.

> Sauvegardez `secrets/secret_key` : sans elle, les secrets chiffrés en base (double
> authentification, mots de passe IMAP) sont perdus.

Documentation :

- [guide de l'utilisateur](docs/users/fr/index.md) ([English](docs/users/en/index.md)) ;
- [installation](docs/users/fr/installation.md) ;
- [exploitation](docs/users/fr/exploitation.md) (mises à jour, surveillance, dépannage) ;
- [sauvegarde et restauration](docs/users/fr/sauvegarde.md) ;
- [migration depuis Mayan EDMS](docs/users/fr/migration-mayan.md) ;
- [sécurité](SECURITY.md) (modèle de menace, signalement des vulnérabilités).

## Développement

Règles de développement (branches, tests, versions, sécurité) : [AGENTS.md](AGENTS.md), en
anglais.

Prérequis : Rust (stable), Node.js 24 (LTS) et pnpm, Docker. La version de pnpm (et son
empreinte) est fixée par le champ `packageManager` de `frontend/package.json` ;
`corepack enable pnpm` l'installe et la vérifie.

```sh
# Base de données de développement (écoute uniquement en local)
docker run -d --name gedeon-dev-db -p 127.0.0.1:55432:5432 \
  -e POSTGRES_DB=gedeon -e POSTGRES_USER=gedeon -e POSTGRES_PASSWORD=dev pgvector/pgvector:1.0.0-pg18-trixie

# Variables de développement
export GEDEON_DATABASE__URL=postgres://gedeon:dev@localhost:55432/gedeon
export GEDEON_SECURITY__SECRET_KEY=$(cargo run -q -p gedeon-server -- generate-secret-key)
export GEDEON_SESSION__COOKIE_SECURE=false

# Premier compte, puis backend
cargo run -p gedeon-server -- user create --role admin admin
cargo run -p gedeon-server -- serve

# Frontend (rechargement à chaud, l'API est relayée vers le port 8080)
cd frontend && pnpm install && pnpm dev

# Tests (les tests d'intégration créent des bases temporaires)
DATABASE_URL=postgres://gedeon:dev@localhost:55432/gedeon cargo test

# Tests de bout en bout : pile éphémère sur 127.0.0.1:8099, détruite à la fin
# (image construite sous le nom gedeon:e2e)
./scripts/e2e.sh

# Mise à jour d'une base 0.0.1 (postgres:18-alpine) vers l'image pgvector, puis d'une
# version de pgvector à l'autre
docker build -t gedeon:e2e -f docker/Dockerfile .
GEDEON_IMAGE=gedeon:e2e ./scripts/test-upgrade-db.sh
```

## Licence

[GNU AGPL-3.0](LICENSE).
