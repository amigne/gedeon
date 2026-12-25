#!/usr/bin/env bash
# Checks that every file holding the project version matches VERSION, which is authoritative.
#
# Usage: check-version.sh [tag]
# With a tag (vX.Y.Z, release.yml): also checks that VERSION is that final version, that
# CHANGELOG.md has its section and that compose.yaml uses its image by default. During
# development, compose.yaml and the guides keep naming the last published version.
set -euo pipefail

cd "$(dirname "$0")/.."

errors=0
fail() {
  echo "::error::$1"
  errors=1
}

version=$(cat VERSION)
if ! [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-dev)?$ ]]; then
  fail "VERSION: '$version' is neither X.Y.Z nor X.Y.Z-dev"
fi

check() { # <file> <version found>
  [ "$2" = "$version" ] || fail "$1: version '$2' differs from VERSION ($version)"
}

check Cargo.toml "$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
for manifest in crates/*/Cargo.toml; do
  crate=$(sed -n '/^\[package\]/,/^\[/s/^name = "\(.*\)"/\1/p' "$manifest")
  grep -q '^version\.workspace = true' "$manifest" ||
    fail "$manifest: the version must come from the workspace (version.workspace = true)"
  check "Cargo.lock ($crate)" \
    "$(grep -A1 -Fx "name = \"$crate\"" Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')"
done
for manifest in frontend/package.json e2e/package.json; do
  check "$manifest" "$(sed -n 's/^[[:space:]]*"version": "\(.*\)",\{0,1\}$/\1/p' "$manifest" | head -n1)"
done

if [ $# -gt 0 ]; then
  tag=${1#v}
  [ "$tag" = "$version" ] || fail "tag $1 differs from VERSION ($version)"
  [[ $version != *-dev ]] || fail "VERSION: $version is a development version"
  grep -qF "## [$tag]" CHANGELOG.md || fail "CHANGELOG.md: section [$tag] is missing"
  grep -qF "image: \${GEDEON_IMAGE:-ghcr.io/amigne/gedeon:$tag}" compose.yaml ||
    fail "compose.yaml: the default image is not ghcr.io/amigne/gedeon:$tag"
fi

[ "$errors" = 0 ] || exit 1
echo "Version $version: consistent."
