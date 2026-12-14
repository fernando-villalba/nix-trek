#!/usr/bin/env bash
# Records docs/demo.gif from docs/demo.tape with VHS. Run it in the dev VM,
# which has generations, garbage and build results to show:
#
#   scripts/vm.sh scripts/demo.sh
#
# It builds nix-trek first, and gives VHS's browser a monospace font.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --quiet
bin="${CARGO_TARGET_DIR:-$PWD/target}/release"

# JetBrains Mono, and DejaVu for the symbols it doesn't have (⇄).
fonts=$(nix build --no-link --print-out-paths nixpkgs#jetbrains-mono nixpkgs#dejavu_fonts)
conf=$(mktemp -d)
cat > "$conf/fonts.conf" <<EOF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
$(for f in $fonts; do echo "  <dir>$f/share/fonts</dir>"; done)
  <cachedir>$conf/cache</cachedir>
</fontconfig>
EOF

FONTCONFIG_FILE="$conf/fonts.conf" PATH="$bin:$PATH" \
  nix shell nixpkgs#vhs nixpkgs#chromium -c vhs docs/demo.tape
rm -rf "$conf"
