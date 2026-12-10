#!/usr/bin/env bash
# Every check, on the Mac and in the dev VM:
#   formatting, lints, unit tests, render tests, and the live-store tests
#   that compare nix-trek's answers with Nix's own commands.
#
#   scripts/check.sh            # Mac + VM
#   scripts/check.sh --mac      # Mac only
set -euo pipefail
cd "$(dirname "$0")/.."

step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

step "format"
nix develop --quiet --command cargo fmt --check
step "lints"
nix develop --quiet --command cargo clippy --quiet --all-targets -- -D warnings
step "tests (Mac)"
nix develop --quiet --command cargo test --quiet
step "live store (Mac): answers match Nix's own commands"
nix develop --quiet --command cargo test --quiet --release -p trek-core --test live_store -- --ignored

if [ "${1:-}" != "--mac" ]; then
  step "tests (VM, NixOS)"
  scripts/vm.sh cargo test --quiet
  step "live store (VM): answers match Nix's own commands"
  scripts/vm.sh cargo test --quiet --release -p trek-core --test live_store -- --ignored
fi
step "all checks passed"
