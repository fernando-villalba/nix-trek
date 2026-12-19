#!/usr/bin/env bash
# Deletes the garbage a test made in the dev VM, and nothing else: store
# paths nothing keeps that were registered at or after <since> (Unix
# seconds). The garbage scripts/seed.sh made stays, for the app to show.
#
#   since=$(date +%s)   # before the test
#   …build things…
#   scripts/vm.sh --no-shell scripts/sweep.sh "$since"          # lists them
#   scripts/vm.sh --no-shell scripts/sweep.sh "$since" --delete # deletes them
#
# Only in the dev VM: never run it on a machine you care about.
set -euo pipefail

[ "$(uname -s)" = Linux ] || { echo "run this inside the dev VM" >&2; exit 1; }
[ "$(hostname)" = "${SEED_HOST:-nix-trek}" ] || {
  echo "refusing: this is $(hostname), not the nix-trek dev VM (set SEED_HOST to override)" >&2; exit 1; }
[ $# -ge 1 ] || { sed -n '2,10p' "$0" >&2; exit 2; }
since="$1"
# It goes into the query below, and picks what --delete deletes.
[[ $since =~ ^[0-9]+$ ]] || { echo "<since>: Unix seconds, as date +%s prints" >&2; exit 2; }

# Registration times from Nix's database, read-only (not "immutable": the
# newest paths are still in its write-ahead log).
db=/nix/var/nix/db/db.sqlite
dead=$(mktemp)
recent=$(mktemp)
trap 'rm -f "$dead" "$recent"' EXIT
nix-store --gc --print-dead 2>/dev/null | sort > "$dead"
nix shell nixpkgs#sqlite -c sqlite3 -readonly "$db" \
  "select path from ValidPaths where registrationTime >= $since;" | sort > "$recent"
go=$(comm -12 "$dead" "$recent")
n=$(printf '%s' "$go" | grep -c . || true)
if [ "$n" -eq 0 ]; then
  echo "nothing to delete: no garbage registered since $since"
  exit 0
fi
bytes=$(printf '%s\n' "$go" | xargs nix path-info --json 2>/dev/null \
  | nix shell nixpkgs#jq -c jq -s '[.. | .narSize? // empty] | add // 0')
echo "$n paths, $((bytes / 1048576)) MiB, registered since $since and kept by nothing"
if [ "${2:-}" = --delete ]; then
  # One call: Nix deletes them in the order it needs.
  mapfile -t paths <<< "$go"
  nix-store --delete "${paths[@]}"
else
  printf '%s\n' "$go" | head -20
  [ "$n" -le 20 ] || echo "… and $((n - 20)) more (add --delete to delete them)"
fi
