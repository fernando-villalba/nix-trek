#!/usr/bin/env bash
# Run a command in the nix-trek dev VM, in this repo, inside the dev shell.
#
#   scripts/vm.sh cargo test
#   scripts/vm.sh --no-shell nix-store --gc --print-roots
#   VM=other-machine scripts/vm.sh cargo run -- status
#
# The VM sees this repo through OrbStack's shared folder at /mnt/mac/<path>.
set -euo pipefail

VM="${VM:-nix-trek}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
shell=1
if [ "${1:-}" = "--no-shell" ]; then shell=0; shift; fi
command -v orb >/dev/null || { echo "$0: no OrbStack here, so no VM; see CLAUDE.md" >&2; exit 2; }
[ $# -gt 0 ] || { echo "usage: $0 [--no-shell] <command...>" >&2; exit 2; }

printf -v cmd '%q ' "$@"
if [ $shell = 1 ]; then
  cmd="nix develop --quiet --command $cmd"
fi
printf -v dir '%q' "/mnt/mac$ROOT"
tflag=()
[ -t 0 ] && [ -t 1 ] && tflag=(-t)
# macOS's bash 3.2 calls an empty array unset under `set -u`.
exec orb -m "$VM" ${tflag[@]+"${tflag[@]}"} bash -lc "cd $dir && $cmd"
