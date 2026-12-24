#!/usr/bin/env bash
# Contrôle avant publication d'une version (release.yml) : le commit étiqueté est sur
# master et la CI de master a réussi pour ce commit. Attend une CI encore en cours.
#
# Usage : check-release.sh <commit>   (GH_REPO ou dépôt courant, GH_TOKEN pour gh)
# WAIT_MINUTES : attente maximale de la CI, 60 par défaut.
set -euo pipefail

commit=$(git rev-parse --verify "$1^{commit}")

if ! git merge-base --is-ancestor "$commit" origin/master; then
  echo "::error::Le commit $commit n'est pas sur master : version non publiée."
  exit 1
fi

for _ in $(seq "$((${WAIT_MINUTES:-60} * 2 + 1))"); do
  state=$(gh run list --workflow ci.yml --branch master --event push --commit "$commit" \
    --limit 1 --json status,conclusion --jq '.[0] | "\(.status) \(.conclusion)"')
  case "$state" in
    "completed success")
      echo "CI réussie sur master pour $commit."
      exit 0
      ;;
    "completed "*)
      echo "::error::La CI de master n'a pas réussi pour $commit ($state) : version non publiée."
      exit 1
      ;;
  esac
  # CI pas encore lancée, ou en cours.
  [ "${WAIT_MINUTES:-60}" = 0 ] || sleep 30
done
echo "::error::Aucune CI terminée sur master pour $commit : version non publiée."
exit 1
