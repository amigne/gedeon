#!/usr/bin/env bash
# Check before a version is published (release.yml): the tagged commit is on master, and both
# the CI and the static security analysis (CodeQL) of master succeeded for this commit. Waits
# for the runs still in progress.
#
# Usage: check-release.sh <commit>   (GH_REPO or current repository, GH_TOKEN for gh)
# WAIT_MINUTES: maximum wait, 60 by default.
set -euo pipefail

commit=$(git rev-parse --verify "$1^{commit}")

if ! git merge-base --is-ancestor "$commit" origin/master; then
  echo "::error::Commit $commit is not on master: version not published."
  exit 1
fi

missing=(ci.yml codeql.yml)
for _ in $(seq "$((${WAIT_MINUTES:-60} * 2 + 1))"); do
  waiting=()
  for workflow in "${missing[@]}"; do
    state=$(gh run list --workflow "$workflow" --branch master --event push --commit "$commit" \
      --limit 1 --json status,conclusion --jq '.[0] | "\(.status) \(.conclusion)"')
    case "$state" in
      "completed success") echo "$workflow succeeded on master for $commit." ;;
      "completed "*)
        echo "::error::$workflow did not succeed on master for $commit ($state): version not published."
        exit 1
        ;;
      # Not started yet, or in progress.
      *) waiting+=("$workflow") ;;
    esac
  done
  [ "${#waiting[@]}" -gt 0 ] || exit 0
  missing=("${waiting[@]}")
  [ "${WAIT_MINUTES:-60}" = 0 ] || sleep 30
done
echo "::error::No completed run on master for $commit (${missing[*]}): version not published."
exit 1
