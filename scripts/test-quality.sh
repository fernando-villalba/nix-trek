#!/usr/bin/env bash
# How good the tests are, measured in the dev VM. Slow: run it now and
# then, not on every change.
#
#   scripts/test-quality.sh coverage          lines and functions the tests run
#   scripts/test-quality.sh mutants [N]       1 in N of trek-core's mutants (12)
#
# coverage: a summary per file, lowest first (a few minutes).
# mutants: cargo-mutants changes trek-core's code one small way at a time
# and runs the tests; a "missed" change is one no test noticed. 1 in 12 is
# about 400, an hour and a half. Results stay in the VM, in ~/test-quality.
#
# Afterwards, take away what it fetched and built:
#   scripts/vm.sh --no-shell scripts/sweep.sh <the start time it printed> --delete
set -euo pipefail
cd "$(dirname "$0")/.."

what=${1:-}
case "$what" in
  coverage | mutants) ;;
  *) sed -n 2,14p "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
shard=${2:-12}

echo "start: $(scripts/vm.sh --no-shell date +%s) (for sweep.sh)"

# - Each job builds in its own copy: the dev shell's CARGO_TARGET_DIR is
#   one folder, and parallel jobs sharing it test each other's builds.
# - The copies go on disk: the VM's /tmp is in memory, and fills.
# - llvm-cov must be the LLVM rustc was built with: the flake's own
#   nixpkgs has it as rustc.llvm.
# shellcheck disable=SC2016 # expanded in the VM, not here
scripts/vm.sh --no-shell bash -c '
  set -euo pipefail
  out=$HOME/test-quality; mkdir -p "$out/tmp"
  tools="nixpkgs#rustc.llvm nixpkgs#cargo-llvm-cov nixpkgs#cargo-mutants"
  nix shell --inputs-from . $tools -c bash -c "
    export TMPDIR=$out/tmp LLVM_COV=\$(command -v llvm-cov) LLVM_PROFDATA=\$(command -v llvm-profdata)
    case $1 in
      coverage)
        nix develop -c env -u CARGO_TARGET_DIR TMPDIR=\$TMPDIR LLVM_COV=\$LLVM_COV \
          LLVM_PROFDATA=\$LLVM_PROFDATA cargo llvm-cov --workspace --json --summary-only \
          --output-path $out/coverage.json >$out/coverage.log 2>&1
        jq -r \".data[0].totals.lines | \\\"all: \\(.percent|floor)% of \\(.count) lines\\\"\" $out/coverage.json
        jq -r \".data[0].files[] | select(.summary.lines.count > 80) | \\\"\\(.summary.lines.percent|floor)%  \\(.filename|sub(\\\".*/crates/\\\";\\\"\\\"))\\\"\" \
          $out/coverage.json | sort -n | head -15 ;;
      mutants)
        nix develop -c env -u CARGO_TARGET_DIR TMPDIR=\$TMPDIR cargo mutants -p trek-core \
          --test-workspace=true --shard 0/$2 -j 3 --timeout 240 --output $out \
          >$out/mutants.log 2>&1 || true
        tail -1 $out/mutants.log
        echo \"missed: $out/mutants.out/missed.txt\" ;;
    esac"
' _ "$what" "$shard"
