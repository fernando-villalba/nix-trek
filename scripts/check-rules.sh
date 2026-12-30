#!/usr/bin/env bash
# The repo's written rules that a script can check, so they fail at once
# rather than wait for someone to notice:
#   - each commit not yet pushed (or HEAD, where nothing is upstream, as in
#     CI) has a subject `Area: imperative summary`, 60 characters at most,
#     with no full stop;
#   - no build folder sits in the app's own cache, where builds once came to
#     23 GB unseen (they go under ~/.cache/nix-trek-dev).
set -euo pipefail
cd "$(dirname "$0")/.."
bad=0

if git rev-parse -q --verify '@{upstream}' >/dev/null; then
  range=('@{upstream}..HEAD')
else
  # Not HEAD^!: CI's shallow clone has no parent to name.
  range=(-1 HEAD)
fi
while IFS= read -r line; do
  sha=${line%% *} subject=${line#* }
  why=""
  case "$subject" in
    # git writes these subjects itself.
    'Revert "'*) continue ;;
  esac
  if [ "${#subject}" -gt 60 ]; then
    why="${#subject} characters, over 60"
  elif ! [[ "$subject" =~ ^[^\ :][^:]*:\ [^\ ] ]]; then
    why="not 'Area: imperative summary'"
  elif [[ "$subject" == *. ]]; then
    why="ends in a full stop"
  fi
  if [ -n "$why" ]; then
    echo "commit $sha: $why: $subject" >&2
    bad=1
  fi
done < <(git log --no-merges --format='%h %s' "${range[@]}")

cache="${XDG_CACHE_HOME:-$HOME/.cache}/nix-trek"
if [ -d "$cache" ]; then
  while IFS= read -r dir; do
    echo "build folder in the app's cache: $dir (builds go under ${cache}-dev)" >&2
    bad=1
  done < <(find "$cache" -maxdepth 2 -type d -name 'target*')
fi

exit "$bad"
