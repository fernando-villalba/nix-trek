#!/usr/bin/env bash
# The mechanical half of a release (the cut-a-release skill does the
# judgement: the changelog and the version). Sets the version everywhere,
# runs every check, commits "Release: X.Y.Z" and makes the annotated tag,
# then stops: nothing leaves this machine. It prints the two commands that
# publish it.
#
#   scripts/release.sh 0.2.0     # CHANGELOG.md must have "## [0.2.0] - <date>"
set -euo pipefail

die() { echo "release: $*" >&2; exit 1; }

# A release's changelog entry, from its heading to the next release's.
notes() {
  awk -v h="## [$1]" '
    index($0, h) == 1 { on = 1; next }
    on && /^## \[/ { exit }
    on { print }' CHANGELOG.md
}

cd "$(git rev-parse --show-toplevel)"
if [[ ${1:-} == --notes ]]; then
  notes "${2:?usage: scripts/release.sh --notes X.Y.Z}"
  exit
fi
v=${1:-}
[[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "usage: scripts/release.sh X.Y.Z (or --notes X.Y.Z)"

# From main, on top of GitHub's: commits not pushed yet (docs naming the
# new tag, say) go out with the tag, and the full check below covers them.
# Nothing changed but the changelog the skill wrote.
[[ $(git branch --show-current) == main ]] || die "not on main"
git fetch -q origin main
git merge-base --is-ancestor origin/main HEAD ||
  die "main is behind or apart from origin/main: pull first"
dirty=$(git status --porcelain | grep -v ' CHANGELOG.md$' || true)
[[ -z $dirty ]] || die "uncommitted changes besides CHANGELOG.md:
$dirty"
! git rev-parse -q --verify "refs/tags/v$v" >/dev/null || die "v$v is tagged already"

entry=$(notes "$v")
[[ -n ${entry//[[:space:]]/} ]] || die "CHANGELOG.md has no \"## [$v]\" entry"

old=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
echo "== $old -> $v"
sed -i.bak "s/^version = \"$old\"/version = \"$v\"/" Cargo.toml
sed -i.bak "s/trek-core = { version = \"$old\"/trek-core = { version = \"$v\"/" \
  crates/nix-trek/Cargo.toml
# The install lines name the release they install.
sed -i.bak "s#nix-trek/v$old#nix-trek/v$v#g" README.md docs/install.md
rm -f Cargo.toml.bak crates/nix-trek/Cargo.toml.bak README.md.bak docs/install.md.bak
nix develop -c cargo update -q --workspace 2>&1 | grep -v "Git tree" || true

echo "== checks (the full run)"
scripts/check.sh

git add Cargo.toml Cargo.lock crates/nix-trek/Cargo.toml README.md docs/install.md CHANGELOG.md
git commit -q -m "Release: $v" -m "$entry"
git tag -a "v$v" -F - <<<"nix-trek $v
$entry"
echo
echo "Tagged v$v on $(git rev-parse --short HEAD). Nothing is pushed. To publish:"
echo "  git push origin main v$v"
echo "  scripts/release.sh --notes $v | gh release create v$v --title 'nix-trek $v' --notes-file -"
