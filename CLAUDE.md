# nix-trek

A query engine for Nix systems with two faces: a TUI and a CLI (`--json`,
`--watch`). The product design is `docs/design/design.md`; read its "Start
here" before building. `CONTRIBUTING.md` has the same rules for people,
and `docs/README.md` lists every document.

## Files

- `docs/design/design.md`: the product as it is now, and why. When a decision
  changes, overwrite what it says, in the same commit: no dates, no "was
  X until …", no progress notes (git keeps the history); a rejected
  alternative stays only as one clause of why, so nobody proposes it
  again.
- `docs/json.md`: the JSON contract.
- `docs/design/roadmap.md`: what isn't built, open questions, and ideas
  dropped with why. A whole feature dropped goes there; a rejected way of
  doing something that is built stays a clause in `design.md`. Once an
  idea is built, take it out.
- `docs/design/architecture.md`: the ideas the code rests on and where
  each part lives. Read it before changing the engine; change it when one of
  those ideas changes.

## Skills: how the repeated work is done

`.claude/skills/` holds this repo's workflows. Use the matching one for its
task, every time, rather than working from memory:

- `design-a-feature`: a new feature or visible change, from mockup to
  merge, checked against `docs/design/design.md`'s "Design rules".
- `land-a-change`: committing, pushing, merging, watching CI.
- `see-the-app`: snapshots and screenshots of the app, at every size and
  colour mode, before showing a visible change.
- `check-against-nix`: proving a number with Nix's own commands, safely.
- `run-agent-lanes`: many agents at once (a sweep, an audit, a broad
  refactor): lanes by files, a judge per wave, merging commit by commit.
- `record-demo`: the README's GIF, the video with its song, the social
  preview.
- `cut-a-release`: the changelog, the version and a doc audit, then
  `scripts/release.sh` tags locally; pushing is the user's word.

Improve them as you go: when a skill led you wrong, left something out, or
a better way turned up, fix the skill (and its scripts) in the same piece
of work, so the next session starts from it.

## Where to run things

- **A dev VM**, if you have one: anything goes. Build, test, gc, delete
  generations. `scripts/vm.sh <cmd>` runs a command in one (it expects an
  OrbStack VM called `nix-trek` on a Mac; `VM=name` picks another).
  `scripts/seed.sh` (VM only) adds generations, results and garbage paths.
- **Any other machine is somebody's own: look, don't touch.**
  - Never, without being asked to in so many words: run a cleanup or gc,
    delete or switch generations, rebuild, use sudo, or edit Nix's settings
    or a NixOS config. Not even to test: if something takes that, say what
    to run and let the user run it.
  - Safe: anything that only reads, `cargo test`, and snapshots (a cleanup
    in one is only drawn).
- `nix run .#quick` builds much sooner than `nix run .`. While fixing
  something, `nix develop -c cargo build` is sooner still.
- `scripts/shot.py` needs a Mac: elsewhere read snapshots as text.

## Working on the code

- `nix develop` gives the toolchain. On Linux, builds go to
  `~/.cache/nix-trek-dev/target` (unless `CARGO_TARGET_DIR` is set), so a VM
  sharing the repo doesn't fight the host's `target/`.
- `scripts/check.sh` runs everything: the rules a script can check
  (`scripts/check-rules.sh`: commit subjects, no builds in the app's
  cache), the flake, fmt, clippy `-D warnings`,
  shellcheck on `scripts/`, the docs' links (`scripts/check-docs.py`: a
  moved or renamed file breaks the check), unit and render tests, the
  sandboxed package build, and the live-store
  tests (nix-trek's garbage set must equal `nix-store --gc --print-dead`),
  here and in the VM if there is one. `--quick` leaves out the slow ones;
  `--here` leaves out the VM. Run it before committing.
- See the app without a terminal:
  `NIX_TREK_SNAPSHOT=120x40 NIX_TREK_KEYS="down,enter,print" nix-trek`
  prints frames as text; keys, colour PNGs and the sizes to check are in
  the `see-the-app` skill. `NIX_TREK_TIMINGS=1` prints phase timings.
- Benchmark: `cargo run --release -p trek-core --example bench -- 100000`.
- How good the tests are, now and then (slow, dev VM):
  `scripts/test-quality.sh coverage` or `mutants`.
- Layout: `crates/trek-core` (the engine) and `crates/nix-trek` (CLI and
  TUI); `docs/design/architecture.md` maps both. Every number the TUI
  shows must come from trek-core.
- JSON is a public contract (`docs/json.md`): add fields freely, but
  renaming or removing one means bumping `schema`.

## Architecture

- **The engine decides, the faces lay out.** What to show, what counts,
  what a number means: `trek-core`. The TUI and the CLI only arrange it.
  If you're computing something in `tui/` or `cli.rs` that the other face
  would need too, it belongs in `trek-core`.
- **Search before you write.** A helper for names, sizes, versions or
  generations probably exists: `rg` for it first, and reuse or extend it.
- **JSON carries the engine's results whole**, not fields copied one by
  one; where a document must pick, a test checks it misses nothing (see
  `compare_json_carries_all_the_engine_says`).
- **One change, every face.** A change to what nix-trek says lands in the
  engine, the TUI, the CLI's text, its piped columns, `--json` and
  `docs/json.md`, in the same commit. Layout, keys and colours are the
  TUI's alone.

## Rules

- The tool never writes to the Nix store or its database. Reads come from
  SQLite read-only; every change goes through `nix` commands (and NixOS's
  `switch-to-configuration boot` for the boot menu). Outside the store, a
  cleanup may also `rm` links into it that you ticked; nothing else.
- Performance budgets in `docs/design/design.md` are requirements, not goals.
- If the right fix is blocked (a rule, a permission, a decision that is
  the user's), stop and say what's blocked and why; never ship a
  workaround in its place. Otherwise finish the whole job unasked.
- Comments say why the code is the way it is now: no dates, no "until"
  or "used to" (git keeps the history), nothing the code already says,
  and no comment excusing a workaround: fix it, or name the outside
  constraint (a Nix or OS behaviour) that forces it.
- Commit messages: `Area: imperative summary` (60 characters at most), a
  blank line, then what was wrong, why, what changed and how it was tested.
- **Clean up after yourself, as you go.** Everything you make to do the
  work (build folders and `CARGO_TARGET_DIR`s, worktrees, branches, temp
  files and scripts, VM files, programs left running) is yours to
  remove once it's done, here and in the dev VM. Keep a list as you make
  them; before saying a job is done, go through it, remove what's
  provably yours and no longer needed, and say what you removed and what
  you left (and why). Builds go under `~/.cache/nix-trek-dev/`, never in
  `~/.cache/nix-trek` (the app's own; `scripts/check-rules.sh` fails on
  one there).
- **nix-trek leaves nothing behind it doesn't need** (design rule 12).
  Anything new it writes: a fixed name, no version in the name (it goes
  inside, and a mismatch is written over), a reason to be read again,
  and the code that removes it once nothing will; never in a place the
  user didn't give it; never deleting what they made. Tests write
  nothing outside the temporary folder.
