# nix-trek

A query engine for Nix systems with two faces: a TUI and a CLI (`--json`,
`--watch`). The product design is `DESIGN.md`; read it before building.

## Files

- `~/repos/ai-memory/nix-trek/project.md` (private repo): live state, rules
  the user set and the release plan, shared across machines. Read it at the
  start; update and push it when a rule or the plan changes.
- `DESIGN.md`: the product. Change it when a decision changes.
- `wtf-nix.md`: the master list of Nix confusions, the tool's test corpus.
  Sessions in `~/repos/learn-nix` append to it while teaching. Keep its
  format: one `##` entry per confusion, dated, with "In fairness" where there
  is a counter-argument.

## Machines

| Machine | Use | Rules |
|---|---|---|
| `nix-trek` VM (OrbStack) | build, test, gc, delete generations, seed fake history | anything goes; sees this repo at `/mnt/mac/Users/fernandovillalba/repos/nix-trek`; run with `orb -m nix-trek` |
| Mac (plain Nix 2.35) | editing; checking the Mac build | read-only against its store; never change `nix.conf` or system Nix setup |
| Pixelbook (NixOS, x86_64, flake in `~/repos/nixos-config`) | the user's own laptop: trying nix-trek for real | **look, don't touch**: see below |
| `nix-tutorial` VM | the learner's course machine | **read-only; never gc, delete generations or install anything** |

- The `nix-trek` VM's `/etc/nixos/configuration.nix` was edited for
  development (flakes, git, sqlite, Ghostty terminfo so `less` works); the original is `configuration.nix.orig`.
- `nixos-rebuild switch` there exits 4 because `sys-kernel-debug.mount`
  can't mount in a container. Harmless; the switch still applies.

### On the Pixelbook

It's the machine the user works on, and the one the session runs on: 2
cores, 8 GB, slow disk, no VM to break instead. (No `orb` command means
you're there, not on the Mac.)

- **Never, without being asked to in so many words:** run a cleanup or gc,
  delete or switch generations, rebuild, use sudo, or edit
  `~/repos/nixos-config`. Not even to test: if something takes that, say
  what to run and let the user run it.
- Safe: anything that only reads, `cargo test`, and snapshots (a cleanup in
  one is only drawn).
- `nix run .#quick -- --flake ~/repos/nixos-config` builds much sooner than
  `nix run .`. While fixing something, `nix develop -c cargo build` and
  `~/.cache/nix-trek/target/debug/nix-trek` is sooner still.
- `scripts/check.sh --quick` before a commit; the Mac runs the rest.
- `scripts/shot.py` needs a Mac: read snapshots as text, or ask for a
  screenshot.
- What to try first, and what has never run on a real machine:
  `~/repos/ai-memory/nix-trek/project.md`.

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
  NIX_TREK_KEYS="down,enter,print" nix-trek` prints frames as text.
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

## Rules

- The tool never writes to the Nix store or its database. Reads come from
  SQLite read-only; every change goes through `nix` commands (and NixOS's
  `switch-to-configuration boot` for the boot menu). Outside the store, a
  cleanup may also `rm` links into it that you ticked; nothing else.
- Performance budgets in `DESIGN.md` are requirements, not goals.
