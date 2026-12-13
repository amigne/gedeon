#!/bin/sh
# Génère les secrets de déploiement : mot de passe PostgreSQL, URL de connexion
# et clé maîtresse (chiffrement des secrets stockés en base).
#
# Sauvegardez secrets/secret_key en lieu sûr : sans elle, les secrets chiffrés
# (double authentification, identifiants de messagerie) sont perdus.
# Ne remplace jamais des secrets existants.
set -eu

cd "$(dirname "$0")/.."
dir=secrets

if [ -e "$dir/db_password" ] || [ -e "$dir/database_url" ] || [ -e "$dir/secret_key" ]; then
    echo "Des secrets existent déjà dans $dir/ : rien n'est modifié." >&2
    exit 1
fi

umask 077
mkdir -p "$dir"
chmod 700 "$dir"

password=$(head -c 32 /dev/urandom | base64 | tr -d '/+=\n' | cut -c1-40)
printf '%s' "$password" > "$dir/db_password"
printf 'postgres://gedeon:%s@db:5432/gedeon' "$password" > "$dir/database_url"
head -c 32 /dev/urandom | base64 | tr -d '\n' > "$dir/secret_key"

# Les conteneurs tournent sous d'autres utilisateurs : les fichiers doivent être
# lisibles par eux. Le dossier, lui, reste réservé au propriétaire sur l'hôte.
chmod 644 "$dir/db_password" "$dir/database_url" "$dir/secret_key"

echo "Secrets créés dans $dir/ (dossier accessible uniquement par $(id -un))."
