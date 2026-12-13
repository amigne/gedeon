# Gedeon

GED (gestion électronique des documents) **personnelle**, pensée pour un foyer : déposer, classer et retrouver factures, contrats, courriers et autres papiers, sans la complexité des outils d'entreprise.

> Projet en cours de développement (V1). Voir le [cahier des charges](docs/perimetre.md) et le [plan de développement](docs/plan-v1.md).

## Points clés

- Arrivée des documents par glisser-déposer, dossier surveillé (scanner) et boîte e-mail.
- OCR automatique et recherche plein texte performante.
- Classement simple : catégories, correspondants, étiquettes, dossiers, champs personnalisés.
- Fichiers lisibles sur disque, sauvegardes chiffrées.
- Auto-hébergé, léger (2 vCPU / 3 Go de RAM), sécurité au premier plan.

## Démarrage rapide (Docker)

```sh
./scripts/init-secrets.sh                 # mot de passe de la base, clé maîtresse
docker compose up -d --build
docker compose run --rm app user create --role admin <identifiant>
```

L'interface est alors disponible sur `http://<hôte>:8080`. Gedeon doit être servi en **HTTPS** (reverse proxy) : le cookie de session est réservé à HTTPS par défaut.

> Sauvegardez `secrets/secret_key` : sans elle, les secrets chiffrés en base (double authentification…) sont perdus.

Voir aussi : [sauvegarde et restauration](docs/sauvegarde.md), [migration depuis Mayan EDMS](docs/migration-mayan.md).

## Développement

Prérequis : Rust (stable), Node.js 22 et pnpm, Docker.

```sh
# Base de données de développement (écoute uniquement en local)
docker run -d --name gedeon-dev-db -p 127.0.0.1:55432:5432 \
  -e POSTGRES_DB=gedeon -e POSTGRES_USER=gedeon -e POSTGRES_PASSWORD=dev postgres:18-alpine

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
```

## Licence

[GNU AGPL-3.0](LICENSE).
