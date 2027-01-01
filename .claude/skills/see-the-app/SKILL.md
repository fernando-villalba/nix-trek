---
name: see-the-app
description: How to look at nix-trek's screens without a terminal — text snapshots and colour PNGs at any size, of any page, from the dev VM's realistic store or this machine's — and how to judge them before showing anyone. Use this whenever you change anything visible in the app (layout, colours, wording, a panel, a list's order), when you need to check what a page shows, when the user sends a screenshot and you need to reproduce it, or before claiming a UI change works.
---

# Seeing the app

The app can print its frames as text, which is how its render tests work
and how to review a change you can't watch in a terminal. A layout bug is
only found by looking: tests check words, not whether a panel is half
empty or a colour is unreadable. So look at every visible change, at every
size, in colour, **before** showing it to the user. Several times a change
has gone to the user that a single look would have caught (bars that
merged, stripes too faint to see, dead space on a tall screen).

## The quick way: scripts/shots.sh

```sh
scripts/shots.sh "<keys>" <out-dir>                    # dev VM, five sizes
scripts/shots.sh --sizes "137x41 80x24" "3,down" <dir>  # chosen sizes
scripts/shots.sh --here "" <dir>                       # this machine's store
```

It builds the working tree, presses the keys, and writes
`<keys>-<size>.txt` and (on a Mac) `<keys>-<size>.png` for each size. Use
the dev VM by default: its store has generations, garbage, build results
and a NixOS config to show; a Mac's store is nearly empty and has no
config.

Sizes to check a layout change at: **60x16, 80x24, 100x30, 137x41,
320x75** (the default). Add a tall one (200x80) when the change is about
filling space.

**Colour changes: all three terminals.** `--colors 256` draws as a
terminal without true colour does (shades computed from RGB fall back to
the plain colour there), and `--colors none` as with `NO_COLOR` (bold and
reverse only, so two parts that differ only by colour become one). People
use all three; a change that only works in true colour isn't done.
In `none` the picture has bold, dim and reverse, as a terminal shows the
app without colour: look that the selected row stands out there.

**Look at what the selection does, not only at the selection.** In
`none`, move the cursor and watch every panel: whatever it lights up in
colour (map boxes, a bar, the box a path is in) must change without
colour too. A still picture of the selected row passed while Space's map
lit nothing without colour. `what_colour_shows_every_way_of_drawing_shows`
(`tui/symbols.rs`) checks this on every page, for 256 colours, no colour
and every theme; a new way of lighting something up belongs in its walk.

**And every theme.** `--theme github-light` (or any other: `classic`,
`colorblind`, `terminal`, …; without it, auto's `github-dark`, as a
snapshot doesn't ask the terminal) draws in that theme. Every theme but `terminal`
paints its own background, so its picture is the same on any canvas;
`terminal` takes the terminal's, so shoot it on both (`--light` draws
on a light terminal's background). A colour change is done when it reads in all of them: a
shade picked for a dark theme can vanish on a light one's white.

**Before and after.** For a visible change, take the same shots of the
code before it, so the user (and you) can compare: a worktree at `HEAD`
(`git worktree add /tmp/before HEAD`, then `scripts/shots.sh` from there).
Not `git stash`: its stack is shared with every other worktree and
session, and a pop can take someone else's work.

Files are named after the keys (`""` is `home`, `/` becomes `_`), with
`-256` or `-nocolor` added for those terminals, so a second run with
other keys or colours doesn't overwrite the first.

## Keys

`NIX_TREK_KEYS` is a comma-separated list, pressed in turn: `1`–`5` (the
tabs), `down`, `up`, `enter`, `esc`, `tab`, `home`, `end`, `pagedown`,
`pageup`, `space`, any single character (`w`, `x`, `c`, `?`, `o`, `/`), and:

- `wait`: until the update page's work is done (up to ten minutes);
- `print`: print the frame now (`shots.sh` adds one at the end).

Each key waits for the config or a search to finish reading first. Nothing
is ever run in a snapshot: a cleanup confirmed there is only drawn.

## By hand

```sh
NIX_TREK_SNAPSHOT=137x41 NIX_TREK_KEYS="2,down,print" nix-trek
NIX_TREK_SNAPSHOT_COLOR=1 … | python3 scripts/shot.py out.png   # Mac only
# =256: as a 256-colour terminal; with NO_COLOR=1: as without colour
scripts/vm.sh --no-shell bash -c 'NIX_TREK_SNAPSHOT=… ~/.cache/nix-trek-dev/target/release/nix-trek'
```

Build first in the VM with `scripts/vm.sh cargo build --release -q`. In the
VM, the binary is under `~/.cache/nix-trek-dev/target`, not `target/`.

## Timing a page

`NIX_TREK_TIMINGS=1` with a snapshot prints, on stderr, when the reading
arrived and how long taking it in took, then each key and the frame
after it: a page that's slow to open, or to move the cursor on, shows
there. The Mac's store is small; the bench's store shows what a big one
costs. A frame over a few milliseconds is worth a look with macOS's
`sample <pid> 3` on a loop of it (the release profile strips symbols:
build with `CARGO_PROFILE_RELEASE_STRIP=false
CARGO_PROFILE_RELEASE_DEBUG=1` into another `CARGO_TARGET_DIR`).

The real app in a pseudo-terminal (Python's `pty`) times its first frame
and idle CPU, but answer its cursor query (`\x1b[6n`, with `\x1b[1;1R`):
unanswered, crossterm waits two seconds for it before the first frame.

## Looking at a PNG

Read it with the Read tool and `limit: 1`, which gets past the size limit
on large outputs. Then actually judge it:

- **Space:** is any panel half empty on a big screen, or cut on a small
  one? Nothing should be blank at any size.
- **Words:** cut through the middle of a word? Ellipsized where there's
  room? Saying the same thing twice?
- **Colour:** shape says what kind a thing is, colour says its state
  (green kept, yellow shared, red garbage, blue current, purple the accent
  and new). Is a new colour borrowing a meaning? Is text readable on its
  background (white on deep shades, dark on bright ones)? Does every
  colour go through the theme (`t.*`), so `NO_COLOR` turns it off? Does
  anything rely on colour alone, with no shape or word to tell it apart
  without colour?
  Tests hold the app to this: `tui/symbols.rs` walks the fixtures'
  pages and fails when a shape (◆ ● ○ ◉ ◌ ■ ▲) is drawn in a colour its
  meaning doesn't allow, or when one root or path has two colours on a
  page; help's legend test fails when a shape's colour has no swatch. A
  new shape, colour or mark goes in that test's table, the help's
  legend, and `docs/design/design.md` section 9's two tables, together.
- **The selection:** does the selected row stand out at a glance?
- **Consistency:** does it match the same thing on another page?

If the user sent a screenshot, reproduce it at their size first, then
compare after the change.

## Gotchas

- From a git worktree, `shots.sh` builds with the main checkout's dev
  shell (the worktree's `.git` names a Mac path the VM can't open) into
  `~/.cache/nix-trek-dev/target-<worktree>` in the VM, so worktrees don't
  swap binaries; remove that folder when the worktree goes. By hand,
  `scripts/vm.sh` alone fails there with "opening Git repository".
- Many pictures: one VM call per size is slow (about 2 s a run, a
  config read each). For a sweep of every page, loop over pages and
  sizes inside one `scripts/vm.sh --no-shell bash -c '…'` and write
  under the repo, then make PNGs only of what looks wrong.

- The VM can't write to the Mac's temp or scratch folders: write under the
  repo (it's shared) and move the files out, as `shots.sh` does.
- `timeout` doesn't exist on the Mac.
- The Mac's and the VM's numbers differ: say which you looked at.
- Large text output floods the context: write snapshots to files and read
  only the lines you need (`sed -n`, `cut -c`).
