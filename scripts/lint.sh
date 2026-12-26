#!/usr/bin/env bash
# Lints the shell and Python scripts, the Dockerfile and the GitHub Actions workflows, with the
# tools pinned in tools/checks/compose.yaml. Every checker runs, even after a failure.
#
# TypeScript and Svelte: `pnpm run lint` in frontend/ and in e2e/.
set -euo pipefail

cd "$(dirname "$0")/.."

status=0
run() { # <service> <arguments>
  echo "== $1"
  docker compose -f tools/checks/compose.yaml run --rm -T --quiet-pull "$@" || status=1
}

mapfile -t shell_scripts < <(git ls-files --cached --others --exclude-standard '*.sh')

run shellcheck "${shell_scripts[@]}"
run ruff check --no-cache .
run hadolint hadolint docker/Dockerfile
# Its image includes ShellCheck, for the `run:` steps.
run actionlint -color

[ "$status" = 0 ] && echo "No finding."
exit "$status"
