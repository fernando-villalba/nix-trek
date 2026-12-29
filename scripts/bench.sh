#!/usr/bin/env bash
# Measures nix-trek on this machine's store: its app against nix-tree's and
# nix-tree-rs's, opened on the same things, and its commands against Nix's
# own for each answer. What the tables in docs/benchmarks.md come from.
# Linux only (the app timings read /proc).
#
#   scripts/bench.sh [--no-nix-tree]
#
# It only reads, but it builds what it measures (nix-trek, nix-tree,
# nix-tree-rs, hyperfine, jq, Python with pyte) into the store, and asks
# for sudo to list every GC root, as gc does. Which paths it uses can be
# set:
#
#   BENCH_SYSTEM  a system to read           (default /run/current-system)
#   BENCH_DRV     a derivation graph to read (default that system's .drv)
#   BENCH_OLD, BENCH_NEW
#                 two generations to compare (default the system's last two)
#
# --no-nix-tree leaves out nix-tree (the Haskell one): it takes minutes on
# a big closure.
set -euo pipefail
cd "$(dirname "$0")/.."

with_nix_tree=1
[[ ${1:-} == --no-nix-tree ]] && with_nix_tree=0
[[ -d /proc/self ]] || { echo "bench.sh needs Linux: it reads /proc" >&2; exit 1; }

build() { nix build --no-link --print-out-paths "$@" 2>/dev/null; }
echo "building what it measures…" >&2
trek=$(build .#default)/bin/nix-trek
rs=$(build github:Mic92/nix-tree-rs)/bin/nix-tree
hs=$(build nixpkgs#nix-tree)/bin/nix-tree
hyperfine=$(build nixpkgs#hyperfine)/bin/hyperfine
jq=$(build nixpkgs#jq.bin)/bin/jq
py=$(build --impure --expr '(builtins.getFlake "nixpkgs").legacyPackages.${builtins.currentSystem}.python3.withPackages (p: [ p.pyte ])')/bin/python3
nix develop -c cargo build --release -q -p trek-core --example closures
closures=$(nix develop -c cargo metadata --format-version 1 --no-deps |
    "$jq" -r .target_directory)/release/examples/closures
out=$(mktemp)
trap 'rm -f "$out"' EXIT

system=$(readlink -f "${BENCH_SYSTEM:-/run/current-system}")
drv=${BENCH_DRV:-$(nix-store -qd "$system" 2>/dev/null || true)}
[[ -e $drv ]] || drv=
links=$(ls -d /nix/var/nix/profiles/system-*-link 2>/dev/null | sort -V | tail -2 || true)
old=${BENCH_OLD:-$(echo "$links" | head -1)}
new=${BENCH_NEW:-$(echo "$links" | tail -1)}
mapfile -t roots < <(sudo nix-store --gc --print-roots | grep -v '^/proc' |
    awk '{print $3}' | grep '^/nix/store' | sort -u)
((${#roots[@]})) || { echo "no GC roots listed (did sudo fail?)" >&2; exit 1; }

echo "store: $(ls /nix/store | wc -l) paths · ${#roots[@]} roots ·" \
    "the system: $(nix-store -qR "$system" | wc -l) paths" \
    "${drv:+· its derivation graph: $(nix-store -qR "$drv" | wc -l) paths}"
echo "$("$trek" --version) · $(uname -sm) · $(nproc) cores"

# One app, to its first loaded screen: the median of `runs` runs.
app() {
    local label=$1 runs=$2 marker=$3
    shift 3
    "$py" scripts/bench-app.py "$runs" "$marker" -- "$@" | "$jq" -r --arg l "$label" '
        "  \($l + (" " * 36) | .[0:36]) \(.first_s * 1000 | round) ms" +
        "   holds \(.held_mib) MiB (with Nix helpers, \(.peak_mib) MiB at most)"'
}

# One command, to its end: the median of `runs` runs after a warm-up.
run() {
    local label=$1 runs=$2
    shift 2
    "$hyperfine" -N -i --style none --warmup 1 --runs "$runs" \
        --export-json "$out" "$(printf '%q ' "$@")" >/dev/null 2>&1
    "$jq" -r --arg l "$label" '.results[0] |
        "  \($l + (" " * 52) | .[0:52]) \(.median * 1000 | round) ms"' "$out"
}

# Each app's loaded screen shows these and its loading screen doesn't.
trek_marker='history +[0-9]+ generations?'
rs_marker='Referrers'
hs_marker='┌─'

echo
echo "== the apps, until their first loaded screen"
echo "nix-trek always opens on the whole store, whatever the others open:"
app "nix-trek" 5 "$trek_marker" "$trek"
echo "the system ($system):"
((with_nix_tree)) && app "nix-tree" 3 "$hs_marker" "$hs" "$system"
app "nix-tree-rs" 5 "$rs_marker" "$rs" "$system"
if [[ -n $drv ]]; then
    echo "its derivation graph:"
    ((with_nix_tree)) && app "nix-tree" 2 "$hs_marker" "$hs" "$drv"
    app "nix-tree-rs" 5 "$rs_marker" "$rs" "$drv"
fi
echo "every GC root:"
((with_nix_tree)) && app "nix-tree" 2 "$hs_marker" "$hs" "${roots[@]}"
app "nix-tree-rs" 5 "$rs_marker" "$rs" "${roots[@]}"

echo
echo "== nix-trek doing their work first: every path's size with all it needs"
run "the system" 10 "$closures" "$system"
[[ -n $drv ]] && run "its derivation graph" 10 "$closures" "$drv"
run "every GC root" 10 "$closures" "${roots[@]}"

echo
echo "== against Nix, the same question"
run "what is garbage: nix-store --gc --print-dead" 5 sudo nix-store --gc --print-dead
run "  nix-trek paths --garbage --json" 10 "$trek" paths --garbage --json
run "every path's size: nix path-info --all -s" 5 nix path-info --all -s
run "  nix-trek paths --json" 10 "$trek" paths --json
run "closure size: nix path-info -rS" 5 nix path-info -rS "$system"
run "  nix-trek closure --json" 10 "$trek" closure "$system" --json
glibc=$(nix-store -qR "$system" | grep -m1 -E -- '-glibc-[0-9.]+(-[0-9]+)?$' || true)
if [[ -n $glibc ]]; then
    run "why glibc: nix-store -q --roots" 5 sudo nix-store -q --roots "$glibc"
    run "  nix-trek why --json" 10 "$trek" why "$glibc" --json
fi
if [[ -n $old && $old != "$new" ]]; then
    run "compare two: nix store diff-closures" 5 nix store diff-closures "$old" "$new"
    run "  nix-trek compare --json" 10 "$trek" compare "$old" "$new" --json
fi
# Only with the list here: a first find would download it.
if [[ -f ${XDG_CACHE_HOME:-$HOME/.cache}/nix-trek/nixpkgs-list.tsv ]]; then
    run "search: nix search nixpkgs ripgrep" 3 nix search nixpkgs ripgrep
    run "  nix-trek find ripgrep --json" 10 "$trek" find ripgrep --json
else
    echo "  (search left out: run \`nix-trek find --update\` once to get the list)"
fi
