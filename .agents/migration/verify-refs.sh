#!/usr/bin/env bash
set -euo pipefail
manifest="$(dirname -- "$0")/refs.json"
expected="$(mktemp)"
actual="$(mktemp)"
trap 'rm -f -- "$expected" "$actual"' EXIT
jq -r '.refs[] | select(.remote_ref and .remote_oid) | [.remote_oid, .remote_ref] | @tsv' "$manifest" | LC_ALL=C sort -u > "$expected"
remote="$(jq -er '.remote' "$manifest")"
git ls-remote --refs "$remote" | LC_ALL=C sort -u > "$actual"
missing="$(LC_ALL=C comm -23 "$expected" "$actual")"
if [[ -n "$missing" ]]; then
  printf 'GitHub refs missing or changed:\n%s\n' "$missing" >&2
  exit 1
fi
test "$(git ls-remote --symref "$remote" HEAD | sed -n 's/^ref: refs\/heads\/\([^[:space:]]*\).*/\1/p')" = "$(jq -er '.default_branch' "$manifest")"
printf '%s refs verified\n' "$(wc -l < "$expected")"
