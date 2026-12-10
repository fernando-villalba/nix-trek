#!/usr/bin/env bash
# Give a fresh dev VM's store some realistic history to look at:
# profile generations with a rollback, build results, a dev-shell root, and
# garbage paths. Run inside the VM (scripts/vm.sh --no-shell scripts/seed.sh).
#
# Safe to re-run: it only adds. Never run it on a machine you care about.
set -euo pipefail

[ "$(uname -s)" = Linux ] || { echo "run this inside the dev VM" >&2; exit 1; }
[ "$(hostname)" = "${SEED_HOST:-nix-trek}" ] || {
  echo "refusing: this is $(hostname), not the nix-trek dev VM (set SEED_HOST to override)" >&2; exit 1; }

nix() { command nix --extra-experimental-features 'nix-command flakes' "$@"; }
seed="$HOME/seed"
mkdir -p "$seed/projects/cowsay" "$seed/projects/webapp/.direnv"

echo "== profile generations: install, install, install, remove, roll back"
nix profile add nixpkgs#hello
nix profile add nixpkgs#ripgrep
nix profile add nixpkgs#jq
nix profile remove hello
nix profile rollback

echo "== build results (kept by result links)"
nix build nixpkgs#cowsay -o "$seed/projects/cowsay/result"
nix build nixpkgs#figlet -o "$seed/projects/cowsay/result-figlet"

echo "== a dev shell root, the way direnv keeps one"
nix build nixpkgs#lolcat -o "$seed/projects/webapp/.direnv/flake-profile-a5d5b61a"

echo "== garbage paths: built, then nothing keeps them"
nix build nixpkgs#python3 --no-link
nix build nixpkgs#tree --no-link

echo "== done"
nix profile history | tail -5
