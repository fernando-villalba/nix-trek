#!/usr/bin/env bash
# Records a demo from a tape. By default the full tour, docs/demo/demo.tape:
# docs/demo/demo.gif, and an MP4 too if you name where it goes. The MP4 has the demo's song,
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
#
# The README's short clips come from their own tapes, without the cards or
# the song, so they loop (the record-demo skill has each one's command):
#
#   scripts/demo.sh --tape docs/demo/hero.tape --gif docs/demo/hero.gif \
#     --bare --gif-width 960 --gif-fps 12 --social social.png
#
# --social out.png also makes GitHub's social preview, from the app's first
# second (home, wide). --gif-quality is gifski's (1-100, 80 by default).
set -euo pipefail
cd "$(dirname "$0")/.."
cut_only=""
music="$PWD/docs/demo/velocity-and-grace.mp3"
mp4=""
tape=docs/demo/demo.tape
gif=""
bare=""
social=""
music_named=""
gif_width=800
gif_fps=10
gif_quality=80
usage() { echo "usage: $0 [--cut-only] [--music song.mp3] [--tape t.tape] [--gif out.gif] [--bare] [--gif-width px] [--gif-fps n] [--gif-quality 1-100] [--social out.png] [demo.mp4]" >&2; exit 2; }
while [ $# -gt 0 ]; do
  case "$1" in
    --cut-only) cut_only=1; shift ;;
    --music) [ $# -ge 2 ] || usage; music="$2"; music_named=1; shift 2 ;;
    --tape) [ $# -ge 2 ] || usage; tape="$2"; shift 2 ;;
    --gif) [ $# -ge 2 ] || usage; gif="$2"; shift 2 ;;
    --bare) bare=1; shift ;;
    --social) [ $# -ge 2 ] || usage; social="$2"; shift 2 ;;
    --gif-width) [ $# -ge 2 ] || usage; gif_width="$2"; shift 2 ;;
    --gif-fps) [ $# -ge 2 ] || usage; gif_fps="$2"; shift 2 ;;
    --gif-quality) [ $# -ge 2 ] || usage; gif_quality="$2"; shift 2 ;;
    -*) usage ;;
    *) [ -z "$mp4" ] || usage; mp4="$1"; shift ;;
  esac
done
[ -f "$tape" ] || { echo "$0: no tape at $tape" >&2; exit 2; }
# A tape's GIF is named after it, so recutting one never writes another's.
gif=${gif:-docs/demo/$(basename "$tape" .tape).gif}
tape=$(realpath "$tape")
if [ -n "$bare" ]; then
  [ -z "$music_named" ] || { echo "$0: --bare clips have no song" >&2; exit 2; }
  music=""
else
  # Found now, not after minutes of recording.
  [ -f "$music" ] || { echo "$0: no song at $music" >&2; exit 2; }
  music=$(realpath "$music")
fi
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

  "$python" scripts/demo.py tape "$tape" "$work"
  COLORTERM=truecolor FONTCONFIG_FILE="$work/fonts.conf" PATH="$bin:$PATH" \
    nix shell nixpkgs#vhs nixpkgs#chromium nixpkgs#tmux -c vhs "$work/demo.tape"
  # VHS leaves the tape's tmux, and the app in it, running; the tapes give
  # it a socket of its own, so this stops nobody else's.
  nix shell nixpkgs#tmux -c tmux -L nixtrekdemo kill-server 2>/dev/null || true
  # Every tape records here: a recut must be of the tape recorded, and
  # only once it has been.
  echo "$tape" > "$work/recorded-tape"
else
  # Camera, caption and key lines can change; the keys pressed can't.
  recorded=$(cat "$work/recorded-tape" 2>/dev/null || true)
  [ -n "$recorded" ] || { echo "$0: no recording kept to cut: record $tape with DEMO_KEEP=1" >&2; exit 2; }
  [ "$recorded" = "$tape" ] || { echo "$0: the recording kept is of $recorded, not $tape" >&2; exit 2; }
  "$python" scripts/demo.py tape "$tape" "$work"
fi

DEMO_FONTS=$(echo "$fonts" | tr '\n ' '::') nix shell nixpkgs#ffmpeg nixpkgs#gifski -c \
  "$python" scripts/demo.py cut "$work" "$work/demo.mp4" ${music:+--music "$music"} --gif "$gif" \
  ${bare:+--bare} --gif-width "$gif_width" --gif-fps "$gif_fps" --gif-quality "$gif_quality"
if [ -n "$social" ]; then
  # A second into the app: past the title card, when there is one.
  at=1.0
  [ -n "$bare" ] || at=4.0
  nix shell nixpkgs#ffmpeg -c ffmpeg -loglevel error -y -ss "$at" -i "$work/demo.mp4" -frames:v 1 "$work/social-frame.png"
  DEMO_FONTS=$(echo "$fonts" | tr '\n ' '::') "$python" scripts/demo.py social "$work/social-frame.png" "$social"
fi
if [ -n "$mp4" ]; then
  cp "$work/demo.mp4" "$mp4"
fi
if [ -z "${DEMO_KEEP:-}" ]; then
  rm -rf "$work"
fi
ls -l "$gif" ${mp4:+"$mp4"} ${social:+"$social"}
