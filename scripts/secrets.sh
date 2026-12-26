#!/usr/bin/env bash
# Looks for secrets in every commit reachable from HEAD, with Gitleaks (pinned in
# tools/checks/compose.yaml). The values found are redacted: the CI logs are public.
#
# A real secret is revoked, and reported privately (see SECURITY.md), never in an issue or a PR.
# Accepted false positives: .gitleaks.toml.
set -euo pipefail

cd "$(dirname "$0")/.."

# The common directory, so that this also works from a worktree.
git_dir=$(cd "$(git rev-parse --git-common-dir)" && pwd)

docker compose -f tools/checks/compose.yaml run --rm -T --quiet-pull -v "$git_dir:/history:ro" \
  gitleaks git --redact=100 --no-banner --verbose --config /repo/.gitleaks.toml \
  --log-opts="$(git rev-parse HEAD)" /history
