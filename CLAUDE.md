# nix-trek

A query engine for Nix systems with two faces: a TUI and a CLI (`--json`,
`--watch`). The product design is `DESIGN.md`; read it before building.

## Files

- `DESIGN.md`: the product. Change it when a decision changes.
- Private notes, if they're on this machine: `~/repos/ai-memory/nix-trek/`.
  Read `project.md` there at the start: live state, rules and machines.

## Where to run things

- **The dev VM** (`nix-trek`, OrbStack, on a Mac): anything goes. Build,
  test, gc, delete generations. `scripts/vm.sh <cmd>` runs there.
- **Any other machine is somebody's own: look, don't touch.** No `orb`
  command means you're on one, or on the Mac without its VM.
  - Never, without being asked to in so many words: run a cleanup or gc,
    delete or switch generations, rebuild, use sudo, or edit Nix's settings
    or a NixOS config. Not even to test: if something takes that, say what
    to run and let the user run it.
  - Safe: anything that only reads, `cargo test`, and snapshots (a cleanup
    in one is only drawn).
- `nix run .#quick` builds much sooner than `nix run .`. While fixing
  something, `nix develop -c cargo build` is sooner still.
- `scripts/check.sh --quick` before a commit where there's no VM; a Mac with
  one runs the rest.
- `scripts/shot.py` needs a Mac: elsewhere read snapshots as text, or ask
  for a screenshot.

## Working on the code

- `nix develop` gives the toolchain (Mac and VM). In the VM, builds go to
  `~/.cache/nix-trek/target` so they don't fight the Mac's `target/`.
- `scripts/check.sh` runs everything: fmt, clippy `-D warnings`, unit and
  render tests, and the live-store tests (nix-trek's garbage set must equal
  `nix-store --gc --print-dead`) on the Mac and in the VM. Run it before
  committing. (`--quick` leaves out the slow ones.)
- `scripts/vm.sh <cmd>` runs a command in the VM inside the dev shell;
  `scripts/seed.sh` (VM only) adds generations, results and garbage paths.
- See the app without a terminal: `NIX_TREK_SNAPSHOT=120x40
  NIX_TREK_KEYS="down,enter,print" nix-trek` prints frames as text
  (`wait`: until the update page's work is done).
  `NIX_TREK_TIMINGS=1` prints phase timings. Add `NIX_TREK_SNAPSHOT_COLOR=1`
  (`y` on the cleanup question only draws it there: nothing is deleted)
  and pipe to `scripts/shot.py out.png` to see it in colour; look at any
  layout change at 60x16, 80x24, 100x30, 137x41 and 320x75.
- Benchmark: `cargo run --release -p trek-core --example bench -- 100000`.
- Layout: `crates/trek-core` (engine: store, roots, analysis, JSON
  documents in `report.rs`) and `crates/nix-trek` (CLI text, settings,
  TUI in `tui/`). Every number the TUI shows must come from trek-core.
- JSON is a public contract (`docs/json.md`): add fields freely. Once
  public, renaming or removing one means bumping `schema`; until then
  nobody depends on it.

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
- Performance budgets in `DESIGN.md` are requirements, not goals.
