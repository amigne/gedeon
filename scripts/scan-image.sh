#!/usr/bin/env bash
# Scans a Docker image for known vulnerabilities, with Trivy (pinned in
# tools/checks/compose.yaml).
#
# Usage: scan-image.sh <image>
#
# Fails on a critical, high or medium finding that has a fix: update the base image (its digest
# in docker/Dockerfile) or the package. The findings without a fix are only counted: there is
# nothing to update yet. They need no list to maintain, since the weekly CI run fails as soon as
# a fix is available.
set -euo pipefail

image=${1:?image to scan}
cd "$(dirname "$0")/.."

# The image goes through a file: Trivy needs no access to the Docker daemon.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
docker save "$image" -o "$work/image.tar"
chmod 755 "$work"
chmod 644 "$work/image.tar"

trivy() {
  docker compose -f tools/checks/compose.yaml run --rm -T --quiet-pull -v "$work/image.tar:/image.tar:ro" \
    trivy image --input /image.tar --scanners vuln --severity CRITICAL,HIGH,MEDIUM --quiet "$@"
}

echo "== All findings"
trivy --format template \
  --template '{{ range . }}{{ .Target }}: {{ len .Vulnerabilities }}{{ "\n" }}{{ end }}'
echo "== Findings with a fix"
trivy --ignore-unfixed --exit-code 1 && echo "None."
