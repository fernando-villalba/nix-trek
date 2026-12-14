#!/usr/bin/env bash
# Records the README's demo from docs/demo.tape with VHS: docs/demo.gif,
# and an MP4 too if you name where it goes. Run it in the dev VM, which has
# generations, garbage and build results to show:
#
#   scripts/vm.sh scripts/demo.sh [demo.mp4]
#
# nix-trek runs inside tmux, whose status line holds the captions: each
# `Caption "..."` line of the tape becomes keystrokes to tmux, typed while
# the recording is hidden, so a caption changes exactly where it's written.
set -euo pipefail
cd "$(dirname "$0")/.."
mp4="${1:-}"

cargo build --release --quiet
bin="${CARGO_TARGET_DIR:-$PWD/target}/release"

work=/tmp/nixtrekdemo
rm -rf "$work" && mkdir -p "$work"

# JetBrains Mono, and DejaVu for the symbols it doesn't have (⇄).
fonts=$(nix build --no-link --print-out-paths nixpkgs#jetbrains-mono nixpkgs#dejavu_fonts)
cat > "$work/fonts.conf" <<EOF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
$(for f in $fonts; do echo "  <dir>$f/share/fonts</dir>"; done)
  <cachedir>$work/cache</cachedir>
</fontconfig>
EOF

# The caption strip: two lines at the bottom, the caption centred on the
# second, in the theme's colours.
cat > "$work/tmux.conf" <<'EOF'
set -g default-terminal "tmux-256color"
set -ga terminal-overrides ",*:RGB"
set -g escape-time 0
set -g status-position bottom
set -g status 2
set -g status-style "bg=#181825,fg=#cdd6f4"
set -g status-format[0] ""
set -g status-format[1] "#[align=centre,bold]#{@cap}"
set -g @cap ""
EOF

# `Caption "text"` -> hidden: prefix, the command prompt, set the caption.
sed -E 's/^Caption "(.*)"$/Hide\nCtrl+B\nType@1ms ":"\nType@1ms `set -g @cap "\1"`\nEnter\nSleep 0.2s\nShow/' \
  docs/demo.tape > "$work/demo.tape"

COLORTERM=truecolor FONTCONFIG_FILE="$work/fonts.conf" PATH="$bin:$PATH" \
  nix shell nixpkgs#vhs nixpkgs#chromium nixpkgs#tmux -c vhs "$work/demo.tape"

nix shell nixpkgs#ffmpeg -c ffmpeg -v error -y -i "$work/demo.mp4" \
  -filter_complex "[0:v]fps=15,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=none" \
  docs/demo.gif
if [ -n "$mp4" ]; then
  cp "$work/demo.mp4" "$mp4"
fi
rm -rf "$work"
ls -l docs/demo.gif ${mp4:+"$mp4"}
