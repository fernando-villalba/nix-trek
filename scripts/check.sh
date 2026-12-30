#!/usr/bin/env bash
# Every check, on this machine and in the dev VM if there is one:
#   the repo's written rules a script can check, the flake for every
#   platform, formatting, lints (the scripts' too), the docs' links,
#   unit tests, render tests, the package's own build, and the live-store
#   tests that compare nix-trek's answers with Nix's own commands (and, in the
#   VM, what reading a flake puts in the store).
#
#   scripts/check.sh            # here, and the VM
#   scripts/check.sh --here     # here only
#   scripts/check.sh --quick    # here, without the slow live-store tests
set -euo pipefail
quick="" here=""
for a in "$@"; do
  case "$a" in
    --quick) quick=1 ;;
    --here) here=1 ;;
    # A misspelt flag would run everything, in the VM too.
    *) grep '^#   scripts/check.sh' "$0" >&2; exit 2 ;;
  esac
done
cd "$(dirname "$0")/.."

step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

step "the repo's rules: commit subjects, no builds in the app's cache"
scripts/check-rules.sh
step "flake: every platform evaluates"
nix flake check --quiet --all-systems --no-build
step "format"
nix develop --quiet --command cargo fmt --check
step "lints"
nix develop --quiet --command cargo clippy --quiet --all-targets -- -D warnings
nix develop --quiet --command shellcheck --severity=warning scripts/*.sh
step "docs: every link and path leads somewhere"
nix develop --quiet --command python3 scripts/check-docs.py
step "tests"
nix develop --quiet --command cargo test --quiet
if [ -n "$quick" ]; then
  step "all quick checks passed"
  exit
fi
step "package: builds and passes its tests in Nix's sandbox"
nix build --quiet --no-link .#default
step "live store: answers match Nix's own commands"
nix develop --quiet --command cargo test --quiet --release -p trek-core --test live_store -- --ignored
nix develop --quiet --command cargo test --quiet --release -p nix-trek --test live_cli -- --ignored

if [ -n "$here" ] || ! command -v orb >/dev/null; then
  step "no VM: skipped its checks"
else
  step "the repo's rules (VM)"
  scripts/vm.sh --no-shell scripts/check-rules.sh
  step "tests (VM, NixOS)"
  scripts/vm.sh cargo test --quiet
  step "live store (VM): answers match Nix's own commands"
  scripts/vm.sh cargo test --quiet --release -p trek-core --test live_store --test live_flake --test live_origins --test live_channels --test live_config -- --ignored
  scripts/vm.sh cargo test --quiet --release -p nix-trek --test live_cli -- --ignored
fi
step "all checks passed"
