---
name: record-demo
description: How to record nix-trek's demo again — the README's hero GIF and feature clips, the full tour's GIF and its 1080p MP4 set to the project's own song ("Velocity and Grace"), and the social preview image — from the tapes in docs/demo/ in the dev VM, fitting the video to the song, checking every frame, and where the finished files go. Use this whenever the user asks to redo, update or re-record the demo, video, GIF, screencast or social preview, after any change that alters what the demo shows (home, installed, the pages it visits, captions), or when preparing an announcement.
---

# Recording the demo

The demo is how most people first see nix-trek: the README opens on a
short loop (`hero.tape`), "The app" has a clip for each of compare,
preview and cleanup (their own tapes), and the full tour (`demo.tape`)
makes a GIF linked under the hero and a video with music for posting. The
social preview GitHub shows for the repo comes from the hero's recording.

## What's where

| Thing | Path |
|---|---|
| the script | `docs/demo/demo.tape` (VHS, plus `Caption`, `Camera`, `Key` and `Fast` lines that `scripts/demo.py` turns into captions, camera moves, key badges and fast-forwards) |
| the song | `docs/demo/velocity-and-grace.mp3`, 73.8 s, the user's own; `demo.sh` uses it by default |
| the full tour's GIF | `docs/demo/demo.gif` (linked under the hero; no sound) |
| the hero | `docs/demo/hero.tape` → `hero.gif`: the README's first picture, an 18 s loop (home, why it's here, the cleanup question) |
| the clips | `docs/demo/{compare,preview,cleanup}.tape` → `.gif`: one feature each, in the README's "The app" |
| the recorder | `scripts/demo.sh`, run in the dev VM |
| finished MP4 and social preview | `~/Downloads/nix-trek-demo.mp4`, `~/Downloads/nix-trek-social.png` |

## 1. Update the tape for what changed

Read the tape against the app as it is now (the `see-the-app` skill, at
**172x42**, the recording's size with `FontSize 24`): every key it presses
must still land somewhere worth showing. Things that move it: a list's
order (which row `down` lands on), what home shows, a page's layout (where
the camera zooms). Camera positions are fractions of the terminal's width
and height (`Camera 0.25 0.52 1.9` = centre, zoom). Its rule: the whole
terminal whenever a key changes the screen, then in on what it shows.

A tape that reaches a cleanup stops at its question and answers `esc`. Keep it so: VHS
runs a real terminal, where `y` would delete.

## 2. Record

```sh
mkdir -p .demo-work .frames   # git-ignored
scripts/vm.sh bash -c 'DEMO_KEEP=1 scripts/demo.sh .demo-work/demo.mp4'
```

It writes `docs/demo/demo.gif` and the MP4 with the song. It takes several
minutes (the update preview step asks Nix for real), so run it in the
background. The hero and the
clips have no song and no title or end card (`--bare`), so they loop; the
hero is wider:

```sh
scripts/vm.sh bash -c 'DEMO_KEEP=1 scripts/demo.sh --tape docs/demo/hero.tape --gif docs/demo/hero.gif --bare --gif-width 960 --gif-fps 12 --social .frames/social.png .demo-work/hero.mp4'
scripts/vm.sh bash -c 'for c in compare preview cleanup; do DEMO_KEEP=1 scripts/demo.sh --tape docs/demo/$c.tape --gif docs/demo/$c.gif --bare --gif-width 800 --gif-fps 12 .demo-work/$c.mp4; done'
```

Run it in the VM's dev shell (`scripts/vm.sh bash -c`, not `--no-shell`:
it builds with cargo). GIFs are encoded with gifski, which keeps each
frame's colours (one palette for a whole clip turned the store bar's green
to olive). Clips get 12 frames a second, smoother camera moves in a few
seconds; the full tour keeps 10. Keep each GIF in reason: the hero under
about 7 MB, a clip under 3 MB, the full tour about the 13 MB it is (with
gifski it can come out bigger: lower `--gif-quality` until it fits).
Every tape records to the same `/tmp/nixtrekdemo`, and `--cut-only`
refuses a tape other than the one recorded last.

A clip opens on its page: the keys that get there go before `Show`, while
nothing is recorded. After `Show`, wait (`Sleep 0.8s`) before the first
moment: a mark set at the first visible frame has nothing to change from,
and the cut stops with "N marks in the tape, N-1 found". Don't put a `Key`
badge on the moment a `Fast` starts: both sit at the band's right and
overlap.

`DEMO_KEEP=1` keeps the raw recording, so camera, caption and
key lines can be changed and recut in seconds without recording again:

```sh
scripts/vm.sh bash -c 'DEMO_KEEP=1 scripts/demo.sh --cut-only .demo-work/demo.mp4'
```

**It must fit the song.** The MP4 lasts exactly as long as the song, so
the recording plus the title and end cards has to fit 73.8 s. If
`demo.sh` says the recording is too long, shorten the tape's `Sleep`s
(pauses on zooms first; never drop a step) and record again: a recut
can't shorten what was recorded. Don't make the MP4 silent to get round
it; the user chose this song for it.

## 3. Check every moment

Don't hand it over unwatched. Make contact sheets of the MP4 and read them
(the VM writes under the repo; move the files out):

```sh
mkdir -p .frames
scripts/vm.sh --no-shell bash -c "nix shell nixpkgs#ffmpeg -c ffmpeg -loglevel error -i .demo-work/demo.mp4 -vf 'fps=1/2.6,scale=640:-1,tile=3x3' .frames/sheet-%02d.png"
```

Check that each caption sits over the step it names, each zoom lands on
what it's about, nothing is cut or empty, the end card shows, and the
MP4 has an audio stream and is the song's length:
`ffprobe -v error -show_entries format=duration:stream=codec_type -of csv=p=0 .demo-work/demo.mp4`.

## 4. The social preview

GitHub wants 1280x640. `--social out.png` (with the hero) makes it from the
cut's first second: home, wide, with a band naming nix-trek and what it's
for, so a link's thumbnail on Discourse or Reddit says what it is
(`demo.py social`). Look at it. Only the user can set it (repo Settings → General → Social
preview); say so.

## 5. Hand over

- Put the MP4 and the social preview in `~/Downloads` under the names
  above (`nix-trek-demo.mp4`, `nix-trek-social.png`). If older ones are there, keep them under dated names
  (`nix-trek-demo-2026-12-15.mp4`); never overwrite them silently.
- Commit the tape and GIF (the `land-a-change` skill), subject like
  `README: record the demo again, for <what changed>`.
- Delete `.frames/` when done.
- Tell the user where each file is, its length, that the MP4 has the song,
  and what the social preview shows.
