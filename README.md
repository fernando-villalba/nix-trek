# nix-trek

See what is on your Nix system, why it is there, and what removing it would
free.

```
╭ nix-trek ──────────────────────────────────────────────────────────────────────── NixOS · Nix 2.31.5 ╮
│ store 4.7 GiB  █████████████████████████▓▓▓▓▓▓░░░░░░░  kept 3.8 GiB (685 MiB shared) · dead 951 MiB  │
│ 7,044 paths · 148 roots (129 hidden) · system generation 6 (booted 2) · just read · 1 limit (?)      │
│ ⚠ gc would free 951 MiB · nothing in use would be lost · see dead                                    │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ ¹overview  ²roots ──────────────────────────────────────────────╮╭ inspector ────────────────────────╮
│ overview                                                        ││ ■ system generations              │
│   WHERE THE SPACE IS                           share       size ││                                   │
│                                                                 ││ size          864 MiB             │
│   kept by one kind of root                                      ││ paths         3,804               │
│     ■ running programs                           47%    2.2 GiB ││ root links    8                   │
│     ■ system generations                         18%    864 MiB ││                                   │
│     ■ dev shells                                  1%   45.2 MiB ││ Space that system generations     │
│     ■ profile generations                        <1%    7.0 MiB ││ keep and nothing else does.       │
│     ■ build results                              <1%    6.0 MiB ││ Removing all of them would free   │
│     ■ other roots                                <1%   10.3 KiB ││ it.                               │
│     ■ channels (nixpkgs sources)                 <1%    1.7 KiB ││                                   │
│   ■ shared by 2+ kinds of root                   14%    685 MiB ││ biggest here (frees alone)        │
│   ■ dead (gc would free)                         20%    951 MiB ││   8.5 MiB system, gen…nt system)  │
│                                                                 ││   2.0 MiB system, gen…2 (booted)  │
│                                                                 ││   945 KiB system, generation 1    │
│                                  2/9 · rows add up to 4.7 GiB ✓ ││   199 KiB system, generation 4    │
╰─────────────────────────────────────────────────────────────────╯╰───────────────────────────────────╯
 ↑↓ move  ⏎ open  w why  f frees  / search  1 2 tabs  c nix commands  s sudo roots  ? help  q quit
```

Nix knows everything shown here, but spreads it across a dozen commands
with different vocabularies. nix-trek puts it in one place:

- **Sizes that add up.** Every path in the store is in exactly one row:
  kept by one kind of root, shared, or dead. The rows sum to the store.
- **What a root frees alone.** Removing system generation 2 frees 2 MiB,
  not the 998 MiB its closure weighs, because generation 3 shares the rest.
- **Why something is kept.** Select any path to see the roots holding it
  and what uses it directly, one level at a time.
- **The Nix command behind every view**, shown at the bottom, one key to
  copy. Where Nix has no command for it, nix-trek says so.

nix-trek only reads. It never changes the store or its database.

## Use it

```sh
nix run github:fernando-villalba/nix-trek            # the full-screen app
nix run github:fernando-villalba/nix-trek -- status  # one screen of text
```

| Command | Answers |
|---|---|
| `nix-trek` | the full-screen app |
| `nix-trek status` | how big is the store, what is dead, is a reboot pending |
| `nix-trek roots` | every GC root and what it frees alone |
| `nix-trek shared` | shared space, grouped by exactly which roots keep it |
| `nix-trek why <path or name>` | why it's here: every root that keeps it, the shortest route from one, what uses it |
| `nix-trek needs <path or name>` | what it needs directly, and what only each dependency brings in |
| `nix-trek closure <path or name>` | everything it needs, at every level |
| `nix-trek needs --build <path or name>` | what it takes to *build* it, rather than run it (also `closure --build`) |
| `nix-trek impact <path or name>` | what keeps this alive, and what would removing that free |
| `nix-trek config` | the effective settings and where each came from |

Every command takes `--json` (a stable, versioned format; see
[docs/json.md](docs/json.md)). `status --json --watch` prints a new line
whenever the store changes, for desktop widgets. Piped output is plain
tab-separated text.

In the app: Enter shows what the selection needs (keep going down), `w`
asks why it's here, `f` lists what removing a root would free, `/` searches the whole store by name, and `c`
lists the Nix commands for what you're looking at, each explained, ready to copy.
The roots tab ends with the sharing map: shared space grouped by exactly
which roots keep it. The key bar shows only the keys that work on the
selected row.

Nix hides from normal users which running program holds a path. Pass
`--sudo` (or press `s` in the app) to name them: only `nix-store --gc
--print-roots` runs elevated, never nix-trek itself.

### Settings

| Setting | Flag | Variable | Values |
|---|---|---|---|
| colour | `--color` | `NIX_TREK_COLOR` | `auto`, `always`, `never` |
| store source | `--source` | `NIX_TREK_SOURCE` | `auto`, `database`, `nix` |
| database | `--db` | `NIX_TREK_DB` | a path |

Precedence: flag, then variable, then `$XDG_CONFIG_HOME/nix-trek/config.toml`
(`key = value` lines, optional), then default. `NO_COLOR` is respected.

## How it works

- **The store graph** comes from Nix's own SQLite database, opened
  read-only: the whole store in milliseconds. If the database is missing,
  unreadable or has an unknown schema, nix-trek falls back to `nix
  path-info --all --json` and says it is in slow mode.
- **GC roots** come from `nix-store --gc --print-roots`, exactly the set
  gc uses.
- **Liveness follows gc's rules**, including `keep-derivations` and
  `keep-outputs`. A test checks that nix-trek's dead set matches `nix-store
  --gc --print-dead` exactly.
- **"Frees alone"** is a dominator tree: a path is freed by removing a
  root exactly when every route to it passes through that root.

Measured on a synthetic 100,000-path store: database read 87 ms, analysis
68 ms, 37 MiB peak memory. Listing GC roots is Nix's part and takes
40–300 ms depending on the platform; the app draws before it finishes.

## Develop

```sh
nix develop                 # Rust toolchain
cargo run                   # the app
cargo run -- status         # the CLI
scripts/check.sh            # format, lints, all tests, on the Mac and the dev VM
```

| Path | What |
|---|---|
| `crates/trek-core` | the query engine: store snapshot, roots, analysis, JSON documents |
| `crates/nix-trek` | the binary: CLI text output, settings, the TUI |
| `crates/trek-core/tests/live_store.rs` | checks against the real store: nix-trek must agree with Nix |
| `crates/trek-core/examples/bench.rs` | `cargo run --release -p trek-core --example bench -- 100000` |
| `scripts/vm.sh` | run a command in the dev VM |
| `scripts/seed.sh` | give a fresh dev VM some history: generations, results, dead paths |
| `DESIGN.md` | the product design |

`NIX_TREK_SNAPSHOT=120x40 NIX_TREK_KEYS="enter,down,print" nix-trek`
renders the app as text without a terminal, for reviews and tests.
`NIX_TREK_TIMINGS=1` prints how long each phase took.
