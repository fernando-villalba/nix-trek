---
name: record-demo
description: How to record nix-trek's demo again — the README's GIF, the 1080p MP4 set to the project's own song ("Velocity and Grace"), and the social preview image — from docs/demo/demo.tape in the dev VM, fitting the video to the song, checking every frame, and where the finished files go. Use this whenever the user asks to redo, update or re-record the demo, video, GIF, screencast or social preview, after any change that alters what the demo shows (home, installed, the pages it visits, captions), or when preparing an announcement.
---

# Recording the demo

The demo is how most people first see nix-trek: the README's GIF, a video
with music for posting, and the social preview GitHub shows for the repo.
All three come from one recording, scripted in `docs/demo/demo.tape`, so
they always agree.

## What's where

| Thing | Path |
|---|---|
| the script | `docs/demo/demo.tape` (VHS, plus `Caption`, `Camera`, `Key` and `Fast` lines that `scripts/demo.py` turns into captions, camera moves, key badges and fast-forwards) |
| the song | `docs/demo/velocity-and-grace.mp3`, 73.8 s, the user's own; `demo.sh` uses it by default |
| the GIF | `docs/demo/demo.gif` (in the README; no sound) |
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

The tape stops at the cleanup question and answers `esc`. Keep it so: VHS
runs a real terminal, where `y` would delete.

## 2. Record

```sh
mkdir -p .demo-work   # git-ignored
scripts/vm.sh bash -c 'DEMO_KEEP=1 scripts/demo.sh .demo-work/demo.mp4'
```

It writes `docs/demo/demo.gif` and the MP4 with the song. It takes several
minutes (the update preview step asks Nix for real), so run it in the
background. `DEMO_KEEP=1` keeps the raw recording, so camera, caption and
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

GitHub wants 1280x640, which is exactly the shape of the demo's wide shot
of home above the caption band (1920x960). Take it from the MP4 a moment
after the title card:

```sh
scripts/vm.sh --no-shell bash -c "nix shell nixpkgs#ffmpeg -c ffmpeg -loglevel error -y -ss 4.6 -i .demo-work/demo.mp4 -frames:v 1 -vf 'crop=1920:960:0:0,scale=1280:640:flags=lanczos' .frames/social-preview.png"
```

Look at it. Only the user can set it (repo Settings → General → Social
preview); say so.

## 5. Hand over

- Put the MP4 and the social preview in `~/Downloads` under the names
  above. If older ones are there, keep them under dated names
  (`nix-trek-demo-2026-12-15.mp4`); never overwrite them silently.
- Commit the tape and GIF (the `land-a-change` skill), subject like
  `README: record the demo again, for <what changed>`.
- Delete `.frames/` when done.
- Tell the user where each file is, its length, that the MP4 has the song,
  and what the social preview shows.
