#!/bin/sh
# Régénère les captures d'écran de la documentation utilisateur (docs/users/images), en
# français et en anglais, sur une pile éphémère remplie de données fictives.
#
# Mêmes variables que scripts/e2e.sh. En option, un filtre : ./scripts/captures.sh -g "(en)"
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
# Clé publique d'exemple de la documentation d'age : les archives sont détruites avec la pile.
GEDEON_BACKUP_RECIPIENTS=${GEDEON_BACKUP_RECIPIENTS:-age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p}
export GEDEON_BACKUP_RECIPIENTS
"$root/scripts/e2e.sh" --config playwright.captures.config.ts "$@"
for lang in fr en; do
    if [ -d "$root/e2e/test-results/images/$lang" ]; then
        mkdir -p "$root/docs/users/images/$lang"
        cp "$root/e2e/test-results/images/$lang/"*.png "$root/docs/users/images/$lang/"
    fi
done
