#!/bin/sh
# Tests de bout en bout : démarre une pile Gedeon éphémère (Docker compose,
# écoute sur 127.0.0.1 uniquement), crée un administrateur, lance les tests
# Playwright (e2e/), puis détruit la pile et ses données.
#
# Variables facultatives :
#   GEDEON_E2E_PORT   port local (par défaut : 8099)
#   GEDEON_IMAGE      image à tester (par défaut : construite depuis le dépôt sous le
#                     nom gedeon:e2e)
#   GEDEON_E2E_KEEP=1 conserve la pile après les tests (débogage)
#   GEDEON_E2E_RUNNER docker (par défaut : image officielle de Playwright) ou local
set -eu

cd "$(dirname "$0")/.."
root=$(pwd)
port=${GEDEON_E2E_PORT:-8099}
project=gedeon-e2e
work=$(mktemp -d "${TMPDIR:-/tmp}/gedeon-e2e.XXXXXX")

compose() {
    docker compose -p "$project" --env-file "$work/.env" \
        -f "$root/compose.yaml" -f "$work/compose.override.yaml" "$@"
}

cleanup() {
    status=$?
    if [ "${GEDEON_E2E_KEEP:-}" = 1 ]; then
        echo "Pile conservée : $work (arrêt : docker compose -p $project down -v)"
    else
        compose down -v --remove-orphans >/dev/null 2>&1 || true
        # Fichiers créés par les conteneurs (autre propriétaire possible).
        docker run --rm -v "$work:/w" debian:trixie-slim rm -rf /w/data /w/backups /w/inbox /w/mail >/dev/null 2>&1 || true
        rm -rf "$work"
    fi
    exit $status
}
trap cleanup EXIT INT TERM

umask 077
mkdir -p "$work/secrets" "$work/data" "$work/inbox" "$work/backups" "$work/smtp" "$work/mail"
chmod 755 "$work" "$work/data" "$work/inbox" "$work/backups" "$work/smtp" "$work/mail"
# Faux serveur SMTP (e2e/fake-smtp.py) : certificat de test pour 127.0.0.1,
# reconnu par Gedeon via GEDEON_SMTP__CA_FILE.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=127.0.0.1" \
    -addext "subjectAltName=IP:127.0.0.1" -addext "basicConstraints=critical,CA:FALSE" \
    -keyout "$work/smtp/key.pem" -out "$work/smtp/cert.pem" 2>/dev/null
chmod 644 "$work/smtp/"*
password=$(head -c 32 /dev/urandom | base64 | tr -d '/+=\n' | cut -c1-32)
printf '%s' "$password" > "$work/secrets/db_password"
printf 'postgres://gedeon:%s@db:5432/gedeon' "$password" > "$work/secrets/database_url"
head -c 32 /dev/urandom | base64 | tr -d '\n' > "$work/secrets/secret_key"
chmod 755 "$work/secrets"
chmod 644 "$work/secrets/"*

cat > "$work/.env" <<ENV
GEDEON_PORT=127.0.0.1:$port
GEDEON_DATA_DIR=$work/data
GEDEON_INBOX_DIR=$work/inbox
GEDEON_BACKUP_DIR=$work/backups
GEDEON_UID=$(id -u)
GEDEON_GID=$(id -g)
TZ=Europe/Zurich
ENV
# Sans image fournie, construite sous le nom gedeon:e2e (jamais gedeon:local, nom
# conseillé pour une image construite par l'utilisateur pour sa propre instance).
image=${GEDEON_IMAGE:-gedeon:e2e}
echo "GEDEON_IMAGE=$image" >> "$work/.env"
cat > "$work/compose.override.yaml" <<YAML
# HTTP local : cookie sans l'attribut Secure. Classification par l'IA et
# e-mail : faux fournisseur (e2e/fake-ai.py) et faux serveur SMTP
# (e2e/fake-smtp.py) dans l'espace réseau de l'app et du worker, sur
# 127.0.0.1 ; aucun appel ni envoi réel.
services:
  app:
    environment:
      GEDEON_SESSION__COOKIE_SECURE: "false"
      GEDEON_AI__ANTHROPIC_URL: "http://127.0.0.1:18080"
      GEDEON_SMTP__CA_FILE: /smtp/cert.pem
    volumes: ["$work/smtp:/smtp:ro"]
  worker:
    environment:
      GEDEON_SESSION__COOKIE_SECURE: "false"
      GEDEON_AI__ANTHROPIC_URL: "http://127.0.0.1:18080"
      GEDEON_SMTP__CA_FILE: /smtp/cert.pem
    volumes: ["$work/smtp:/smtp:ro"]
  fake-smtp-app:
    image: $image
    user: "$(id -u):$(id -g)"
    entrypoint: ["python3", "/fake/fake-smtp.py", "2525", "/smtp/cert.pem", "/smtp/key.pem", "/mail"]
    network_mode: "service:app"
    volumes: ["$root/e2e/fake-smtp.py:/fake/fake-smtp.py:ro", "$work/smtp:/smtp:ro", "$work/mail:/mail"]
  fake-smtp-worker:
    image: $image
    user: "$(id -u):$(id -g)"
    entrypoint: ["python3", "/fake/fake-smtp.py", "2525", "/smtp/cert.pem", "/smtp/key.pem", "/mail"]
    network_mode: "service:worker"
    volumes: ["$root/e2e/fake-smtp.py:/fake/fake-smtp.py:ro", "$work/smtp:/smtp:ro", "$work/mail:/mail"]
  fake-ai-app:
    image: $image
    entrypoint: ["python3", "/fake/fake-ai.py", "18080"]
    network_mode: "service:app"
    volumes: ["$root/e2e/fake-ai.py:/fake/fake-ai.py:ro"]
  fake-ai-worker:
    image: $image
    entrypoint: ["python3", "/fake/fake-ai.py", "18080"]
    network_mode: "service:worker"
    volumes: ["$root/e2e/fake-ai.py:/fake/fake-ai.py:ro"]
secrets:
  db_password:
    file: $work/secrets/db_password
  database_url:
    file: $work/secrets/database_url
  secret_key:
    file: $work/secrets/secret_key
YAML

if [ -z "${GEDEON_IMAGE:-}" ]; then
    docker build -t "$image" -f "$root/docker/Dockerfile" "$root"
fi
# Toujours l'image locale : jamais de téléchargement à la place de l'image testée.
compose up -d --pull never

echo "Attente de Gedeon sur 127.0.0.1:$port…"
i=0
until curl -fsS "http://127.0.0.1:$port/health" >/dev/null 2>&1; do
    i=$((i + 1))
    if [ "$i" -gt 60 ]; then
        compose logs --tail 50
        echo "Gedeon ne répond pas." >&2
        exit 1
    fi
    sleep 2
done

admin_password=$(head -c 24 /dev/urandom | base64 | tr -d '/+=\n')
printf '%s\n' "$admin_password" | compose run --rm -T app user create --role admin e2e >/dev/null

cd "$root/e2e"
pnpm install --frozen-lockfile >/dev/null
export GEDEON_E2E_URL="http://127.0.0.1:$port" GEDEON_E2E_USER=e2e GEDEON_E2E_PASSWORD="$admin_password"
export GEDEON_E2E_MAILDIR="$work/mail"
if [ "${GEDEON_E2E_RUNNER:-docker}" = local ]; then
    # Navigateur installé sur l'hôte (CI : playwright install --with-deps).
    pnpm exec playwright test "$@"
else
    # Navigateur et dépendances système fournis par l'image officielle de Playwright.
    version=$(node -p "require('./node_modules/@playwright/test/package.json').version")
    docker run --rm --network host --ipc host -u "$(id -u):$(id -g)" \
        -e HOME=/tmp -e GEDEON_E2E_URL -e GEDEON_E2E_USER -e GEDEON_E2E_PASSWORD \
        -e GEDEON_E2E_MAILDIR=/mail -v "$work/mail:/mail:ro" \
        -v "$root/e2e:/e2e" -w /e2e "mcr.microsoft.com/playwright:v$version-noble" \
        npx --no-install playwright test "$@"
fi
