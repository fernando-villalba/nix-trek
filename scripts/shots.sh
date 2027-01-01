#!/usr/bin/env bash
# Pictures of the app, without a terminal: one per size, as text and (on a
# Mac) as a colour PNG, from a build of the working tree.
#
#   scripts/shots.sh [--here] [--sizes "137x41 80x24"] [--colors 256] [--theme github-light] [--light] <keys> <out-dir>
#
# <keys> is NIX_TREK_KEYS ("print" is added at the end): "3,down,enter",
# or "" for home. By default it runs in the dev VM, whose store has
# generations, garbage and build results to show; --here uses this
# machine's store. Sizes default to the five a layout change is checked at.
# --colors picks the terminal: truecolor (the default), 256, or none
# (NO_COLOR); a colour change is checked in all three. --theme picks one
# of nix-trek's themes. --light draws on a light terminal's background:
# what `terminal`, the one theme that doesn't paint its own, shows there.
#
#   scripts/shots.sh "2,wait" /tmp/installed
#   → /tmp/installed/2,wait-137x41.txt, …-137x41.png, …
set -euo pipefail
cd "$(dirname "$0")/.."

here=""
theme=""
light=""
colors=truecolor
sizes="60x16 80x24 100x30 137x41 320x75"
while [ $# -gt 0 ]; do
  case "$1" in
    --here) here=1; shift ;;
    --sizes) sizes="$2"; shift 2 ;;
    --colors) colors="$2"; shift 2 ;;
    --theme) theme="$2"; shift 2 ;;
    --light) light="--light"; shift ;;
    *) break ;;
  esac
done
[ $# -eq 2 ] || { sed -n '2,17p' "$0" >&2; exit 2; }
keys="$1"
out="$2"
mkdir -p "$out"
keys="${keys:+$keys,}print"
name="${1:-home}"
name="${name//\//_}"
case "$colors" in
  truecolor) env="NIX_TREK_SNAPSHOT_COLOR=1" ;;
  256) env="NIX_TREK_SNAPSHOT_COLOR=256" ;;
  none) env="NIX_TREK_SNAPSHOT_COLOR=1 NO_COLOR=1"; name="$name-nocolor" ;;
  *) echo "--colors: truecolor, 256 or none" >&2; exit 2 ;;
esac
[ "$colors" = 256 ] && name="$name-256"
if [ -n "$theme" ]; then
  env="$env NIX_TREK_THEME=$theme"
  name="$name-$theme"
fi
# A light theme is looked at as a light terminal draws it.
[ -n "$light" ] && name="$name-on-light"

# The VM sees the repo, not the Mac's other folders: it writes here first.
tmp=".shots-tmp"
rm -rf "$tmp" && mkdir -p "$tmp"
trap 'rm -rf "$tmp"' EXIT
if [ -n "$here" ]; then
  # The dev shell picks where it builds (on Linux, not ./target): ask it.
  bin=$(nix develop --quiet --command bash -c \
    'cargo build --release --quiet && echo "${CARGO_TARGET_DIR:-$PWD/target}"')/release/nix-trek
  for s in $sizes; do
    NIX_TREK_SNAPSHOT="$s" NIX_TREK_KEYS="$keys" "$bin" > "$tmp/$s.txt"
    env $env NIX_TREK_SNAPSHOT="$s" NIX_TREK_KEYS="$keys" "$bin" > "$tmp/$s.ansi"
  done
else
  # A worktree's .git names a path on the Mac the VM can't open, so its
  # dev shell comes from the main checkout; and it builds to a target of
  # its own, so worktrees taking pictures at once don't swap binaries.
  main=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
  if [ "$main" != "$PWD" ]; then
    target='$HOME/.cache/nix-trek-dev/target-'"$(basename "$PWD")"
    scripts/vm.sh --no-shell bash -c "cd /mnt/mac$main && nix develop --quiet \
      --command bash -c 'cd /mnt/mac$PWD && CARGO_TARGET_DIR=$target cargo build --release --quiet'"
  else
    target='${CARGO_TARGET_DIR:-$HOME/.cache/nix-trek-dev/target}'
    scripts/vm.sh cargo build --release --quiet
  fi
  scripts/vm.sh --no-shell bash -c '
    bin="'"$target"'/release/nix-trek"
    for s in '"$sizes"'; do
      NIX_TREK_SNAPSHOT="$s" NIX_TREK_KEYS="'"$keys"'" "$bin" > '"$tmp"'/$s.txt
      env '"$env"' NIX_TREK_SNAPSHOT="$s" NIX_TREK_KEYS="'"$keys"'" "$bin" > '"$tmp"'/$s.ansi
    done'
fi

for s in $sizes; do
  mv "$tmp/$s.txt" "$out/$name-$s.txt"
  # A picture needs a Mac (scripts/shot.py uses Quick Look); elsewhere the
  # text is the picture.
  if [ "$(uname -s)" = Darwin ]; then
    python3 scripts/shot.py ${light:+"$light"} "$out/$name-$s.png" < "$tmp/$s.ansi"
  fi
done
for f in "$out/$name-"*; do echo "${f##*/}"; done
