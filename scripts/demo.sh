#!/usr/bin/env bash
# Records the README's demo from docs/demo/demo.tape: docs/demo/demo.gif,
# and an MP4 too if you name where it goes. The MP4 has the demo's song,
# docs/demo/velocity-and-grace.mp3 (--music picks another), and lasts as
# long as it.
# Run it in the dev VM, which has generations, garbage and build results to
# show:
#
#   scripts/vm.sh scripts/demo.sh [--music song.mp3] [demo.mp4]
#
# VHS records the app in tmux at twice the size it's shown, and
# scripts/demo.py edits that: camera moves, captions, keys, title and end.
# DEMO_KEEP=1 keeps the raw recording, to cut again with other camera
# moves: scripts/demo.sh --cut-only [--music song.mp3] [demo.mp4]
set -euo pipefail
cd "$(dirname "$0")/.."
cut_only=""
music="$PWD/docs/demo/velocity-and-grace.mp3"
mp4=""
usage() { echo "usage: $0 [--cut-only] [--music song.mp3] [demo.mp4]" >&2; exit 2; }
while [ $# -gt 0 ]; do
  case "$1" in
    --cut-only) cut_only=1; shift ;;
    --music) [ $# -ge 2 ] || usage; music="$2"; shift 2 ;;
    -*) usage ;;
    *) [ -z "$mp4" ] || usage; mp4="$1"; shift ;;
  esac
done
# Found now, not after minutes of recording.
[ -f "$music" ] || { echo "$0: no song at $music" >&2; exit 2; }
music=$(realpath "$music")
work=/tmp/nixtrekdemo

# JetBrains Mono, DejaVu for the symbols it doesn't have (⇄), Inter for
# the captions.
fonts=$(nix build --no-link --print-out-paths nixpkgs#jetbrains-mono nixpkgs#dejavu_fonts nixpkgs#inter)
python=$(nix build --no-link --print-out-paths --impure --expr \
  '(builtins.getFlake "nixpkgs").legacyPackages.${builtins.currentSystem}.python3.withPackages (ps: [ ps.numpy ps.pillow ])')/bin/python3

if [ -z "$cut_only" ]; then
  cargo build --release --quiet
  bin="${CARGO_TARGET_DIR:-$PWD/target}/release"
  rm -rf "$work" && mkdir -p "$work"
  cat > "$work/fonts.conf" <<EOF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
$(for f in $fonts; do echo "  <dir>$f/share/fonts</dir>"; done)
  <cachedir>$work/cache</cachedir>
</fontconfig>
EOF

  # tmux's status line only carries the marks demo.py looks for; it's cut
  # out of the video.
  cat > "$work/tmux.conf" <<'EOF'
set -g default-terminal "tmux-256color"
set -ga terminal-overrides ",*:RGB"
set -g escape-time 0
set -g status-position bottom
set -g status-style "bg=#181825,fg=#cdd6f4"
set -g status-format[0] "#{@mark}"
set -g @mark ""
EOF

  "$python" scripts/demo.py tape docs/demo/demo.tape "$work"
  COLORTERM=truecolor FONTCONFIG_FILE="$work/fonts.conf" PATH="$bin:$PATH" \
    nix shell nixpkgs#vhs nixpkgs#chromium nixpkgs#tmux -c vhs "$work/demo.tape"
else
  # Camera, caption and key lines can change; the keys pressed can't.
  "$python" scripts/demo.py tape docs/demo/demo.tape "$work"
fi

DEMO_FONTS=$(echo $fonts | tr ' ' ':') nix shell nixpkgs#ffmpeg -c \
  "$python" scripts/demo.py cut "$work" "$work/demo.mp4" ${music:+--music "$music"} --gif docs/demo/demo.gif
if [ -n "$mp4" ]; then
  cp "$work/demo.mp4" "$mp4"
fi
if [ -z "${DEMO_KEEP:-}" ]; then
  rm -rf "$work"
fi
ls -l docs/demo/demo.gif ${mp4:+"$mp4"}
