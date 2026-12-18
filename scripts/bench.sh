#!/usr/bin/env bash
# Times nix-trek on this machine's store: against nix-tree and nix-tree-rs
# on the same closures, and against Nix's own command for each answer.
# What the README's "Fast on big stores" tables come from.
#
#   scripts/bench.sh [--no-nix-tree]
#
# It only reads, but it builds what it measures (nix-trek, nix-tree,
# nix-tree-rs, hyperfine, jq) into the store, and asks for sudo to list
# every GC root, as gc does. Which paths it uses can be set:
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

build() { nix build --no-link --print-out-paths "$@" 2>/dev/null; }
echo "building what it measures…" >&2
trek=$(build .#default)/bin/nix-trek
rs=$(build github:Mic92/nix-tree-rs)/bin/nix-tree
hs=$(build nixpkgs#nix-tree)/bin/nix-tree
hyperfine=$(build nixpkgs#hyperfine)/bin/hyperfine
jq=$(build nixpkgs#jq.bin)/bin/jq
out=$(mktemp)
trap 'rm -f "$out"' EXIT

system=$(readlink -f "${BENCH_SYSTEM:-/run/current-system}")
drv=${BENCH_DRV:-$(nix-store -qd "$system" 2>/dev/null || true)}
[[ -e $drv ]] || drv=
links=$(ls -d /nix/var/nix/profiles/system-*-link 2>/dev/null | sort -V | tail -2)
old=${BENCH_OLD:-$(echo "$links" | head -1)}
new=${BENCH_NEW:-$(echo "$links" | tail -1)}
roots=$(sudo nix-store --gc --print-roots | grep -v '^/proc' | awk '{print $3}' |
    grep '^/nix/store' | sort -u)

echo "store: $(ls /nix/store | wc -l) paths · $(echo "$roots" | wc -l) roots ·" \
    "the system: $(nix-store -qR "$system" | wc -l) paths" \
    "${drv:+· its derivation graph: $(nix-store -qR "$drv" | wc -l) paths}"
echo "$("$trek" --version) · $(uname -sm) · $(nproc 2>/dev/null || sysctl -n hw.ncpu) cores"

# One line: the mean of `runs` runs after a warm-up, and peak memory
# (hyperfine 1.19 and later give it, as memory_usage_byte per run).
run() {
    local label=$1 runs=$2
    shift 2
    "$hyperfine" -N -i --style none --warmup 1 --runs "$runs" \
        --export-json "$out" "$(printf '%q ' "$@")" >/dev/null 2>&1
    "$jq" -r --arg l "$label" '.results[0] |
        (.summary.time_wall_clock.mean // .mean) as $s |
        (.summary.memory_peak_resident.max // (.memory_usage_byte // [] | max)) as $b |
        "  \($l + (" " * 52) | .[0:52]) \($s * 1000 | round) ms" +
        (if $b then "   \($b / 1048576 | round) MiB" else "" end)' "$out"
}

echo
echo "== the system ($system)"
((with_nix_tree)) && run "nix-tree --dot" 3 "$hs" --dot "$system"
run "nix-tree-rs --dot" 5 "$rs" --dot "$system"
run "nix-trek closure --json" 10 "$trek" closure "$system" --json
if [[ -n $drv ]]; then
    echo "== its derivation graph"
    ((with_nix_tree)) && run "nix-tree --dot" 2 "$hs" --dot "$drv"
    run "nix-tree-rs --dot" 5 "$rs" --dot "$drv"
    run "nix-trek closure --json" 10 "$trek" closure "$drv" --json
fi
echo "== every GC root"
# shellcheck disable=SC2086 # one argument per root
((with_nix_tree)) && run "nix-tree --dot <every root>" 2 "$hs" --dot $roots
# shellcheck disable=SC2086
run "nix-tree-rs --dot <every root>" 5 "$rs" --dot $roots
run "nix-trek status --json" 10 "$trek" status --json

echo
echo "== against Nix, the same question"
run "what is garbage: nix-store --gc --print-dead" 3 sudo nix-store --gc --print-dead
run "  nix-trek paths --garbage --json" 10 "$trek" paths --garbage --json
run "every path's size: nix path-info --all -s" 3 nix path-info --all -s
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
if "$trek" find ripgrep --json >/dev/null 2>&1; then
    run "search: nix search nixpkgs ripgrep" 2 nix search nixpkgs ripgrep
    run "  nix-trek find ripgrep --json" 10 "$trek" find ripgrep --json
else
    echo "  (search left out: run \`nix-trek find --update\` once to get the list)"
fi
