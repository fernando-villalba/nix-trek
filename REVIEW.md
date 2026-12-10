# Iteration 1: review guide

On `main`. What was built, how to try it, where to look, and what
is deliberately not done yet. Delete this file once reviewed.

## Try it (5 minutes)

On the Mac:

```sh
cd ~/repos/nix-trek
nix develop                         # first time: downloads the Rust toolchain
cargo run --release                 # the app; ? for help, q to quit
cargo run --release -- status       # the same overview as text
cargo run --release -- roots
cargo run --release -- impact python3 --json
```

On the NixOS dev VM (more interesting: system generations, a pending
reboot, seeded profile history, build results, a dev shell):

```sh
orb -m nix-trek                     # a shell in the VM
cd /mnt/mac/Users/fernandovillalba/repos/nix-trek
nix develop --command cargo run --release
nix develop --command cargo run --release -- roots --sudo   # names running programs
```

Things worth trying in the app:

0. **Home** (**1**): the map of the store, what each generation changed, and
   the machine's status. **↓** walks through it, **⏎** shows more. Resize
   the terminal: it shows more or less, never empty space. **?** on any
   page explains it, and Nix, with your numbers.
1. **Space** (**3**): the rows add up to the store total (footer says so).
2. **⏎ on "system generations"**, then **f** on a generation: the list of
   exactly what removing it would free. Generation 2 on the VM frees 2 MiB
   of its 998 MiB closure; the inspector says why.
3. **⏎ on any path** in that list: what it needs; **w**: why it is here. The
   trail at the top is your trek. **esc** walks back.
4. **2**: your generations. **3**, then "every root" at the bottom: sorted by what it frees alone, with a bar of what it
   frees alone (▓) against what it shares (░). At the bottom (**G**), the
   sharing map: shared space grouped by exactly which roots keep it. The
   cursor on a root marks its groups with ▸; **⏎** on a group opens its
   roots and paths. `nix-trek shared` prints the same.
5. **w** on anything: why it's here (its roots, the shortest route, its
   users). **⏎**: what it needs, with what only each dependency brings in.
   **f** on a root: what removing it frees. **/**: search the whole store by name.
6. **c** opens the Nix commands for here: the selection's why, needs,
   size and roots, the page's own command, and the nix-trek equivalent.
   ↑↓ choose (each is explained below the list), **c** copies. **y** copies a path.
   The key bar only lists keys that work on the selected row.
7. **s** (VM): re-reads roots with sudo; "(in use)" becomes "(in use by
   bash)".
8. Build something in another terminal (`nix build nixpkgs#hello -o
   /tmp/r`): the app refreshes by itself within ~2 seconds.

Everything at once: `scripts/check.sh` (format, lints, all tests on the Mac
and the VM, including the checks against Nix itself).

## What to look at in the code

Read in this order; each file opens with what it does and why.

| File | What it decides |
|---|---|
| `crates/trek-core/src/analysis.rs` | the accounting: garbage / only / shared, frees alone, impact |
| `crates/trek-core/src/graph.rs` | the graph and the dominator algorithm (tested against brute force) |
| `crates/trek-core/src/store.rs` | reading the database read-only; the `nix path-info` fallback |
| `crates/trek-core/src/roots.rs` | GC roots: parsing both Nix versions' formats, kinds, attribution |
| `crates/trek-core/src/report.rs` | the JSON documents: the public contract |
| `crates/nix-trek/src/tui/ui.rs` | everything you see on screen |
| `crates/trek-core/tests/live_store.rs` | the tests that compare nix-trek's answers with Nix's |

## How correct is it?

- **Garbage paths match Nix exactly.** nix-trek's garbage set equals `nix-store
  --gc --print-dead` path for path, on macOS (Nix 2.35) and NixOS (Nix
  2.31). That required modelling gc's `keep-derivations` and
  `keep-outputs` rules, not just references.
- **Both data sources agree.** Reading the database and reading `nix
  path-info --all --json` give the same paths, sizes, references and
  derivers.
- **"Frees alone" is checked** against a brute-force definition on 200
  random graphs, and against hand-worked fixtures.
- **The screen renders at ~460 terminal sizes** without panicking (a test).

## Performance (budgets from DESIGN.md section 11)

| | Budget | Measured |
|---|---|---|
| engine on a 100,000-path store | < 300 ms | 87 ms read + 68 ms analysis |
| memory at 100,000 paths | < 50 MiB | 37 MiB |
| idle CPU in the app | 0% | 0.12 s over 15 s, nearly all the first load |
| binary | < 5 MiB | 1.4 MiB |

The one slow part is Nix's: listing GC roots takes ~300 ms on the Mac (the
daemon scans running processes) and ~40 ms on the VM. The app draws first
and fills in.

## ChatGPT's review: what I took and what I didn't

Agreed, and changed (design and code):

| Point | What changed |
|---|---|
| Define the accounting precisely | new DESIGN.md section 3: entities, three kinds of relationship, exact size definitions |
| GC impact ≠ configuration impact | impact is always labelled *estimate, GC only*; config impact is a separate future number |
| Hard links need three numbers | logical / allocated / reclaimable defined; only logical shown, with a limit when the store is optimised |
| "BUILD minus RUN is garbage" is wrong | it was. Now "build-only: N still live, M garbage" |
| Provenance is a set, with confidence | packages view redesigned around origins |
| Root attribution: known / inferred / unknown | implemented (JSON `attribution`, and the inspector says "kind guessed from its name") |
| Root snapshots go stale | every read is timestamped; the header says "read 2 minutes ago" |
| Watch more than the database | the watcher fingerprints roots, profiles and `/run/current-system` too; verified: a new `result` link triggers a refresh with no DB change |
| Remote stores answer a different question | now a separate "closure inspection" mode, not a degraded local one |
| A cache miss isn't proof of a local build | update preview reworded: available / not found / not checked |
| Add `impact` to the first milestone | built |
| Make the answers correct before the screens | the live tests against Nix came first |
| Search, package history, why-missing, configured/current/booted, closure compare | in the roadmap (DESIGN.md section 17) |

Disagreed, or only partly:

- **"Every GC root needs its own edge from the super-root."** Dominance is
  per node, so parallel edges to the same path change nothing in the
  maths. What matters is the unit you report, and nix-trek reports a
  *holder*: every link to the same path, with "2 links: removing one alone
  frees nothing" said on screen. Per-link edges would not fix anything that
  was broken.
- **"The performance targets are premature."** You asked for a fast, lean
  tool, and measuring was cheap. A synthetic 100k-path store showed one
  real problem (memory 60 MiB); one focused fix got it to 37 MiB without
  hurting the code. The budgets stay.
- **"Don't build the TUI first."** Agreed on the principle, so the engine
  was verified against Nix before the screens were built. But you wanted to
  see how it looks, so a first TUI is in this round.
- **An `e` key to explain each command.** Done differently since: `c`
  opens a dialog that explains the command part by part, and `c` again
  copies it.

## Found while building, and added to `wtf-nix.md`

- `nix-store --gc --print-roots` **deletes stale links** while "printing".
- `nix path-info --json` **has had three shapes**; 2.35 warns the default
  will become an error.
- `--print-dead` **lists stray files** in `/nix/store` that are not store
  paths at all.

## Not done yet (on purpose)

- Store browser, generations view, packages with origins, the `:` palette,
  search. (DESIGN.md section 17 has the order.)
- Mouse support (it stops the terminal's own text selection; your call).
- Allocated disk size with hard links counted once.
- A non-default store directory (`/nix/store` is assumed; the database
  path is configurable).
- The panda.

## Fresh-context review, and what was fixed

An agent with no stake in the code reviewed it on both machines, with
instructions to reproduce everything it reported. It found 16 problems.
All 16 are fixed, each with its reproduction re-run afterwards.

| # | Severity | Problem | Fix |
|---|---|---|---|
| 1 | critical | with `keep-outputs` on, every root "freed" 0 B: an output and its `.drv` point at each other, and the check mistook that loop for another root | a root is free when every live referrer is reached *through* it (dominator check); unit test, and verified on the VM with the daemon's `keep-outputs` really on: garbage set still equals Nix's, generations free their own share |
| 2 | critical | if `--print-roots` failed, the CLI reported the whole store as garbage | `roots` and `impact` now fail with `roots_unavailable`; `status` warns on stderr and in JSON, exit 1 |
| 3 | important | when sudo expired in the app, the next refresh showed everything garbage | a failed refresh keeps the last reading; sudo falls back to normal-user mode (tested with a fake sudo) |
| 4 | important | gc settings were read from the user's config; the daemon's are what count | settings read with the user's config and `NIX_CONFIG` removed when gc runs in the daemon |
| 5 | important | `nix-trek roots \| head` panicked on the closed pipe | default SIGPIPE behaviour, like any Unix tool |
| 6 | important | "a reboot would change the kernel" fired after every switch | warns only when kernel, initrd or modules differ; otherwise "booted 2, no reboot needed" |
| 7 | important | deleting a `result` link didn't trigger a refresh; listing roots caused one spurious refresh | watcher follows where `gcroots/auto` links point; fingerprint taken after each load |
| 8 | minor | `--db` paths containing `#` or `?` failed | percent-encoded in the SQLite URI |
| 9 | minor | a missing `--db` silently read the default store instead | an explicitly chosen database never falls back |
| 10 | minor | usage errors ignored `--json` | usage errors are JSON too |
| 11 | minor | a root link name could inject terminal escape codes | control characters are replaced before printing |
| 12 | minor | a holder's advice came from an arbitrary link | uses the most telling link, as the description does |
| 13 | minor | a build result pointing at a profile path made "build results" vanish from the overview | each link counts for its own kind |
| 14 | minor | `db = "/tmp/a #b"` in the config file was cut at `#` | quoted values end at the closing quote |
| 15 | minor | `nix profile wipe-history` suggested for profiles it doesn't apply to | advice per profile: yours, someone else's, Home Manager |
| 16 | minor | design promised "running as root" and a limits note in the header | both built |

It also confirmed, among other things: the breakdown adds up exactly on
both machines, both data sources agree, the only elevated command is
`nix-store --gc --print-roots`, displayed commands are safely quoted, and
the app renders from 1×1 to 300×5 without panicking.
