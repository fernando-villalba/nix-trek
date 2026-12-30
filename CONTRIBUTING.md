# Contributing

Thanks for looking. Bug reports, questions nix-trek should answer, and
patches are all welcome. For a big change, open an issue first so we can
agree on the shape before you write it.

Read "Start here" in [design.md](docs/design/design.md) before changing
behaviour: it says what the app shows, and why. Every document is listed in
[docs/](docs/README.md).

## Set up

Everything comes from the flake's dev shell:

```sh
nix develop
cargo run                    # the app
cargo run -- status          # the CLI
cargo test                   # unit and render tests
```

On Linux the dev shell builds into `~/.cache/nix-trek-dev/target` (unless you
set `CARGO_TARGET_DIR`), so a VM that shares the repo with its host doesn't
fight over `target/`.

`nix run .#quick` builds a release binary without link-time optimisation:
much sooner than `nix run .`, for trying a change on a slow machine.

## Checks

```sh
scripts/check.sh --quick     # before every commit
scripts/check.sh             # everything
```

`--quick` checks that the flake evaluates for every platform, then runs
`cargo fmt --check`, `cargo clippy -D warnings`, `shellcheck` on the
scripts, `scripts/check-docs.py` (every link and path in the docs leads
somewhere) and the tests. The full run adds the sandboxed `nix build` (plain
`nix flake check` does the same build) and the live-store tests, which
compare nix-trek's answers with Nix's own on your machine's real store:
for example, nix-trek's garbage must be exactly what `nix-store --gc
--print-dead` lists (while no other Nix command runs: the temporary roots
a running one holds can't be read by a normal user). The live tests it
runs on your machine only read. The NixOS-only ones, which read a config
and can add to the store, run only in a VM (below). CI runs `--quick`,
the `nix build` and the live-store tests on Linux on every push. macOS
runs the same check in a workflow of its own, on each push that changes
the package's sources, daily and by hand (`gh workflow run macos.yml`):
GitHub often has no Mac free, and a job that gets none would turn the
Linux run red with nothing wrong.

## A VM for the destructive parts

Some things can only be tested by doing them: a cleanup, deleting
generations, the boot menu. Don't do that on a machine you use. A
throwaway NixOS VM that can see the repo is enough.

`scripts/vm.sh <command>` runs a command in such a VM, in the repo, inside
the dev shell. It's written for [OrbStack](https://orbstack.dev) on a Mac,
with a NixOS machine called `nix-trek` (`VM=name` picks another), which
sees the Mac's files under `/mnt/mac`. `scripts/check.sh` runs the NixOS-only
live tests there when it finds one. `scripts/seed.sh`, run inside the VM,
gives a fresh store some history: generations, `result` links, garbage. After a
test that builds things there, `scripts/sweep.sh <since>` deletes only the
garbage registered since then, so the seeded history stays.

Without a Mac, any NixOS VM or container with the repo mounted does the
same job: run `nix develop -c cargo test --release -- --ignored` in it for
the live tests. Without a VM, `scripts/check.sh --here` and the tests in
CI cover everything but those.

## Seeing the app without a terminal

The app can print its frames as text, which is how the render tests work
and how to review a layout change:

```sh
NIX_TREK_SNAPSHOT=120x40 NIX_TREK_KEYS="down,enter,print" cargo run
```

Each key in `NIX_TREK_KEYS` is pressed in turn; `print` prints a frame, and
`wait` waits for the update page to finish its work. Nothing is ever run in
a snapshot: a cleanup confirmed there is only drawn.
`NIX_TREK_TIMINGS=1` prints how long each phase took; in a snapshot, also
each key and the frame after it, which is how to time a page.

On a Mac, `NIX_TREK_SNAPSHOT_COLOR=1` and `scripts/shot.py out.png` turn
the last frame into a picture (`=256` draws as a terminal without true
colour; with `NO_COLOR=1`, as one without colour). `scripts/shots.sh`
does all of it, in the dev VM by default, at the five sizes a layout
change is checked at (60x16, 80x24, 100x30, 137x41 and 320x75):

```sh
scripts/shots.sh "3,down" /tmp/shots              # text and PNGs, each size
scripts/shots.sh --colors none "" /tmp/shots      # also 256, truecolor
```

## Speed

Speed is the point, and [design.md](docs/design/design.md)'s budgets are requirements: a change
that makes nix-trek slower needs a reason that's worth it (a smaller
binary isn't). Two measures:

```sh
cargo run --release -p trek-core --example bench -- 100000   # a synthetic 100k-path store
scripts/bench.sh [--no-nix-tree]   # this store (Linux): against nix-tree, nix-tree-rs and Nix
```

`scripts/bench.sh` is where the tables in
[docs/benchmarks.md](docs/benchmarks.md) come from; run it in a VM with a
big store (`BENCH_SYSTEM`, `BENCH_DRV`, `BENCH_OLD` and `BENCH_NEW` pick
what it reads) and update the numbers there, and the README's one-line
"fast" claim, when they move.

## The README's demo

The README opens on `docs/demo/hero.gif`, a short loop; "The app" has a
clip for each of compare, preview and cleanup; and the full tour,
`docs/demo/demo.gif` and an MP4 with its song, is linked under the hero.
Each comes from a script in `docs/demo/*.tape`, recorded with
[VHS](https://github.com/charmbracelet/vhs); then `scripts/demo.py` edits
it: the tape's `Caption`, `Camera`, `Key` and `Fast` lines become captions,
camera moves, key badges and fast-forwards (the full tour also gets a title
and an end card; the clips, `--bare`, don't, so they loop). The
camera shows the whole terminal whenever a key changes the screen, and
only then moves in on what it shows. After a change to what it
shows, record it again in the VM, which has generations, garbage and build
results to show (name a file to get a 1080p MP4 too, set to the demo's
song, `docs/demo/velocity-and-grace.mp3`, and exactly as long; `--music`
picks another):

```sh
scripts/vm.sh scripts/demo.sh [--music song.mp3] [demo.mp4]
```

The hero and the clips have their own commands in the `record-demo` skill
(`.claude/skills/record-demo/SKILL.md`).

The recording, with the title and end cards, has to fit the song: if
`demo.sh` says it's too long, shorten the tape's `Sleep`s.

To try other camera moves or captions without recording again, run it
once with `DEMO_KEEP=1`, edit only those lines, then
`scripts/demo.sh --cut-only`.

A tape that reaches a cleanup stops at its question and answers esc. Keep it that way:
VHS runs a real terminal, where `y` would delete.

## How the code is laid out

[architecture.md](docs/design/architecture.md) has the ideas the code rests on and a
map of every module; in short:

| Path | What |
|---|---|
| `crates/trek-core` | the engine: store graph, roots, analysis, JSON documents (`report.rs`) |
| `crates/nix-trek` | the binary: CLI text (`cli.rs`), settings, the TUI (`tui/`) |
| `crates/nix-trek/src/tui/tests.rs` | the app's tests: keys, pages and render snapshots (`render(&mut a, w, h)`) |
| `crates/*/tests/live_*.rs` | the live-store tests, ignored by default |
| `crates/trek-core/examples/bench.rs` | `cargo run --release -p trek-core --example bench -- 100000` |
| `docs/json.md` | the JSON contract |
| `docs/design/` | the design, the architecture and the roadmap |

The rules that keep it that way:

- **The engine decides, the faces lay out.** What to show, what counts and
  what a number means belong in `trek-core`. The TUI and the CLI only
  arrange it. If you're computing something in `tui/` or `cli.rs` that the
  other face would need too, move it to `trek-core`.
- **Search before you write.** A helper for names, sizes, versions or
  generations probably exists already.
- **One change, every face.** A change to what nix-trek says lands in the
  engine, the TUI, the CLI's text, its piped columns, `--json` and
  `docs/json.md`, in the same commit. Layout, keys and colours are the
  TUI's alone.
- **JSON is a public contract.** Add fields freely. Renaming or removing
  one means bumping `schema`. JSON carries the engine's results whole, not
  fields copied one by one.
- **nix-trek never writes to the Nix store or its database.** It reads the
  database read-only; every change goes through `nix` commands (and NixOS's
  `switch-to-configuration boot` for the boot menu). Outside the store, a
  cleanup may only `rm` links into it that the user ticked.
- **The performance budgets in [design.md, section 11](docs/design/design.md#11-performance) are requirements.**
- **Update [design.md](docs/design/design.md) in the same commit** when a decision changes: say
  how it is now, over what it was (git keeps the history).

## Commits

One logical change per commit. The subject is `Area: imperative summary`,
60 characters at most, with no full stop (`scripts/check.sh` checks the
commits you haven't pushed).

After a blank line, the body says what was wrong, why, what changed and
how it was tested. A real one:

```
Rows: fold rows cut at a word

Symptom: at 60x16 the compare page read "▸ and 1 package rebuilt at
t…same version: 9.4 KiB new".
Cause: the rebuilt and "more store changes" fold rows were cut with
ellipsize, through a word's middle.
Change: both use format::cut_words: "… the same version: 9.4 KiB…".
Tests: check.sh --quick; compare 3 → 7 at 60x16 in the VM.
```

## AI agents

`CLAUDE.md` holds these rules for coding agents, and `.claude/skills/` the
workflows above as skills (designing a feature, landing a change, seeing
the app, checking numbers against Nix, recording the demo, cutting a
release), plus one more rule: an agent works only on a dev VM or with
read-only commands, and never runs a cleanup, gc, sudo or a rebuild on
somebody's own machine unless asked to in so many words.
