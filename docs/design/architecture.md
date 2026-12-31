# Architecture

The bird's-eye view of nix-trek: the ideas the code rests on and where each
part lives. It changes rarely. For what the product does and why, read
[design.md](design.md); for how to work on it, [CONTRIBUTING.md](../../CONTRIBUTING.md).
The code map links each module to its file; other names in `code` are
things to search for (`rg`).

## What it is

Nix keeps a machine's software in `/nix/store` and knows, in pieces, why
each path is there: references between paths, GC roots, generations, a
config. Answering "what is this, why is it here, what would removing it
free?" normally means stitching a dozen commands together. nix-trek reads
the whole store once into memory, works out every answer from that one
reading, and shows it in two faces: a full-screen app and a command line
(text, piped columns, `--json`). It changes nothing unless asked, and then
only by running Nix's own commands.

## The ideas everything rests on

**1. Read the database, never write it.** The store graph comes from Nix's
SQLite file, opened read-only (`mode=ro`, `PRAGMA query_only`), after
checking its schema is `KNOWN_SCHEMA`; otherwise `nix path-info --all --json`
fills the same structure (`Snapshot::load`, `Snapshot::fallback_reason`).
The read is short and the rest works from memory. *Invariant:* nothing in
`trek-core` writes to the store or its database. Lives in `store.rs`.

**2. Every change is a Nix command, shown first.** A cleanup is a `Plan` of
steps, each an argv: `nix-env --delete-generations`, NixOS's
`switch-to-configuration boot` for the boot menu, `nix store gc`, and `rm`
only for links into the store the user ticked. They run in an order that is
safe to stop at any point. *Invariant:* no code path deletes or rebuilds
on its own; a new action is a new step in `cleanup::plan`, visible before
it runs. Lives in `cleanup.rs`; the copyable commands behind each answer
are in `commands.rs`.

**3. The store is integers, not objects.** Every path is a dense `u32` id
into parallel arrays (`Snapshot::nar_size`, `deriver`, ...); edges are flat
compressed rows (`graph::Csr`); sets of paths are bitsets
(`history::Closure`); walks use `Marks` and `reach_many` (64 roots per
pass). This is how the performance budgets in [design.md, section 11](design.md#11-performance) are met,
and they are requirements. *Invariant:* ids belong to one reading, and a
reload renumbers them, so anything that outlives a reading (the app's
trail, ticked items) refers to paths by base name or link, not id.

**4. GC's own graph and roots decide kept, shared and garbage.** Roots come
from `nix-store --gc --print-roots`, the exact set gc uses (`list_roots`);
roots Nix censors are marked `hidden`, never dropped. `analysis::gc_graph`
is references plus the `keep-derivations`/`keep-outputs` edges. Root links
of one kind at one path form a `Holder`; one reachability pass per
`Category` gives every path a bitmask (`Analysis::mask`): 0 is garbage, one
bit is kept by one kind, two or more is shared. *Invariant:* the three
buckets partition the store, so they add up by construction; the live test
`garbage_paths_match_print_garbage` checks the garbage equals
`nix-store --gc --print-dead`. Lives in `roots.rs` and `analysis.rs`.

**5. "Frees alone" is a dominator tree.** A virtual node points at every
holder's target; what a target dominates is what removing that holder
frees, unless another root also reaches the target (`held_elsewhere`). One
pass answers it for every root (`dominators_from`, `Analysis::owner`).
Space kept by several roots is grouped by the exact set that keeps it
(`sharing::sharing`, `Group`): remove that set and gc frees the group.
Lives in `graph.rs`, `analysis.rs`, `sharing.rs`.

**6. The engine decides, the faces lay out.** `trek-core` computes every
number and every sentence that carries meaning; `report.rs` turns results
into `*Doc` structs. The CLI prints a doc as JSON or hands the same doc to
`cli.rs` for text (`run.print(&doc, || cli::...)`); the TUI reads the same
`Loaded` and engine functions. *Invariant:* if a face computes something
the other face would need, it belongs in `trek-core`. JSON is a public
contract: `report::SCHEMA`, documented in `docs/json.md`; add fields
freely, bump `schema` to rename or remove one.

**7. One shape for "what changed".** Two generations, two arbitrary paths,
a rebuild of the current config and an update to a newer nixpkgs all
produce an `update::Preview` (packages with versions, services, `/etc`
files, kernel), so every face shows them alike. Generation history compares
neighbouring closures as bitsets and names only the paths on one side
(`history::pair_changes`, `PackageNames`). Previews of a rebuild or update
ask Nix to evaluate, never to build. Lives in `compare.rs`, `history.rs`,
`rebuild.rs`, `update.rs`. A live test checks comparisons name everything
`nix store diff-closures` lists.

## Code map

**[`crates/trek-core`](../../crates/trek-core/src)**: the engine. Reads, analyses, answers. No terminal
code, no layout. Must not write to the store.

| Group | Modules | What |
|---|---|---|
| Reading | [`store`](../../crates/trek-core/src/store.rs), [`roots`](../../crates/trek-core/src/roots.rs), [`system`](../../crates/trek-core/src/system.rs), [`load`](../../crates/trek-core/src/load.rs), [`watch`](../../crates/trek-core/src/watch.rs), [`dirs`](../../crates/trek-core/src/dirs.rs) | the `Snapshot`; roots with their kind; Nix settings that change gc; `load()` reads all three in parallel into `Loaded`; `Watcher` fingerprints what can change with a few `stat`s; config and cache folders |
| Graph and accounting | [`graph`](../../crates/trek-core/src/graph.rs), [`analysis`](../../crates/trek-core/src/analysis.rs), [`sharing`](../../crates/trek-core/src/sharing.rs), [`explore`](../../crates/trek-core/src/explore.rs), [`routes`](../../crates/trek-core/src/routes.rs), [`build`](../../crates/trek-core/src/build.rs), [`picture`](../../crates/trek-core/src/picture.rs) | `Csr`, reachability, dominators; `Analysis`; the sharing map, of the store and inside one closure; needs/why/find (`Explorer`); every route from a root, told readably; what building a path takes, and its size with what the caches would send; what a drawn graph of the map shows (`--dot`) |
| Change over time | [`history`](../../crates/trek-core/src/history.rs), [`compare`](../../crates/trek-core/src/compare.rs), [`rebuild`](../../crates/trek-core/src/rebuild.rs), [`update`](../../crates/trek-core/src/update.rs), [`cost`](../../crates/trek-core/src/cost.rs), [`progress`](../../crates/trek-core/src/progress.rs) | generations and what each changed; `Preview`s; what a rebuild or update would download or compile; Nix's download progress |
| Config and packages | [`installed`](../../crates/trek-core/src/installed.rs), [`config`](../../crates/trek-core/src/config.rs), [`syntax`](../../crates/trek-core/src/syntax.rs), [`inputs`](../../crates/trek-core/src/inputs.rs), [`flake`](../../crates/trek-core/src/flake.rs), [`nixpkgs`](../../crates/trek-core/src/nixpkgs.rs), [`describe`](../../crates/trek-core/src/describe.rs), [`projects`](../../crates/trek-core/src/projects.rs) | who asked for each package (read-only `nix eval`); what your config sets; Nix files read as text; `flake.lock`; handing a flake to Nix; the downloadable nixpkgs list; what a store path is, in that list's words; `result` links and dev shells |
| Acting | [`cleanup`](../../crates/trek-core/src/cleanup.rs), [`commands`](../../crates/trek-core/src/commands.rs), [`children`](../../crates/trek-core/src/children.rs) | cleanup plans and running them; the Nix command behind each answer; child processes stopped on quit |
| Presenting | [`report`](../../crates/trek-core/src/report.rs), [`insights`](../../crates/trek-core/src/insights.rs), [`format`](../../crates/trek-core/src/format.rs) | the JSON documents (the contract); home's plain-sentence status; sizes, counts, ages, word-safe cutting |
| Test support | [`fixture`](../../crates/trek-core/src/fixture.rs), [`fuzz`](../../crates/trek-core/src/fuzz.rs) | a small made-up store (`fixture::loaded()` and variants); seeded random input for parsers |

**[`crates/nix-trek`](../../crates/nix-trek/src)**: the one binary. Arranges what the engine says.

- [`main.rs`](../../crates/nix-trek/src/main.rs): parses arguments, picks the command (`Cmd`), loads, prints;
  chooses pretty text, plain (piped) text or `--json`.
- [`settings.rs`](../../crates/nix-trek/src/settings.rs): one `SETTINGS` table; flag > `NIX_TREK_*` > config file >
  default.
- [`cli.rs`](../../crates/nix-trek/src/cli.rs): text for every command, pretty or tab-separated; [`style.rs`](../../crates/nix-trek/src/style.rs)
  colours it with the TUI's semantic tokens.
- [`dot.rs`](../../crates/nix-trek/src/dot.rs): `--dot`, the engine's picture as Graphviz's DOT, in the app's
  shapes and colours.
- [`pager.rs`](../../crates/nix-trek/src/pager.rs): a text answer taller than the terminal through `$PAGER`,
  else `less`, else printed.
- [`tui/`](../../crates/nix-trek/src/tui): the app (ratatui + crossterm).
  - [`mod.rs`](../../crates/nix-trek/src/tui/mod.rs): terminal setup, `event_loop`, `on_key`, and `snapshot`
    (frames as text, for tests and review).
  - [`app.rs`](../../crates/nix-trek/src/tui/app.rs): state: `App`, `Reading` (one load and what follows from it),
    `Msg` (results from background threads), the trail of `View`s.
  - [`ui.rs`](../../crates/nix-trek/src/tui/ui.rs): draws one frame; [`rows.rs`](../../crates/nix-trek/src/tui/rows.rs), [`lists.rs`](../../crates/nix-trek/src/tui/lists.rs), [`inspector.rs`](../../crates/nix-trek/src/tui/inspector.rs),
    [`map.rs`](../../crates/nix-trek/src/tui/map.rs)/[`treemap.rs`](../../crates/nix-trek/src/tui/treemap.rs)/[`timeline.rs`](../../crates/nix-trek/src/tui/timeline.rs) draw its parts.
  - One module per page or overlay: [`home`](../../crates/nix-trek/src/tui/home.rs), [`compare`](../../crates/nix-trek/src/tui/compare.rs), [`update`](../../crates/nix-trek/src/tui/update.rs), [`cleanup`](../../crates/nix-trek/src/tui/cleanup.rs),
    [`config`](../../crates/nix-trek/src/tui/config.rs), [`find`](../../crates/nix-trek/src/tui/find.rs), [`help`](../../crates/nix-trek/src/tui/help.rs), [`menu`](../../crates/nix-trek/src/tui/menu.rs) (the `c` commands).
  - [`keys.rs`](../../crates/nix-trek/src/tui/keys.rs) (each page's keys, one table for key bar and help),
    [`narrow.rs`](../../crates/nix-trek/src/tui/narrow.rs) (filter and sort), [`theme.rs`](../../crates/nix-trek/src/tui/theme.rs)/[`symbols.rs`](../../crates/nix-trek/src/tui/symbols.rs) (colour is state,
    shape is kind), [`source.rs`](../../crates/nix-trek/src/tui/source.rs), [`clipboard.rs`](../../crates/nix-trek/src/tui/clipboard.rs).
  - [`tests.rs`](../../crates/nix-trek/src/tui/tests.rs): the app driven by keys, frames rendered as text.

## One run

```
 start ─► load()  ┬─ Snapshot::load      (SQLite, read-only; or nix path-info)
                  ├─ list_roots          (nix-store --gc --print-roots)
                  └─ System::probe       (Nix version, keep-* settings)
                         │
                         ▼
                  analyse()  ─► Loaded { snapshot, roots, system, analysis }
                         │
        ┌────────────────┴──────────────────┐
        ▼ CLI                               ▼ TUI
  report::*_doc(&Loaded)              Reading::new: history, cleanup
        │                             choices and groups, insights, projects
   --json ─► serde                          │  Msg::Loaded, then Msg::Sharing
   else   ─► cli::* (pretty | plain)        ▼
                                      App state ─► ui.rs draws a frame
                                            ▲
                                      Watcher fingerprint changed ─► reload()
```

1. `main` resolves settings and the command.
2. `load` reads the store, roots and settings in parallel, then `analyse`.
3. CLI: build the command's doc, print it as JSON or text, exit. `--watch`
   re-reads when the `Watcher` fingerprint changes.
4. TUI: the first frame draws at once; `App::reload` loads on a background
   thread and sends `Msg::Loaded`; the sharing map follows as
   `Msg::Sharing`. A result carrying an older reading's number
   (`data_seq`) is dropped, as its ids would point at other paths. Slow
   work (update preview, nixpkgs list, config) runs in threads that report
   back the same way; the event loop redraws only when something changed.

## Cross-cutting

**Testing.**
- Unit tests sit beside the code, mostly on `fixture` stores; parsers of
  Nix's output are fuzzed with `fuzz`.
- Render tests in `tui/tests.rs` press keys and compare frames as text
  (`render(&mut app, w, h)`).
- Live-store tests (`crates/*/tests/live_*.rs`, `#[ignore]` by default)
  compare nix-trek with Nix itself on a real store: both readers agree,
  garbage equals `--print-dead`, buckets add up, comparisons match
  `diff-closures`. The NixOS-only ones run in the dev VM (`scripts/vm.sh`).
- `odd_stores.rs` builds stores nobody would make on purpose and checks
  every CLI document is made from each, without a panic and in time; the
  `bench` example times the engine at 100k paths.
- `scripts/check.sh` runs all of it, here and in the VM (`--quick` skips
  the slow parts). CI runs `--quick`, the package build and the live-store
  tests on Linux on every push; the same check runs on a Mac, in its own
  workflow, when the package's sources change and daily.

**Where decisions live.**
- [`design.md`](design.md): the product, the meaning of every size ([section 3](design.md#3-data-model-and-accounting)), the
  design rules, budgets and the decisions, as they are now (git keeps
  the history). Written over in the same commit as the change.
- `docs/json.md`: the JSON contract, field by field.
- `CLAUDE.md` and `.claude/skills/`: the workflows agents follow.
